//! Account for the .NET MEMORY root for explicit CLR SelectDirect links.
//! The ordered memory index is private. It never writes a root to the
//! tail, and discards all payload bytes on rollback.
mod replay;
use super::Table;
use std::{
    ops::Bound::{Included, Unbounded},
    sync::{
        Arc,
        atomic::{AtomicU16, AtomicU32, Ordering},
    },
};

// Interpret 01 01 00 xx xx xx xx as a protocol 1 record with a 256-byte
// key and a value length equal to the offset of the zero node. Once the
// span from the node to EOF reaches 267 bytes, the probe fits.
const SPAN: u64 = 11 + 256;
const WIDE: u8 = 64;

// A single leaf can hold 256 labels and one terminal. For split trees,
// the native tail bounds the scratch directory: each distinct record
// occupies at least a seven-byte header. Node growth is capped separately.
const LEAF_RECORDS: u64 = 257;
const MAX_TAIL: u64 = 1 << 20;
// Large records can borrow bytes from the snapshot, and append-only
// nested writes leave gaps between records. Neither consumes scratch
// space for payloads. Keep independent bounds on the source and on
// the number of records that the temporary directory may contain.
const MAX_SOURCE: u64 = 8 * MAX_TAIL;

struct Reservation {
    slots: u8,
    // Earlier allocations can leave unreachable nodes in the CLR file.
    first: bool,
    // At creation, all tail bytes up to this point precede the node.
    start: u64,
    // The .NET memory file does not shrink on rollback. This counter
    // follows the physical reservation shared by drafts and readers.
    // Only the aggregate distance matters. No cancelled bytes are kept.
    discarded: AtomicU16,
}

// The native memory writer has no on-disk generation map. The end of
// each nonempty batch tells a private replay when to save its nodes.
// No keys, values or snapshots of the table are retained here.
const BATCH_SIZE: usize = 8;
const BOUNDARY_BLOCK: u16 = 256;
// No removal history can be replayed beyond the directory's record
// budget. Seal full blocks so the number of Arc drops on the stack
// depends on one block, not on the number of irregular deletions.
const REMOVAL_BLOCK: usize = 256;
const MAX_HISTORY: usize = ((MAX_TAIL - 64) / 7) as usize;
// The high bit of an in-memory boundary describes the nested policy
// in the batch *ending* there.
// It is not part of any pointer stored on disk or returned to the caller.
const CHILD_APPEND: u32 = 1 << 31;
const PARENT: u32 = u32::MAX;
// A snapshot owns its counts and can only read that many addresses.
// Each slot changes once from zero to a nonzero offset. Sharing a last
// page across commits therefore requires no copy of its existing prefix.
// A different draft (including one after rollback) can claim the same
// value, or fork a private page if the offsets differ. Relaxed ordering
// suffices: slots contain the entire value. Publishing the table and
// its counts still happens through the engine's normal synchronization.
struct Addresses<const SIZE: usize, const LIMIT: u16> {
    previous: Option<Arc<Self>>,
    offsets: [AtomicU32; SIZE],
}

impl<const SIZE: usize, const LIMIT: u16> Addresses<SIZE, LIMIT> {
    fn push(head: &mut Option<Arc<Self>>, count: &mut u16, offset: u32) -> bool {
        if *count >= LIMIT || offset == 0 {
            return false;
        }
        let i = usize::from(*count) % SIZE;
        if i == 0 {
            let mut offsets = [const { AtomicU32::new(0) }; SIZE];
            *offsets[0].get_mut() = offset;
            *head = Some(Arc::new(Self {
                previous: head.take(),
                offsets,
            }));
        } else {
            let page = head.as_ref().unwrap();
            if let Err(existing) =
                page.offsets[i].compare_exchange(0, offset, Ordering::Relaxed, Ordering::Relaxed)
                && existing != offset
            {
                let mut offsets = [const { AtomicU32::new(0) }; SIZE];
                for (dest, src) in offsets[..i].iter_mut().zip(&page.offsets) {
                    *dest.get_mut() = src.load(Ordering::Relaxed);
                }
                *offsets[i].get_mut() = offset;
                *head = Some(Arc::new(Self {
                    previous: page.previous.clone(),
                    offsets,
                }));
            }
        }
        *count += 1;
        true
    }

    fn offsets(&self, count: u16) -> Vec<u32> {
        let mut result = vec![0; usize::from(count)];
        self.copy_into(&mut result);
        result
    }

    fn copy_into(&self, result: &mut [u32]) {
        let mut end = result.len();
        let mut current = Some(self);
        while let Some(page) = current {
            let start = (end - 1) / SIZE * SIZE;
            for (dest, src) in result[start..end].iter_mut().zip(&page.offsets) {
                *dest = src.load(Ordering::Relaxed);
            }
            end = start;
            current = page.previous.as_deref();
        }
        debug_assert_eq!(end, 0);
    }
}

// Keep only the most recent block in small appendable pages. Sealing a
// full block bounds the depth of both Arc chains, even on a small stack.
// Retain the high bit of each boundary, including changes of child policy.
struct SealedBatches {
    previous: Option<Arc<Self>>,
    offsets: BatchOffsets,
}

enum BatchOffsets {
    Linear { first: u32, step: u32 },
    Explicit(Box<[u32]>),
}

impl BatchOffsets {
    fn seal(page: &Addresses<BATCH_SIZE, BOUNDARY_BLOCK>) -> Self {
        let mut values = [0; BOUNDARY_BLOCK as usize];
        page.copy_into(&mut values);
        let first = values[0];
        if let Some(step) = values[1].checked_sub(first)
            && values
                .windows(2)
                .all(|p| p[0].checked_add(step) == Some(p[1]))
        {
            Self::Linear { first, step }
        } else {
            Self::Explicit(Box::new(values))
        }
    }

    fn copy_into(&self, result: &mut [u32]) {
        debug_assert_eq!(result.len(), usize::from(BOUNDARY_BLOCK));
        match self {
            Self::Explicit(values) => result.copy_from_slice(values),
            &Self::Linear { first, step } => {
                for (i, dst) in result.iter_mut().enumerate() {
                    *dst = first + i as u32 * step;
                }
            }
        }
    }
}

// A removal run can still change its stride or length in the last
// occupied slot, so these blocks keep their original copy-on-write rules.
#[derive(Clone)]
struct History<T> {
    previous: HistoryPrefix<T>,
    offsets: [T; BATCH_SIZE],
    count: usize,
}

#[derive(Clone)]
enum HistoryPrefix<T> {
    Empty,
    Page(Arc<History<T>>),
    Sealed(Arc<[Arc<[T]>]>),
}

impl<T: Copy + Default> History<T> {
    // Only the most recent block has linked pages. A snapshot of the
    // last page may still extend its final run after another writer seals it.
    fn copy_recent(&self, mut dest: &mut [T]) -> &[Arc<[T]>] {
        let mut page = self;
        loop {
            let n = (page.count - 1) % BATCH_SIZE + 1;
            let (rest, tail) = dest.split_at_mut(dest.len() - n);
            tail.copy_from_slice(&page.offsets[..n]);
            dest = rest;
            match &page.previous {
                HistoryPrefix::Page(prev) => page = prev,
                HistoryPrefix::Empty => return &[],
                HistoryPrefix::Sealed(blocks) => return blocks,
            }
        }
    }

    fn seal(&self) -> HistoryPrefix<T> {
        let mut block = vec![T::default(); REMOVAL_BLOCK];
        let prefix = self.copy_recent(&mut block);
        let mut blocks = Vec::with_capacity(prefix.len() + 1);
        blocks.extend_from_slice(prefix);
        blocks.push(block.into());
        HistoryPrefix::Sealed(blocks.into())
    }

    fn offsets(&self) -> Vec<T> {
        let mut result = vec![T::default(); self.count];
        let start = (self.count - 1) / REMOVAL_BLOCK * REMOVAL_BLOCK;
        let (prefix, recent) = result.split_at_mut(start);
        let blocks = self.copy_recent(recent);
        debug_assert_eq!(blocks.len() * REMOVAL_BLOCK, prefix.len());
        for (dst, block) in prefix
            .as_chunks_mut::<REMOVAL_BLOCK>()
            .0
            .iter_mut()
            .zip(blocks)
        {
            dst.copy_from_slice(block);
        }
        result
    }
}

// A deletion does not append a record. Its position in the tail orders
// it relative to inserts, and its batch distinguishes consecutive commits
// with the same end. The original bytes remain in the native tail.
#[derive(Clone, Copy, Default)]
struct Removal {
    ptr: u32,
    at: u32,
    batch: u16,
    // Equal keys in sibling roots have independent lifetimes.
    slot: Option<u32>,
    // Zero for an individual removal. For a nonempty logical clear,
    // ptr is the detached nested root, or zero for a linear primary tail.
    clear_count: u32,
}

// Regular deletes can cover thousands of records without consuming an
// entry per key. Both the old pointer and the position in the new tail
// must advance at a constant stride. Reinsertion changes the latter.
#[derive(Clone, Copy, Default)]
struct RemovalRun {
    first: Removal,
    extra: u16,
    ptr_step: i16,
    at_step: u16,
}

impl RemovalRun {
    fn extend(mut self, op: Removal) -> Option<Self> {
        let first = self.first;
        if first.clear_count != 0
            || op.clear_count != 0
            || op.slot != first.slot
            || op.batch != first.batch
        {
            return None;
        }
        if self.extra == 0 {
            self.ptr_step = (i64::from(op.ptr) - i64::from(first.ptr)).try_into().ok()?;
            self.at_step = op.at.checked_sub(first.at)?.try_into().ok()?;
        }
        self.extra = self.extra.checked_add(1)?;
        let expected = self.get(self.extra);
        (expected.ptr == op.ptr && expected.at == op.at).then_some(self)
    }

    fn get(&self, n: u16) -> Removal {
        // Every earlier position matched an observed pointer in a tail
        // of at most 8 MiB. A failed prediction may fall outside it.
        let ptr = self
            .first
            .ptr
            .saturating_add_signed(i32::from(self.ptr_step) * i32::from(n));
        let at = self.first.at + u32::from(self.at_step) * u32::from(n);
        Removal {
            ptr,
            at,
            ..self.first
        }
    }
}

// A batch with two siblings cannot use a single overwrite flag or infer
// the commit order from tail offsets: the first edit may be in place.
#[derive(Clone, Copy, Default)]
struct Registration {
    slot: u32,
    batch: u16,
    append_only: bool,
}

// In-place rewrites can dirty a branch before a later write disables
// overwrites. The native pointer identifies the row even after removal.
#[derive(Clone, Copy, Default, PartialEq)]
struct Touch {
    ptr: u32,
    at: u32,
    after: u32,
    batch: u16,
}

#[derive(Clone, Default)]
struct Siblings {
    bits: Arc<Vec<u64>>,
    pending: std::collections::BTreeMap<u32, (usize, bool)>,
    writes: Option<Arc<History<Registration>>>,
    pending_touches: Vec<Touch>,
    touches: Option<Arc<History<Touch>>>,
}

impl Siblings {
    fn register(&mut self, slot: u32, append_only: bool) {
        let order = self.pending.len();
        self.pending.entry(slot).or_insert((order, false)).1 |= append_only;
    }

    fn finish(&mut self, batch: u16, changed: bool) -> bool {
        let writes = std::mem::take(&mut self.pending);
        let touches = std::mem::take(&mut self.pending_touches);
        if !changed {
            return true;
        }
        for touch in touches {
            if !History::push(&mut self.touches, touch) {
                return false;
            }
        }
        let mut ordered = vec![Registration::default(); writes.len()];
        for (slot, (i, append_only)) in writes {
            ordered[i] = Registration {
                slot,
                batch,
                append_only,
            };
        }
        ordered
            .into_iter()
            .all(|edit| History::push(&mut self.writes, edit))
    }
}

#[derive(Clone, Default)]
pub(super) struct MemoryRoot {
    reserved: Option<Arc<Reservation>>,
    batches: Option<Arc<Addresses<BATCH_SIZE, BOUNDARY_BLOCK>>>,
    sealed_batches: Option<Arc<SealedBatches>>,
    batch_count: u16,
    // Superseded records still occupy space before later CLR nodes.
    // At most 32 KiB of old pointers. A longer run of replacements
    // can now share full chunks while keeping chain depth at most 256.
    displaced: Option<Arc<Addresses<32, 8192>>>,
    displaced_count: u16,
    // Aligned with displaced for a parent with nested roots. Store
    // slot + 1 (zero is reserved by Addresses) or PARENT for the parent.
    displaced_slots: Option<Arc<Addresses<32, 8192>>>,
    removals: Option<Arc<History<RemovalRun>>>,
    removal_count: u32,
    committed_end: u64,
    committed_count: u64,
    // The top-level overwrite policy stays disabled after its first use.
    // A nonzero address marks the start of that batch in the native tail.
    append_from: u32,
    has_nested: bool,
    // First-level slots inside one parent. Most tables use at most one,
    // so allocate a bitmap only when a different slot is actually opened.
    first_slot: Option<u32>,
    sibling_slots: Option<Arc<Siblings>>,
    first_pending: bool,
    reopened_at: u32,
    child_append: bool,
    pending_child_append: bool,
    pub(super) mixed_tail: bool,
    incomplete: bool,
    pub(super) changed: bool,
}

impl MemoryRoot {
    fn push_removal(&mut self, op: Removal) -> bool {
        if let Some(head) = &mut self.removals {
            let i = (head.count - 1) % BATCH_SIZE;
            if let Some(run) = head.offsets[i].extend(op) {
                Arc::make_mut(head).offsets[i] = run;
                return true;
            }
        }
        History::push(
            &mut self.removals,
            RemovalRun {
                first: op,
                ..Default::default()
            },
        )
    }

    // Removing the final key preserves the allocated generations. Only
    // a recorded removal distinguishes this layout from a fresh root.
    fn can_replay(&self, count: u64) -> bool {
        count != 0 || self.removals.is_some()
    }

    fn omit_history(&mut self) {
        self.sibling_slots = None;
        self.batches = None;
        self.sealed_batches = None;
        self.batch_count = 0;
        self.displaced = None;
        self.displaced_slots = None;
        self.displaced_count = 0;
        self.removals = None;
        self.incomplete = true;
    }

    fn next_batch(&self) -> u16 {
        self.batch_count + u16::from(self.committed_end != 0)
    }

    fn append_boundary(&mut self, offset: u32) {
        debug_assert_eq!(offset & CHILD_APPEND, 0);
        // A removal in the next draft still needs a representable batch.
        if self.batch_count == u16::MAX - 1 {
            self.omit_history();
            return;
        }
        let mut active = self.batch_count % BOUNDARY_BLOCK;
        if active == 0
            && let Some(page) = self.batches.take()
        {
            self.sealed_batches = Some(Arc::new(SealedBatches {
                previous: self.sealed_batches.take(),
                offsets: BatchOffsets::seal(&page),
            }));
        }
        let offset = if self.child_append {
            offset | CHILD_APPEND
        } else {
            offset
        };
        if Addresses::push(&mut self.batches, &mut active, offset) {
            self.batch_count += 1;
        } else {
            self.omit_history();
        }
    }

    fn boundaries(&self) -> Vec<u32> {
        let Some(page) = &self.batches else {
            return Vec::new();
        };
        let count = usize::from(self.batch_count);
        let mut result = vec![0; count];
        let recent = usize::from((self.batch_count - 1) % BOUNDARY_BLOCK + 1);
        let (prefix, tail) = result.split_at_mut(count - recent);
        page.copy_into(tail);
        let mut block = self.sealed_batches.as_deref();
        for chunk in prefix.rchunks_exact_mut(usize::from(BOUNDARY_BLOCK)) {
            let current = block.unwrap();
            current.offsets.copy_into(chunk);
            block = current.previous.as_deref();
        }
        debug_assert!(block.is_none());
        result
    }
}

impl<T: Copy + Default> History<T> {
    fn push(head: &mut Option<Arc<Self>>, offset: T) -> bool {
        let n = head.as_ref().map_or(0, |b| b.count);
        if n >= MAX_HISTORY {
            return false;
        }
        if n.is_multiple_of(BATCH_SIZE) {
            let mut offsets = [T::default(); BATCH_SIZE];
            offsets[0] = offset;
            let previous = match head.take() {
                None => HistoryPrefix::Empty,
                Some(page) if n.is_multiple_of(REMOVAL_BLOCK) => page.seal(),
                Some(page) => HistoryPrefix::Page(page),
            };
            *head = Some(Arc::new(Self {
                previous,
                offsets,
                count: n + 1,
            }));
        } else if let Some(last) = head {
            let last = Arc::make_mut(last);
            last.offsets[n % BATCH_SIZE] = offset;
            last.count = n + 1;
        }
        true
    }
}

fn slots(table: &Table, append_only: bool) -> u8 {
    // At most 38 lower bounds, regardless of record count. Skip the
    // empty key, which occupies a separate field in the node.
    let mut next = 0u8;
    let mut children = 0u8;
    loop {
        let start = [next];
        let bound = Included(start.as_slice());
        let Some((key, _)) = (match &table.rows {
            Some(rows) => rows.seek(bound, false, 0),
            None => table
                .index
                .range::<[u8], _>((bound, Unbounded))
                .next()
                .map(|(k, r)| (k.as_slice(), r)),
        }) else {
            break;
        };
        children += 1;
        if children >= 38 || (!append_only && children > 32) {
            return WIDE;
        }
        let Some(n) = key[0].checked_add(1) else {
            break;
        };
        next = n;
    }
    if append_only {
        children.max(1)
    } else {
        children.next_power_of_two()
    }
}

// Terminal pointer followed by the labelled direct links, in key order.
// A repeated label would need a branch with its own physical location.
fn leaf(links: &[(u64, Option<u8>)], minimum: usize, append_only: bool) -> crate::Result<Vec<u8>> {
    let count = links.len() - usize::from(matches!(links.first(), Some((_, None))));
    // On the first append-only write the CLR has no prior reservation.
    let slots = if append_only {
        count
    } else {
        count.next_power_of_two().max(minimum)
    };
    let len = 5 + 7 * slots;
    let mut node = Vec::with_capacity(2 + len);
    node.extend_from_slice(&(len as u16).to_be_bytes());
    node.resize(7, 0);
    let mut previous = None;
    for &(ptr, label) in links {
        let p = ptr.to_be_bytes();
        if let Some(label) = label {
            crate::check(previous < Some(label), "memory node is not a leaf")?;
            previous = Some(label);
            node.extend([label, 1]);
            node.extend_from_slice(&p[3..]);
        } else {
            node[2..7].copy_from_slice(&p[3..]);
        }
    }
    node.resize(2 + len, 0);
    Ok(node)
}

impl Table {
    // Looking up the parent during the first batch causes the CLR to
    // save its pending generation before later nested rows are appended.
    pub(crate) fn track_slot_open(&self, slot: u32) -> bool {
        let state = &self.memory_root;
        if self.rows.is_none()
            || state.incomplete
            || self.end() > MAX_SOURCE
            || u64::from(slot) * 64 >= MAX_SOURCE
            || self.count() > 1
        {
            return false;
        }
        let Some(first) = state.first_slot else {
            return self.end() == 64;
        };
        (state.committed_end == 0 && state.reopened_at == 0)
            || slot != first
                && !state.sibling_slots.as_ref().is_some_and(|siblings| {
                    siblings
                        .bits
                        .get(slot as usize / 64)
                        .is_some_and(|&word| word & (1 << (slot % 64)) != 0)
                })
    }

    pub(crate) fn note_slot_open(&mut self, slot: u32) {
        let end = self.end();
        let state = &mut self.memory_root;
        let Some(first) = state.first_slot else {
            state.first_slot = Some(slot);
            return;
        };
        if state.committed_end == 0 && state.reopened_at == 0 {
            state.reopened_at = end as u32;
        }
        if first != slot {
            let slots = Arc::make_mut(state.sibling_slots.get_or_insert_with(Arc::default));
            if state.first_pending {
                slots.register(first, state.pending_child_append);
                state.first_pending = false;
            }
            let bits = Arc::make_mut(&mut slots.bits);
            let words = first.max(slot) as usize / 64 + 1;
            bits.resize(bits.len().max(words), 0);
            for value in [first, slot] {
                bits[value as usize / 64] |= 1 << (value % 64);
            }
        }
    }

    pub(crate) fn note_removal(&mut self, ptr: u64, slot: Option<u32>) {
        self.record_removal(ptr, slot, 0);
    }
    fn record_removal(&mut self, ptr: u64, slot: Option<u32>, clear_count: u32) {
        if self.rows.is_none() || self.memory_root.incomplete {
            return;
        }
        let end = self.end();
        let state = &mut self.memory_root;
        let removal = Removal {
            ptr: ptr as u32,
            at: end as u32,
            batch: state.next_batch(),
            slot,
            clear_count,
        };
        if end > MAX_SOURCE || !state.push_removal(removal) {
            state.omit_history();
        } else {
            state.removal_count += 1;
        }
    }

    // Record one boundary, not the contents of the old directory. Native
    // nested clear detaches its physical root, leaving its nodes intact.
    pub(crate) fn note_memory_clear(&mut self, child: Option<(&[u8], u32)>) {
        use crate::storage::pointer;
        if self.rows.is_none() || self.memory_root.incomplete {
            return;
        }
        let (ptr, count) = if let Some((header, _)) = child {
            (pointer(&header[2..7]), pointer(&header[7..15]))
        } else {
            (0, self.count())
        };
        if count == 0 {
            return;
        }
        let end = self.end();
        let supported = if child.is_some() {
            (64..end).contains(&ptr)
        } else {
            !self.memory_root.mixed_tail
        };
        if !supported || end > MAX_SOURCE || count > (end.min(MAX_TAIL) - 64) / 7 {
            self.memory_root.omit_history();
            return;
        }
        self.record_removal(ptr, child.map(|(_, slot)| slot), count as u32);
    }

    pub(crate) fn note_displaced(&mut self, ptr: u64, slot: Option<u32>) {
        if self.rows.is_none() || self.memory_root.incomplete {
            return;
        }
        let end = self.end();
        let state = &mut self.memory_root;
        let mut previous = state.displaced_count;
        if end > MAX_SOURCE
            || !Addresses::push(&mut state.displaced, &mut state.displaced_count, ptr as u32)
            || state.first_slot.is_some()
                && !Addresses::push(
                    &mut state.displaced_slots,
                    &mut previous,
                    slot.map_or(PARENT, |slot| slot.saturating_add(1)),
                )
        {
            state.omit_history();
        }
    }

    pub(crate) fn note_child_rewrite(&mut self, ptr: u64) {
        if self.memory_root.sibling_slots.is_none() {
            return;
        }
        let end = self.end();
        let state = &mut self.memory_root;
        let touch = Touch {
            ptr: ptr as u32,
            at: end as u32,
            after: state.removal_count,
            batch: state.next_batch(),
        };
        let pending = &mut Arc::make_mut(state.sibling_slots.as_mut().unwrap()).pending_touches;
        if end > MAX_SOURCE || pending.len() >= MAX_HISTORY {
            state.omit_history();
        } else if pending.last() != Some(&touch) {
            pending.push(touch);
        }
    }

    // A nested handle can close before the parent transaction commits.
    // Its policy can be different again in the very next batch.
    pub(crate) fn note_child_write(&mut self, slot: u32, append_only: bool, deeper: bool) {
        if self.rows.is_some() {
            // The first-level directory cannot describe records owned by
            // a grandchild. Keep native links, but never invent its bytes.
            if deeper && !self.memory_root.incomplete {
                self.memory_root.omit_history();
            }
            self.memory_root.has_nested = true;
            if let Some(slots) = &mut self.memory_root.sibling_slots {
                Arc::make_mut(slots).register(slot, append_only);
            } else {
                self.memory_root.first_pending = true;
            }
            self.memory_root.pending_child_append |= append_only;
        }
    }

    pub(super) fn publish_memory_root(&mut self, append_only: bool) {
        let end = self.end();
        let count = self.count();
        let state = &mut self.memory_root;
        if append_only && state.append_from == 0 {
            state.append_from = u32::try_from(state.committed_end.max(64)).unwrap_or(u32::MAX);
        }
        let new_batch = end != state.committed_end
            || state.removals.as_ref().is_some_and(|b| {
                b.offsets[(b.count - 1) % BATCH_SIZE].first.batch == state.next_batch()
            });
        if !state.incomplete && state.committed_end != 0 && new_batch {
            if end <= MAX_SOURCE
                && state.committed_end <= end
                && self.rows.is_some()
                && state
                    .reserved
                    .as_ref()
                    .is_some_and(|r| r.discarded.load(Ordering::Relaxed) == 0)
            {
                state.append_boundary(state.committed_end as u32);
            } else {
                state.omit_history();
            }
        }
        state.first_pending = false;
        if let Some(slots) = &mut state.sibling_slots
            && !Arc::make_mut(slots).finish(state.batch_count, new_batch)
        {
            state.omit_history();
        }
        let child_append = std::mem::take(&mut state.pending_child_append);
        if new_batch {
            state.child_append = child_append;
        }
        state.committed_end = end;
        state.committed_count = count;
        if !std::mem::take(&mut state.changed) {
            return;
        }
        let old = state.reserved.as_ref().map_or(0, |r| r.slots);
        if old == WIDE {
            return;
        }
        let required = if count > u64::from(old) {
            slots(self, append_only).max(old)
        } else {
            old
        };
        let state = &mut self.memory_root;
        // Node capacity never shrinks on ordinary deletion. Disabling
        // overwrite moves the node even if the old slots still fit.
        if required > old || append_only && old != 0 {
            state.reserved = Some(Arc::new(Reservation {
                slots: required,
                first: old == 0,
                start: end,
                discarded: AtomicU16::new(0),
            }));
        }
    }

    pub(crate) fn discard_memory_tail(&self) {
        let state = &self.memory_root;
        let Some(root) = &state.reserved else {
            return;
        };
        let appended = self.end().saturating_sub(state.committed_end).min(SPAN) as u16;
        if appended != 0 && root.slots != WIDE {
            // Writers to one table are serialized. A stale larger
            // counter is indistinguishable from a saturated one.
            #[allow(deprecated, reason = "Rust 1.89 predates Atomic::try_update")]
            let _ = root
                .discarded
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < SPAN as u16).then(|| (n + appended).min(SPAN as u16))
                });
        }
    }

    // A noncanonical CLR read can interpret bytes of the node address as
    // a key length. Reconstruct the node only for that read. Never
    // append to the actual table or reuse private record addresses.
    pub(crate) fn direct_memory_image(&self, nested: bool) -> crate::Result<Self> {
        let state = &self.memory_root;
        // A Transaction and its NestedTable read bytes from the same
        // file. The caller changes decoding rules, not node positions.
        let nested = nested || state.has_nested;
        let unavailable = || crate::invalid("memory node address unavailable");
        let root = state.reserved.as_ref().ok_or_else(unavailable)?;
        let count = self.count();
        if state.incomplete
            || state.batches.is_none() && (!root.first || root.start != self.end())
            || state.committed_end != self.end()
            || state.changed
            || state.committed_count != count
            || root.discarded.load(Ordering::Relaxed) != 0
            || !state.can_replay(count)
            || nested && count != 1
        {
            return Err(unavailable());
        }
        let boundaries = state.boundaries();
        let mut links = Vec::new();
        if nested
            || (count <= LEAF_RECORDS
                && state.displaced.is_none()
                && state.removals.is_none()
                && boundaries.is_empty())
        {
            links.reserve_exact(count as usize);
            for i in 0..count as usize {
                let (key, rec) = match &self.rows {
                    Some(rows) => rows.seek(Unbounded, false, i),
                    None => self.index.iter().nth(i).map(|(k, r)| (k.as_slice(), r)),
                }
                .ok_or_else(unavailable)?;
                links.push((rec.ptr, key.first().copied()));
            }
        }
        if links.is_empty() || links.windows(2).any(|p| p[0].1 == p[1].1) {
            crate::check(
                !self.append_only && self.end() <= MAX_SOURCE,
                "unsupported memory split",
            )?;
            let rows = replay::entries(self)?;
            let mut image = self.clone();
            image.tail = Arc::default();
            let (start, _) = replay::write(self, &mut image, rows, &boundaries, None)?;
            image.set_private_root(start, root.slots);
            return Ok(image);
        }
        if nested && state.sibling_slots.is_some() {
            let mut image = self.clone();
            image.tail = Arc::default();
            let (start, _) =
                replay::siblings::layout(self, Some(&mut image), &boundaries, links[0].0)?;
            image.set_private_root(start, 1);
            return Ok(image);
        }
        let node = leaf(
            &links,
            root.slots as usize,
            !nested && state.append_from != 0,
        )?;
        if nested {
            if links[0].0 != 64 {
                return Err(unavailable());
            }
            return self.nested_memory_image(&boundaries, &node);
        }
        let mut image = self.clone();
        image.append(&node)?;
        Ok(image)
    }

    fn check_empty_slots(&self, start: u64, len: usize) -> crate::Result<()> {
        let mut pos = (start - self.base) as usize;
        let end = pos + len;
        while pos < end {
            let page = self.tail.contiguous(pos);
            let len = page.len().min(end - pos);
            crate::check(
                len > 0 && page[..len].iter().all(|&b| b == 0),
                "unsupported nested memory layout",
            )?;
            pos += len;
        }
        Ok(())
    }

    fn nested_memory_layout(&self) -> crate::Result<(u64, Vec<u8>, super::Index)> {
        use crate::{check, storage::pointer};
        let unavailable = "unsupported nested memory layout";
        let parent = self.record(64)?.1;
        let size = parent.size.unwrap_or_default();
        check(
            self.base == 64
                && parent.ptr == 64
                && size >= 64
                && size.is_multiple_of(64)
                && self.end() <= MAX_SOURCE
                && parent.offset + size as u64 <= self.end(),
            unavailable,
        )?;
        // Opening a higher slot on an absent parent zero-fills all earlier
        // slots. A sibling root has its own node history and cannot be
        // treated as padding. Check each page without copying the prefix.
        let padding = size - 64;
        self.check_empty_slots(parent.offset, padding)?;
        let header_at = parent.offset + padding as u64;
        let header = self.read(header_at, 64)?;
        let count = pointer(&header[7..15]);
        check(
            self.memory_root.can_replay(count)
                && count <= (self.end().min(MAX_TAIL) - 64) / 7
                && !self.append_only,
            unavailable,
        )?;
        let rows = super::codec::load(&header, 5, |p, n| self.read(p, n), |p| self.record(p))?;
        Ok((header_at, header, rows))
    }

    // The Rust writer keeps nested roots available between individual
    // calls. The CLR saves the first parent node on a second lookup or
    // after publishing the first batch of child records and nodes.
    fn nested_memory_image(&self, boundaries: &[u32], outer: &[u8]) -> crate::Result<Self> {
        let (header_at, mut header, rows) = self.nested_memory_layout()?;
        let mut image = self.clone();
        image.tail = Arc::default();
        let (ptr, start) = replay::write(
            self,
            &mut image,
            rows.into_iter().map(|(key, r)| (key.into(), r)).collect(),
            boundaries,
            Some((outer, header_at)),
        )?;
        header[2..7].copy_from_slice(&ptr.to_be_bytes()[3..]);
        image.patch(header_at, header)?;
        image.set_private_root(
            start.ok_or_else(|| crate::invalid("missing parent node"))?,
            1,
        );
        Ok(image)
    }

    fn set_private_root(&mut self, start: u64, slots: u8) {
        self.memory_root.reserved = Some(Arc::new(Reservation {
            first: true,
            slots,
            start,
            discarded: AtomicU16::new(0),
        }));
    }

    // Only the explicit CLR direct reader synthesizes the stable part of
    // the MEMORY header. Native record and block readers stay strict.
    pub(crate) fn read_direct(&self, offset: u64, length: usize) -> crate::Result<Vec<u8>> {
        if self.disk.is_some() || !(1..64).contains(&offset) {
            return self.read(offset, length);
        }
        let mut header = [0u8; 64];
        if offset < 7 {
            let root = self
                .memory_root
                .reserved
                .as_ref()
                .ok_or_else(|| crate::invalid("missing memory root"))?;
            header[..2].copy_from_slice(&[1, 1]);
            header[2..7].copy_from_slice(&root.start.to_be_bytes()[3..]);
        }
        header[7..15].copy_from_slice(&self.memory_root.committed_count.to_be_bytes());
        header[15..33].copy_from_slice(b"dbreeze.tiesky.com");
        let slice = &header[offset as usize..];
        let head = length.min(slice.len());
        let mut bytes = slice[..head].to_vec();
        if head < length {
            bytes.extend_from_slice(&self.read(64, length - head)?);
        }
        Ok(bytes)
    }

    pub(crate) fn memory_zero_fits(&self, visible_end: u64) -> bool {
        let Some(root) = &self.memory_root.reserved else {
            return true;
        };
        let space = 7 + 7 * u64::from(root.slots);
        let appended = visible_end.saturating_sub(root.start);
        let discarded = u64::from(root.discarded.load(Ordering::Relaxed));
        // The native tail includes intermediate child nodes. Its growth
        // is not a lower bound for the span following the CLR parent.
        if self.memory_root.has_nested
            && (self.memory_root.batches.is_some() || self.memory_root.reopened_at != 0)
            && self.count() == 1
            && root.first
            && root.slots == 1
            && let Ok(span) = replay::nested_span(self, &self.memory_root.boundaries())
        {
            return span + visible_end.saturating_sub(self.end()) + discarded >= SPAN;
        }
        if space + appended + discarded >= SPAN {
            return true;
        }
        // A branch below a reused zero node can grow between commits.
        // Count its bytes only if the cheaper lower bound is inconclusive.
        if !self.memory_root.has_nested
            && self.memory_root.batches.is_some()
            && let Ok(span) = replay::span(self, &self.memory_root.boundaries())
        {
            return span + visible_end.saturating_sub(self.end()) + discarded >= SPAN;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Result;

    #[test]
    fn boundary_chunks_keep_snapshot_prefixes_and_limit_history() {
        let mut current = MemoryRoot::default();
        for n in 1..=256u32 {
            let previous = current.clone();
            current.append_boundary(n * 30 + 64);
            let block = current.batches.as_deref().unwrap();
            assert_eq!(u32::from(current.batch_count), n);
            let expected: Vec<_> = (1..=n).map(|i| i * 30 + 64).collect();
            assert_eq!(block.offsets(current.batch_count), expected);
            if let Some(old) = previous.batches {
                assert_eq!(
                    old.offsets(previous.batch_count),
                    &expected[..expected.len() - 1]
                );
                if (n - 1).is_multiple_of(BATCH_SIZE as u32) {
                    assert!(Arc::ptr_eq(&old, block.previous.as_ref().unwrap()));
                } else {
                    assert!(std::ptr::eq(old.as_ref(), block));
                }
            }
        }
        let complete = current.clone();
        let mut expected = complete.boundaries();
        for i in 0..256 {
            current.child_append = i % 3 == 1;
            let offset = 10000 + i / 2;
            current.append_boundary(offset);
            expected.push(if current.child_append {
                offset | CHILD_APPEND
            } else {
                offset
            });
        }
        assert_eq!(current.boundaries(), expected);
        assert_eq!(complete.boundaries(), &expected[..256]);
        let first = current.sealed_batches.clone().unwrap();
        assert!(matches!(
            first.offsets,
            BatchOffsets::Linear {
                first: 94,
                step: 30
            }
        ));
        let before = current.clone();
        current.child_append = false;
        current.append_boundary(11000);
        expected.push(11000);
        let second = current.sealed_batches.as_ref().unwrap();
        assert!(matches!(second.offsets, BatchOffsets::Explicit(_)));
        assert!(Arc::ptr_eq(&first, second.previous.as_ref().unwrap()));
        assert_eq!(before.boundaries(), &expected[..512]);
        assert_eq!(current.boundaries(), expected);
        current.committed_end = 11000;
        while current.batch_count < u16::MAX - 1 {
            current.append_boundary(11000);
            expected.push(11000);
        }
        let last = current.clone();
        assert_eq!(last.next_batch(), u16::MAX);
        current.append_boundary(11001);
        assert!(current.batches.is_none() && current.incomplete);
        assert!(current.sealed_batches.is_none());
        assert_eq!(current.batch_count, 0);
        assert_eq!(last.boundaries(), expected);
    }

    #[test]
    fn relocation_pages_share_complete_prefixes_and_limit_their_depth() -> Result<()> {
        let mut table = Table::memory();
        table.put(vec![1], Some(&[0; 8192]))?;
        for n in 0..8192u32 {
            let old = table.memory_root.displaced.clone();
            table.note_displaced(u64::from(n + 64), None);
            let block = table.memory_root.displaced.as_ref().unwrap();
            assert_eq!(u32::from(table.memory_root.displaced_count), n + 1);
            if let Some(old) = old {
                if n.is_multiple_of(32) {
                    assert!(Arc::ptr_eq(&old, block.previous.as_ref().unwrap()));
                } else {
                    assert!(Arc::ptr_eq(&old, block));
                    assert_eq!(old.offsets[n as usize % 32].load(Ordering::Relaxed), n + 64);
                }
            }
        }
        let saved = table.clone();
        table.note_displaced(8256, None);
        assert!(table.memory_root.incomplete && table.memory_root.displaced.is_none());
        let mut block = saved.memory_root.displaced.as_deref();
        assert_eq!(table.memory_root.displaced_count, 0);
        assert_eq!(
            block.unwrap().offsets(saved.memory_root.displaced_count),
            (64..8256u32).collect::<Vec<_>>()
        );
        let mut depth = 0;
        while let Some(current) = block {
            depth += 1;
            block = current.previous.as_deref();
        }
        assert_eq!(depth, 256);
        Ok(())
    }

    #[test]
    fn parallel_drafts_only_read_their_published_address_prefix() {
        let mut original = MemoryRoot::default();
        for i in 0..243 {
            original.append_boundary(64 + i * 7);
        }
        let values = MemoryRoot::boundaries;
        let prefix = values(&original);
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for worker in 0..8 {
                let mut draft = original.clone();
                let mut expected = prefix.clone();
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    // Everyone writes the same first offset, then forks
                    // on a flag alone, followed by distinct addresses.
                    for i in 0..40 {
                        let offset = 2048 + i * (10 + if i < 2 { 0 } else { worker });
                        draft.child_append = i == 1 && worker % 2 == 0;
                        draft.append_boundary(offset);
                        expected.push(if draft.child_append {
                            offset | CHILD_APPEND
                        } else {
                            offset
                        });
                        assert_eq!(values(&draft), expected);
                    }
                });
            }
        });
        assert_eq!(values(&original), prefix);
        original.append_boundary(4096);
        assert_eq!(values(&original), [prefix.as_slice(), &[4096]].concat());
    }

    #[test]
    fn abandoned_relocations_are_not_visible_on_retry() -> Result<()> {
        let mut table = Table::memory();
        for n in 0..4u8 {
            table.put(vec![1, n], Some(&[n]))?;
        }
        table.save()?;
        table.put(vec![1, 0], Some(&[10; 9]))?;
        table.save()?;
        let snapshot = table.clone();
        let first = table.lookup(&[1, 1])?.unwrap().ptr as u32;
        let second = table.lookup(&[1, 2])?.unwrap().ptr as u32;
        let offsets = |t: &Table| {
            let state = &t.memory_root;
            state
                .displaced
                .as_ref()
                .unwrap()
                .offsets(state.displaced_count)
        };
        let baseline = table.direct_memory_image(false)?;
        {
            let mut cancelled = table.clone();
            cancelled.put(vec![1, 1], Some(&[11; 11]))?;
            cancelled.put(vec![1, 3], Some(&[13; 13]))?;
            assert_eq!(offsets(&cancelled)[1], first);
            assert_eq!(offsets(&cancelled).len(), 3);
        }
        table.put(vec![1, 2], Some(&[12; 12]))?;
        table.save()?;
        assert_eq!(offsets(&table), [64, second]);
        assert_eq!(offsets(&snapshot), [64]);
        assert_eq!(table.get(&[1, 1])?, Some(vec![1]));
        assert_eq!(table.get(&[1, 2])?, Some(vec![12; 12]));
        assert_eq!(snapshot.get(&[1, 2])?, Some(vec![2]));
        let old = snapshot.direct_memory_image(false)?;
        assert_eq!(old.end(), baseline.end());
        assert_eq!(
            old.read(64, (old.end() - 64) as usize)?,
            baseline.read(64, (baseline.end() - 64) as usize)?
        );
        assert!(table.direct_memory_image(false)?.end() > old.end());
        Ok(())
    }

    #[test]
    fn deletion_runs_split_on_stride_change_and_isolate_snapshots() {
        let mut state = MemoryRoot::default();
        let mut op = Removal {
            ptr: 64000,
            at: 65000,
            ..Default::default()
        };
        for _ in 0..5000 {
            assert!(state.push_removal(op));
            op.ptr -= 12;
            op.at += 20;
        }
        let old = state.clone();
        assert!(state.push_removal(op));
        let run = old.removals.as_ref().unwrap();
        assert_eq!(run.count, 1);
        assert_eq!(run.offsets[0].extra, 4999);
        for i in 0..5000 {
            let item = run.offsets[0].get(i);
            assert_eq!(item.ptr, 64000 - 12 * u32::from(i));
            assert_eq!(item.at, 65000 + 20 * u32::from(i));
        }
        op.ptr -= 12;
        op.at += 21;
        assert!(state.push_removal(op));
        op.batch += 1;
        assert!(state.push_removal(op));
        op.slot = Some(0);
        assert!(state.push_removal(op));
        op.ptr += 32768;
        assert!(state.push_removal(op));
        op.at += 65536;
        assert!(state.push_removal(op));
        op.clear_count = 1;
        assert!(state.push_removal(op));
        assert!(state.push_removal(op));
        let current = state.removals.as_ref().unwrap();
        assert_eq!(current.count, 8);
        assert_eq!(current.offsets[0].extra, 5000);
        assert!(current.offsets[1..].iter().all(|run| run.extra == 0));
    }

    #[test]
    fn sealed_removal_blocks_isolate_alternate_drafts_and_bound_stack_depth() {
        let removal = |n: usize| Removal {
            ptr: 64 + n as u32 * 7,
            at: MAX_TAIL as u32,
            batch: (n % 2) as u16,
            ..Default::default()
        };
        let mut current = MemoryRoot::default();
        for n in 0..REMOVAL_BLOCK {
            assert!(current.push_removal(removal(n)));
        }
        let mut other = current.clone();
        let snapshot = current.clone();
        for n in REMOVAL_BLOCK..MAX_HISTORY {
            assert!(current.push_removal(removal(n)));
        }
        assert!(!current.push_removal(removal(MAX_HISTORY)));
        let mut last = removal(REMOVAL_BLOCK);
        last.batch = 1;
        assert!(other.push_removal(last));
        let old = snapshot.removals.unwrap().offsets();
        let fork = other.removals.unwrap().offsets();
        assert_eq!(old.len(), REMOVAL_BLOCK);
        assert_eq!(old.last().unwrap().extra, 0);
        assert_eq!(fork.len(), REMOVAL_BLOCK);
        assert_eq!(fork.last().unwrap().extra, 1);
        assert_eq!(fork.last().unwrap().get(1).ptr, last.ptr);
        let log = current.removals.unwrap();
        let runs = log.offsets();
        assert_eq!(runs.len(), MAX_HISTORY);
        for (i, run) in runs.iter().enumerate() {
            assert_eq!(run.first.ptr, removal(i).ptr);
            assert_eq!(run.extra, 0);
        }
        let mut depth = 1;
        let mut page = log.as_ref();
        while let HistoryPrefix::Page(prev) = &page.previous {
            depth += 1;
            page = prev;
        }
        assert!(depth <= REMOVAL_BLOCK / BATCH_SIZE);
        assert!(matches!(page.previous, HistoryPrefix::Sealed(_)));
    }

    #[test]
    fn deletion_run_starts_another_entry_before_repeat_count_wraps() {
        let mut state = MemoryRoot::default();
        for i in 0..=65536 {
            assert!(state.push_removal(Removal {
                ptr: 64 + i * 7,
                at: 500000,
                ..Default::default()
            }));
        }
        let log = state.removals.unwrap();
        assert_eq!(log.count, 2);
        assert_eq!(log.offsets[0].extra, u16::MAX);
        assert_eq!(log.offsets[1].extra, 0);
        assert_eq!(log.offsets[1].first.ptr, 64 + 65536 * 7);
    }

    #[test]
    fn a_clear_costs_one_entry_and_preserves_a_large_snapshot() -> Result<()> {
        let mut table = Table::memory();
        for n in 0..5000u32 {
            table.put(n.to_be_bytes().to_vec(), Some(&[42]))?;
        }
        table.save()?;
        let snapshot = table.clone();
        table.clear();
        table.save()?;
        let log = table.memory_root.removals.as_deref().unwrap();
        assert_eq!(log.count, 1);
        assert_eq!(log.offsets[0].first.clear_count, 5000);
        assert_eq!(u64::from(log.offsets[0].first.at), snapshot.end());
        assert!(snapshot.memory_root.removals.is_none());
        assert_eq!(snapshot.count(), 5000);
        assert_eq!(snapshot.get(&4999u32.to_be_bytes())?, Some(vec![42]));
        assert_eq!(table.count(), 0);
        Ok(())
    }

    #[test]
    fn replay_keeps_separate_source_and_materialized_byte_limits() -> Result<()> {
        let mut table = Table::memory();
        let size = MAX_SOURCE as usize - 64 - 18;
        table.put(vec![1, 1], Some(&vec![4; size]))?;
        table.put(vec![1, 2], Some(&[]))?;
        table.save()?;
        assert_eq!(table.end(), MAX_SOURCE);
        let image = table.direct_memory_image(false)?;
        assert!(image.end() > MAX_SOURCE);
        assert_eq!(image.read(MAX_SOURCE - 13, 4)?, [4; 4]);
        table.put(vec![1, 3], Some(&[1]))?;
        table.save()?;
        assert!(table.direct_memory_image(false).is_err());
        assert_eq!(image.read(MAX_SOURCE - 13, 4)?, [4; 4]);

        let mut packed = Table::memory();
        for i in 0..350u16 {
            packed.put(i.to_be_bytes().to_vec(), Some(&[5; 3072]))?;
        }
        packed.save()?;
        assert!((MAX_TAIL..MAX_SOURCE).contains(&packed.end()));
        assert!(packed.direct_memory_image(false).is_err());
        Ok(())
    }

    #[test]
    fn two_drafts_do_not_share_uncommitted_offsets() -> Result<()> {
        let mut table = Table::memory();
        for n in 0..15u32 {
            table.put(n.to_be_bytes().to_vec(), Some(&[42]))?;
            table.save()?;
        }
        let mut a = table.clone();
        let mut b = table.clone();
        for n in 15..18u32 {
            let k = n.to_be_bytes().to_vec();
            a.put(k.clone(), Some(&[99; 2]))?;
            b.put(k, Some(&[88; 100]))?;
            a.save()?;
            b.save()?;
        }
        let offsets = |t: &Table| t.memory_root.boundaries();
        assert_eq!(offsets(&table).len(), 14);
        assert_eq!(&offsets(&a)[..14], offsets(&table));
        assert_eq!(&offsets(&b)[..14], offsets(&table));
        assert_ne!(offsets(&a)[16], offsets(&b)[16]);
        for t in [&table, &a, &b] {
            let image = t.direct_memory_image(false)?;
            let ptr = image.memory_root.reserved.as_ref().unwrap().start;
            assert_eq!(replay::span(t, &offsets(t))?, image.end() - ptr);
        }
        Ok(())
    }

    #[test]
    fn in_place_updates_share_locations_but_isolate_values() -> Result<()> {
        let mut original = Table::memory();
        for n in 0..1024_u32 {
            original.put(n.to_be_bytes().to_vec(), Some(&n.to_le_bytes()))?;
        }
        original.save()?;
        let key = 777_u32.to_be_bytes();
        let mut draft = original.clone();
        let (r, updated) = draft.upsert(key.to_vec(), Some(b"rust"))?;
        assert!(updated);
        assert!(Arc::ptr_eq(
            original.rows.as_ref().unwrap(),
            draft.rows.as_ref().unwrap()
        ));
        assert_eq!(draft.value(r)?.as_deref(), Some(b"rust".as_slice()));
        assert_eq!(original.get(&key)?, Some(777_u32.to_le_bytes().to_vec()));
        draft.save()?;
        assert!(Arc::ptr_eq(
            original.rows.as_ref().unwrap(),
            draft.rows.as_ref().unwrap()
        ));
        assert_eq!(original.get(&key)?, Some(777_u32.to_le_bytes().to_vec()));
        assert_eq!(draft.get(&key)?, Some(b"rust".to_vec()));
        Ok(())
    }

    #[test]
    fn same_address_reindexes_capacity_and_null_transitions() -> Result<()> {
        let mut table = Table::memory();
        let key = b"k";
        let initial = table.put(key.to_vec(), Some(b"abcdefghij"))?;
        let before = table.clone();
        let reserved = table.put(key.to_vec(), Some(b"12"))?;
        assert_eq!(initial.ptr, reserved.ptr);
        assert_eq!(initial.offset + 4, reserved.offset);
        assert!(!Arc::ptr_eq(
            before.rows.as_ref().unwrap(),
            table.rows.as_ref().unwrap()
        ));
        assert_eq!(table.get(key)?, Some(b"12".to_vec()));
        assert_eq!(before.get(key)?, Some(b"abcdefghij".to_vec()));
        let before = table.clone();
        table.put(key.to_vec(), Some(b"34"))?;
        assert!(Arc::ptr_eq(
            before.rows.as_ref().unwrap(),
            table.rows.as_ref().unwrap()
        ));
        assert_eq!(before.get(key)?, Some(b"12".to_vec()));
        assert_eq!(table.get(key)?, Some(b"34".to_vec()));
        for value in [Some(&b""[..]), None, Some(&b""[..]), Some(&b"123456"[..])] {
            let before = table.clone();
            let rec = table.put(key.to_vec(), value)?;
            assert_eq!(initial.ptr, rec.ptr);
            assert!(!Arc::ptr_eq(
                before.rows.as_ref().unwrap(),
                table.rows.as_ref().unwrap()
            ));
            assert_eq!(table.get(key)?.as_deref(), value);
            assert_eq!(table.lookup(key)?.unwrap().size, value.map(<[u8]>::len));
        }
        Ok(())
    }
}
