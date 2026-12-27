//! Direct, single-owner access to one LianaTrie without a DBreeze schema.
use super::{Index, Record, codec};
use crate::{
    BlockAddress, Result, Scan, check, invalid,
    storage::{Storage, StorageLayer, pointer},
};
use std::{
    ops::Bound::{Excluded, Unbounded},
    sync::Arc,
};

mod blocks;
mod crud;
mod editor;
mod replacements;
pub use editor::LTrieRootEditor;
mod nested;
mod net8;
mod typed;
pub use nested::{DirectRow, LTrieNestedRead, LTrieNestedTable};
pub use net8::{DetachedLTrieRow, Net8LTrieRootNode, Net8LTrieRow, TrieRootNode};
pub use typed::Net8DirectRow;

fn next_version() -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
fn read<S: Storage>(storage: &S, committed: bool, offset: u64, len: usize) -> Result<Vec<u8>> {
    let v = storage.table_read(committed, offset, len)?;
    check(v.len() == len, "truncated table")?;
    Ok(v)
}

fn load<S: Storage>(storage: &S, width: usize) -> Result<(Index, Vec<u8>)> {
    let root = read(storage, true, 0, 64)?;
    let index = load_index(storage, true, &root, width)?;
    Ok((index, root[2..2 + width].to_vec()))
}
fn load_index<S: Storage>(
    storage: &S,
    committed: bool,
    root: &[u8],
    width: usize,
) -> Result<Index> {
    let bytes = |p, n| read(storage, committed, p, n);
    codec::load(root, width, bytes, |ptr| {
        read_record(storage, committed, ptr)
    })
}
fn read_record<S: Storage>(storage: &S, committed: bool, ptr: u64) -> Result<(Vec<u8>, Record)> {
    let (start, record) = record_header(storage, committed, ptr)?;
    let len = (record.offset - start) as usize;
    Ok((read(storage, committed, start, len)?, record))
}
fn record_header<S: Storage>(storage: &S, committed: bool, ptr: u64) -> Result<(u64, Record)> {
    check(
        (64..=i64::MAX as u64).contains(&ptr),
        "invalid direct pointer",
    )?;
    // Keep the 7-byte header and the optional 4-byte capacity on the
    // stack. Do not fetch payload or key bytes for a partial read.
    let bytes = |p, out: &mut [u8]| {
        check(
            storage.table_read_into(committed, p, out)? == out.len(),
            "truncated table",
        )
    };
    let mut h = [0; 7];
    bytes(ptr, &mut h)?;
    check(h[0] <= 1, "record protocol")?;
    let key_len = pointer(&h[1..3]) as usize;
    let n = pointer(&h[3..]);
    let size = (n < 0x80000000).then_some(n as usize);
    let start = ptr + 7 + 4 * h[0] as u64;
    let offset = start + key_len as u64;
    let len = size.unwrap_or(0) as u64;
    let cap = if h[0] == 1 {
        let mut capacity = [0; 4];
        bytes(ptr + 7, &mut capacity)?;
        pointer(&capacity)
    } else {
        len
    };
    check(
        len <= cap
            && (offset + cap <= storage.length()
                || (!committed
                    && storage.table_read_into(false, offset + cap - 1, &mut [0])? == 1)),
        "invalid record length",
    )?;
    Ok((start, Record { ptr, offset, size }))
}

// Reusable generation nodes are assigned once each in postorder. Only
// use extents allocated by this handle, never offsets from untrusted files.
struct NodeSlot {
    address: u64,
    bytes: usize,
}
enum WriteState {
    Writable,
    // A failed prepare may already have written the old root or patches.
    // Only rollback can return this state to Writable.
    Preparing,
    Prepared {
        link: Vec<u8>,
        nodes: Option<Vec<NodeSlot>>,
        // Once the first finalization attempt starts, it may have persisted
        // the decision even on error. Keep the publication for a retry.
        finalizing: bool,
    },
}

/// Raw byte keys and values. The handle owns its storage and never commits on drop.
/// A row or root view borrows the handle, keeping addresses valid during reads.
pub struct LTrie<S: Storage = StorageLayer> {
    storage: S,
    width: usize,
    committed: Arc<Index>,
    draft: Arc<Index>,
    replacements: Index,
    link: Vec<u8>,
    write_state: WriteState,
    nodes: Vec<NodeSlot>,
    // Node addresses in the codec's deterministic postorder. Cleared on
    // every structural change and allocated only by an explicit staged save.
    staged: Vec<u64>,
    // Published only to draft readers once depth zero has been written.
    staged_root: Option<[u8; 8]>,
    pub table_name: String,
    name_assigned: bool,
    pub dt_table_fixed: i64,
    // These are independent of the writable public DtTableFixed field.
    incarnation: i64,
    record_epoch: u64,
    modified: bool,
    modification_thread: i32,
    modification_session: i32,
}

impl<S: Storage> LTrie<S> {
    /// Like the CLR constructor, accept a nullable storage reference and
    /// identify initialization failures with the LTrie error prefix.
    pub fn new_net8(storage: Option<S>) -> Result<Self> {
        storage
            .ok_or_else(|| std::io::Error::from(crate::utils::FieldError::NullReference))
            .and_then(Self::new)
            .map_err(|error| std::io::Error::other(format!("LTrie init failed: {error}")))
    }
    pub fn new(storage: S) -> Result<Self> {
        let width = usize::from(storage.trie_settings().pointer_length);
        let (index, link) = load(&storage, width)?;
        let committed = Arc::new(index);
        let version = next_version();
        Ok(Self {
            storage,
            width,
            draft: committed.clone(),
            committed,
            link,
            write_state: WriteState::Writable,
            replacements: Index::new(),
            nodes: Vec::new(),
            staged: Vec::new(),
            staged_root: None,
            table_name: String::new(),
            name_assigned: false,
            dt_table_fixed: version,
            incarnation: version,
            record_epoch: 1,
            modified: false,
            modification_thread: -1,
            modification_session: 0,
        })
    }
    pub fn table_name_net8(&self) -> Option<&str> {
        (self.name_assigned || !self.table_name.is_empty()).then_some(self.table_name.as_str())
    }
    pub fn set_table_name_net8(&mut self, name: Option<String>) {
        self.name_assigned = name.is_some();
        self.table_name = name.unwrap_or_default();
    }
    pub fn get_trie_read_node_with_version(&self) -> (LTrieRootNode<'_, S>, i64) {
        (self.get_trie_read_node(), self.dt_table_fixed)
    }
    pub fn draft_root(&self) -> LTrieRootNode<'_, S> {
        self.root(false)
    }
    pub(super) fn prefix_steps(&self, key: &[u8], committed: bool) -> Result<usize> {
        if !committed && !Arc::ptr_eq(&self.committed, &self.draft) {
            // The unmaterialized tree splits leaves at the longest prefix
            // shared by at least two keys. Only the nearest two neighbors
            // on either side can contribute to those two largest depths.
            let before = self
                .draft
                .range::<[u8], _>((Unbounded, Excluded(key)))
                .rev()
                .take(2);
            let after = self
                .draft
                .range::<[u8], _>((std::ops::Bound::Included(key), Unbounded))
                .take(2);
            let (mut one, mut two) = (0, 0);
            for (k, _) in before.chain(after) {
                let n = k.iter().zip(key).take_while(|(a, b)| a == b).count();
                if n > one {
                    two = one;
                    one = n;
                } else {
                    two = two.max(n);
                }
            }
            return Ok(one.min(two + 1));
        }
        let mut ptr = pointer(&self.link);
        let mut steps = 0;
        for &label in key {
            if ptr == 0 {
                break;
            }
            let node = codec::read_node(ptr, self.width, |pos, count| {
                read(&self.storage, true, pos, count)
            })?;
            let Some(kid) = node[self.width..]
                .chunks_exact(self.width + 2)
                .find(|row| row[0] == label && pointer(&row[2..]) != 0)
            else {
                break;
            };
            steps += 1;
            if kid[1] == 1 {
                break;
            }
            check(kid[1] == 0, "invalid child flag")?;
            ptr = pointer(&kid[2..]);
        }
        Ok(steps)
    }
    fn advance_session(&mut self) {
        self.modification_session = if self.modification_session >= 0x3fff_ffff {
            1
        } else {
            self.modification_session + 1
        };
    }
    pub fn modification_thread_id(&mut self, id: i32) {
        if self.modification_thread != id {
            self.advance_session();
        }
        self.modification_thread = id;
    }
    pub fn modification_session_id(&self) -> i32 {
        self.modification_session
    }
    /// End the current modification session even if the supplied ID differs.
    /// Before finalization, unfinished writes roll back with the session.
    pub fn transaction_is_finished(&mut self, _thread_id: i32) -> Result<()> {
        self.advance_session();
        self.modification_thread = -1;
        self.rollback()
    }
    pub fn storage(&self) -> &S {
        &self.storage
    }
    fn writable(&self) -> Result<()> {
        if matches!(self.write_state, WriteState::Writable) {
            Ok(())
        } else {
            Err(crate::utils::FieldError::InvalidOperation.into())
        }
    }
    pub(super) fn index(&self, committed: bool) -> &Index {
        if committed {
            &self.committed
        } else {
            &self.draft
        }
    }
    fn link(&self, p: u64) -> Vec<u8> {
        p.to_be_bytes()[8 - self.width..].to_vec()
    }
    pub fn count(&self, committed: bool) -> u64 {
        self.index(committed).len() as u64
    }
    pub fn get_trie_read_node(&self) -> LTrieRootNode<'_, S> {
        self.root(true)
    }
    pub(super) fn root(&self, committed: bool) -> LTrieRootNode<'_, S> {
        LTrieRootNode {
            tree: self,
            committed,
            block_width: self.width as u8,
        }
    }
    pub fn get_key(&self, key: &[u8], committed: bool, lazy: bool) -> Result<LTrieRow<'_, S>> {
        self.root(committed).get_key(key, lazy)
    }
    /// Scan::committed selects the last completed transaction. Scan::eager loads values.
    pub fn iterate(&self, scan: Scan) -> impl Iterator<Item = Result<LTrieRow<'_, S>>> {
        self.root(scan.is_committed()).iterate(scan)
    }
    pub fn iterate_forward_for_minimal(
        &self,
        committed: bool,
        lazy: bool,
    ) -> Result<LTrieRow<'_, S>> {
        self.root(committed).iterate_forward_for_minimal(lazy)
    }
    pub fn iterate_backward_for_maximal(
        &self,
        committed: bool,
        lazy: bool,
    ) -> Result<LTrieRow<'_, S>> {
        self.root(committed).iterate_backward_for_maximal(lazy)
    }

    fn put(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        skip_existing: bool,
    ) -> Result<(Record, bool)> {
        self.writable()?;
        crud::key_size(key)?;
        let old = self.record_at(key, false);
        if let Some(r) = old {
            if skip_existing {
                return Ok((r, true));
            }
            // Equal payload lengths (including identical null flags) leave
            // both the header and every index entry unchanged. Patching the
            // payload preserves the rollback range without cloning the index.
            if r.size == value.map(<[u8]>::len) {
                if let Some(bytes) = value.filter(|v| !v.is_empty()) {
                    self.storage.table_write_by_offset(r.offset, bytes)?;
                }
                self.modified = true;
                return Ok((r, true));
            }
            // Preserve the adapter's node layout. For large native batches
            // prefer one bottom-up pass over repeated path reads.
            if !S::NET8_COMMIT_ORDER
                && Arc::ptr_eq(&self.draft, &self.committed)
                && self.replacements.len() < 256
            {
                return Ok((self.replace_existing(key, value, r)?, true));
            }
        }
        Ok((self.write_record(key, value, old)?, old.is_some()))
    }

    fn write_record(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        old: Option<Record>,
    ) -> Result<Record> {
        let record = self.write_detached(key, value, old)?;
        self.staged.clear();
        self.staged_root = None;
        self.merge_replacements();
        Arc::make_mut(&mut self.draft).insert(key.to_vec(), record);
        Ok(record)
    }
    fn write_detached(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        old: Option<Record>,
    ) -> Result<Record> {
        self.write_detached_with(key, value, old, |bytes| Ok(pointer(bytes)))
    }
    fn write_detached_with(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        old: Option<Record>,
        address: impl FnOnce(&[u8]) -> Result<u64>,
    ) -> Result<Record> {
        let (reuse, bytes) =
            codec::replacement(key, value, old, |p| read(&self.storage, false, p, 4))?;
        let ptr = if let Some(r) = old.filter(|_| reuse) {
            self.storage.table_write_by_offset(r.ptr, &bytes)?;
            r.ptr
        } else {
            address(&self.storage.table_write_to_the_end(&bytes)?)?
        };
        let size = value.map(<[u8]>::len);
        let offset = ptr + (bytes.len() - size.unwrap_or(0)) as u64;
        let record = Record { ptr, offset, size };
        self.modified = true;
        Ok(record)
    }
    /// Returns the record address and whether the key existed before this call.
    pub fn add(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        skip_existing: bool,
    ) -> Result<(Vec<u8>, bool)> {
        let (record, existed) = self.put(key, value, skip_existing)?;
        Ok((self.link(record.ptr), existed))
    }
    /// Returns the record address, absolute value offset and previous existence.
    pub fn add_partially(
        &mut self,
        key: &[u8],
        part: &[u8],
        start: u32,
    ) -> Result<(Vec<u8>, u64, bool)> {
        self.writable()?;
        let start = start as usize;
        let end = start
            .checked_add(part.len())
            .filter(|&n| n <= i32::MAX as usize)
            .ok_or_else(|| invalid("partial value too large"))?;
        crud::key_size(key)?;
        // An edit inside the existing payload needs neither the surrounding
        // bytes nor a new root. Storage tracks the overwritten range for undo.
        if let Some(record) = self.record_at(key, false)
            && record.size.is_some_and(|len| end <= len)
        {
            if !part.is_empty() {
                self.storage
                    .table_write_by_offset(record.offset + start as u64, part)?;
                self.modified = true;
            }
            return Ok((self.link(record.ptr), record.offset, true));
        }
        let mut bytes = self
            .get_key(key, false, true)?
            .get_full_value(false)?
            .unwrap_or_default();
        if end > bytes.len() {
            bytes.resize(end, 0);
        }
        bytes[start..end].copy_from_slice(part);
        let (record, existed) = self.put(key, Some(&bytes), false)?;
        Ok((self.link(record.ptr), record.offset, existed))
    }
    /// DBreeze pads the resulting address to eight bytes, even on a narrow trie.
    pub fn change_key(&mut self, old: &[u8], new: &[u8]) -> Result<Option<[u8; 8]>> {
        self.writable()?;
        let row = self.get_key(old, false, true)?;
        if !row.exists() {
            return Ok(None);
        }
        crud::key_size(new)?;
        let value = row.get_full_value(false)?;
        // ChangeKey removes the source before inserting the destination.
        // On a self-rename, allocate first so a failure preserves the old key.
        let previous = self.record_at(new, false).filter(|_| old != new);
        let record = self.write_record(new, value.as_deref(), previous)?;
        if old != new {
            Arc::make_mut(&mut self.draft).remove(old);
        }
        Ok(Some(record.ptr.to_be_bytes()))
    }
    pub fn remove(&mut self, key: &[u8], retrieve: bool) -> Result<(bool, Option<Vec<u8>>)> {
        self.writable()?;
        crud::key_size(key)?;
        let Some(r) = self.record_at(key, false) else {
            return Ok((false, None));
        };
        let v = if retrieve {
            r.size
                .map(|n| read(&self.storage, false, r.offset, n))
                .transpose()?
        } else {
            None
        };
        self.modified = true;
        self.staged.clear();
        self.staged_root = None;
        self.merge_replacements();
        Arc::make_mut(&mut self.draft).remove(key);
        Ok((true, v))
    }
    /// With recreation the files are reset immediately. A logical clear can be rolled back.
    pub fn remove_all(&mut self, recreate: bool) -> Result<()> {
        self.clear_root(recreate)?;
        if recreate {
            // Invalidate table-level read roots immediately, before commit.
            self.dt_table_fixed = self.incarnation;
        }
        Ok(())
    }
    fn clear_root(&mut self, recreate: bool) -> Result<()> {
        self.writable()?;
        if recreate {
            self.storage.recreate_files()?;
            self.incarnation = next_version();
            self.nodes.clear();
            self.committed = Arc::default();
            self.link.fill(0);
        }
        self.modified = true;
        self.staged.clear();
        self.staged_root = None;
        self.replacements.clear();
        self.draft = Arc::default();
        Ok(())
    }
    /// Persist draft generation nodes from this depth down. Shallower
    /// nodes and the 64-byte master root remain unpublished until commit.
    /// Calling this again reuses emitted child pointers. A structural edit
    /// invalidates the plan without exposing the old nodes to readers.
    pub fn save_gm_nodes_starting_from(&mut self, index: i32) -> Result<()> {
        self.writable()?;
        self.merge_replacements();
        if !Arc::ptr_eq(&self.committed, &self.draft) {
            let root = self.stage_nodes(index.max(0) as usize)?;
            if index <= 0 {
                self.staged_root = Some(pointer(&root[2..2 + self.width]).to_be_bytes());
            }
        }
        Ok(())
    }
    fn stage_nodes(&mut self, min_depth: usize) -> Result<[u8; 64]> {
        let mut order = 0;
        codec::build_levels(
            &self.draft,
            self.width,
            pointer(&self.link) != 0,
            |depth, node| {
                let pos = order;
                order += 1;
                if let Some(&known) = self.staged.get(pos)
                    && known != 0
                {
                    return Ok(known);
                }
                // No skipped node can be the child of a node emitted this pass.
                if depth < min_depth {
                    return Ok(0);
                }
                let address = pointer(&self.storage.table_write_to_the_end(node)?);
                if self.staged.len() <= pos {
                    self.staged.resize(pos + 1, 0);
                }
                self.staged[pos] = address;
                Ok(address)
            },
        )
    }
    /// Prepare once. A failed prepare requires rollback before another write.
    pub fn itr_commit(&mut self) -> Result<()> {
        if !self.modified
            || matches!(
                self.write_state,
                WriteState::Prepared {
                    finalizing: false,
                    ..
                }
            )
        {
            return Ok(());
        }
        self.writable()?;
        self.write_state = WriteState::Preparing;
        self.stage_replacements()?;
        let mut layout = None;
        // A table containing only data blocks also needs the 64-byte
        // root with its protocol, signature and zero record count.
        let link = if !self.draft.is_empty() && Arc::ptr_eq(&self.committed, &self.draft) {
            self.link.clone()
        } else {
            let mut next = Vec::new();
            let root = if self.staged.is_empty() {
                let slot = self.width + 2;
                let mut old = self.nodes.iter();
                codec::build_levels(
                    &self.draft,
                    self.width,
                    pointer(&self.link) != 0,
                    |_, node| {
                        // Reserve 1, 2, 4, ..., 256 child slots as in WriteSelf.
                        // Zeros in unused slots are null links. Shrinks keep
                        // their old capacity and fit in the same rollback range.
                        let kids = node.len() / slot - 1;
                        let required = slot * (1 + kids.next_power_of_two());
                        let prior = old.next().filter(|n| required <= n.bytes);
                        let bytes = prior.map_or(required, |n| n.bytes);
                        node.resize(bytes, 0);
                        node[..2].copy_from_slice(&((bytes - 2) as u16).to_be_bytes());
                        let address = if let Some(n) = prior {
                            self.storage.table_write_by_offset(n.address, node)?;
                            n.address
                        } else {
                            pointer(&self.storage.table_write_to_the_end(node)?)
                        };
                        next.push(NodeSlot { address, bytes });
                        Ok(address)
                    },
                )?
            } else {
                self.stage_nodes(0)?
            };
            layout = Some(next);
            self.storage.table_write_by_offset(0, &root)?;
            root[2..2 + self.width].to_vec()
        };
        self.storage.transactional_commit()?;
        self.write_state = WriteState::Prepared {
            link,
            nodes: layout,
            finalizing: false,
        };
        Ok(())
    }
    pub(super) fn check_commit_finish(&self) -> Result<()> {
        if self.modified && !matches!(self.write_state, WriteState::Prepared { .. }) {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        Ok(())
    }

    /// Publish the prepared root. After a finish error retry this method
    /// without writing or rolling back. An uncertain remote requires reopen.
    pub fn itr_commit_finished(&mut self) -> Result<()> {
        if !self.modified {
            return Ok(());
        }
        let WriteState::Prepared { finalizing, .. } = &mut self.write_state else {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        };
        *finalizing = true;
        self.storage.transactional_commit_is_finished()?;
        self.record_epoch = self.record_epoch.wrapping_add(1);
        let WriteState::Prepared { link, nodes, .. } =
            std::mem::replace(&mut self.write_state, WriteState::Writable)
        else {
            unreachable!("prepared root retained through finish")
        };
        if let Some(nodes) = nodes {
            self.nodes = nodes;
        }
        self.link = link;
        self.publish_index();
        self.staged = Vec::new();
        self.staged_root = None;
        self.modified = false;
        self.dt_table_fixed = next_version();
        Ok(())
    }
    pub fn commit(&mut self) -> Result<()> {
        self.writable()?;
        self.itr_commit()?;
        self.itr_commit_finished()
    }
    pub fn rollback(&mut self) -> Result<()> {
        if matches!(
            self.write_state,
            WriteState::Prepared {
                finalizing: true,
                ..
            }
        ) {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        if !self.modified {
            return Ok(());
        }
        self.storage.transactional_rollback()?;
        if !matches!(self.write_state, WriteState::Writable) {
            self.record_epoch = self.record_epoch.wrapping_add(1);
        }
        self.write_state = WriteState::Writable;
        self.staged = Vec::new();
        self.staged_root = None;
        self.replacements.clear();
        self.draft = self.committed.clone();
        self.modified = false;
        self.dt_table_fixed = next_version();
        Ok(())
    }

    /// The first eight bytes contain the address followed by capacity and used length.
    /// The high bit of the last field distinguishes null from an empty block.
    pub fn insert_data_block(
        &mut self,
        initial: Option<BlockAddress>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        self.insert_block(initial, data, self.width)
    }
    fn insert_block(
        &mut self,
        initial: Option<BlockAddress>,
        data: Option<&[u8]>,
        width: usize,
    ) -> Result<BlockAddress> {
        self.writable()?;
        let mut addr = initial.unwrap_or_default();
        let (p, cap) = crate::storage::block_descriptor(&addr, width)?
            .map_or((0, 0), |b| (b.offset, b.capacity));
        if cap > 0 {
            read(&self.storage, false, p + cap - 1, 1)?;
        }
        self.modified = true;
        let Some(data) = data else {
            addr[12..].copy_from_slice(&0x80000000u32.to_be_bytes());
            return Ok(addr);
        };
        check(data.len() <= i32::MAX as usize, "block too large")?;
        let size = (data.len() as u32).to_be_bytes();
        if p == 0 || cap == 0 || data.len() as u64 > cap {
            let next = pointer(&self.storage.table_write_to_the_end(data)?);
            addr[..8].copy_from_slice(&next.to_be_bytes());
            addr[8..12].copy_from_slice(&size);
        } else if !data.is_empty() {
            self.storage.table_write_by_offset(p, data)?;
        }
        addr[12..].copy_from_slice(&size);
        Ok(addr)
    }
    pub fn select_data_block(
        &self,
        addr: &BlockAddress,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        self.select_block(addr, committed, self.width)
    }
    fn select_block(
        &self,
        addr: &BlockAddress,
        committed: bool,
        width: usize,
    ) -> Result<Option<Vec<u8>>> {
        let Some(block) = crate::storage::block_descriptor(addr, width)? else {
            return Ok(None);
        };
        block
            .length
            .map(|len| read(&self.storage, committed, block.offset, len))
            .transpose()
    }
}
/// A read view of the root. The committed view remains usable through the
/// prepare phase. Mutable access requires dropping all borrowed views first.
pub struct LTrieRootNode<'a, S: Storage = StorageLayer> {
    pub tree: &'a LTrie<S>,
    pub(super) committed: bool,
    block_width: u8,
}
impl<'a, S: Storage> LTrieRootNode<'a, S> {
    pub fn new(tree: &'a LTrie<S>) -> Self {
        tree.get_trie_read_node()
    }
    pub fn records_count(&self) -> u64 {
        self.tree.count(self.committed)
    }
    pub fn empty_pointer(&self) -> Vec<u8> {
        vec![0; self.tree.width]
    }
    pub fn link_to_zero_node(&self) -> &'a [u8] {
        if !self.committed {
            if let WriteState::Prepared { link, .. } = &self.tree.write_state {
                return link;
            }
            if let Some(ref staged) = self.tree.staged_root {
                return &staged[8 - self.tree.width..];
            }
        }
        &self.tree.link
    }
    pub fn get_key(&self, key: &[u8], lazy: bool) -> Result<LTrieRow<'a, S>> {
        self.lookup(key, lazy, !self.committed)
    }
    fn lookup(&self, key: &[u8], lazy: bool, generation_map: bool) -> Result<LTrieRow<'a, S>> {
        let index = self.tree.index(self.committed);
        let rec = self.tree.record_at(key, self.committed);
        // Generation map lookups at an internal node return the link only.
        let terminal = generation_map
            && rec.is_some()
            && (key.is_empty()
                || index
                    .range::<[u8], _>((Excluded(key), Unbounded))
                    .next()
                    .is_some_and(|(next, _)| next.starts_with(key)));
        self.row(key.to_vec(), rec, lazy, terminal)
    }
    fn row(
        &self,
        key: Vec<u8>,
        record: Option<Record>,
        lazy: bool,
        link_only: bool,
    ) -> Result<LTrieRow<'a, S>> {
        let mut row = LTrieRow {
            key,
            record,
            has_key: true,
            ..LTrieRow::new(self)
        };
        if let Some(r) = record
            && !link_only
        {
            row.value_full_length = r.size.unwrap_or(0) as u32;
            row.value_start_pointer = r.offset as i64;
            if !lazy {
                row.value = row.get_full_value(self.committed)?;
                row.value_is_read_out = true;
                if row.value_full_length == 0 {
                    row.value_start_pointer = 0;
                }
            }
        }
        Ok(row)
    }
    fn scan_row(&self, key: Vec<u8>, record: Record, lazy: bool) -> Result<LTrieRow<'a, S>> {
        let record = if !self.committed && !self.tree.replacements.is_empty() {
            self.tree.replacements.get(&key).copied().unwrap_or(record)
        } else {
            record
        };
        // A zero-length key is present even when its payload ends at EOF.
        self.row(key, Some(record), lazy, lazy)
    }
    pub fn iterate(
        &self,
        scan: Scan,
    ) -> impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S> {
        let root = self.tree.root(self.committed);
        let lazy = !scan.is_eager();
        scan.index_rows(self.tree.index(self.committed))
            .map(move |pair| {
                let (key, r) = pair?;
                root.scan_row(key, r, lazy)
            })
    }
    fn extreme(&self, last: bool, lazy: bool) -> Result<LTrieRow<'a, S>> {
        let index = self.tree.index(self.committed);
        let entry = if last {
            index.last_key_value()
        } else {
            index.first_key_value()
        };
        match entry {
            Some((k, &r)) => self.scan_row(k.clone(), r, lazy),
            None => Ok(LTrieRow::new(self)),
        }
    }
    pub fn iterate_forward_for_minimal(&self, lazy: bool) -> Result<LTrieRow<'a, S>> {
        self.extreme(false, lazy)
    }
    pub fn iterate_backward_for_maximal(&self, lazy: bool) -> Result<LTrieRow<'a, S>> {
        self.extreme(true, lazy)
    }
}

/// Decode a public LinkToValue. The array can be padded to any width, but
/// offsets must fit a positive Int64. Never silently truncate a high byte.
fn row_address(bytes: &[u8]) -> u64 {
    let extra = bytes.len().saturating_sub(8);
    let (padding, address) = bytes.split_at(extra);
    if padding.iter().any(|&b| b != 0) {
        return 0;
    }
    let address = pointer(address);
    if address > i64::MAX as u64 {
        0
    } else {
        address
    }
}

/// Distinguish an absent record with exists(). An existing record may store null.
pub struct LTrieRow<'a, S: Storage = StorageLayer> {
    pub root: LTrieRootNode<'a, S>,
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
    pub value_is_read_out: bool,
    pub value_start_pointer: i64,
    pub value_full_length: u32,
    record: Option<Record>,
    // A missing extreme has a null key, unlike a lookup for an empty byte key.
    has_key: bool,
    // Only the explicit .NET property setter can supply a link whose
    // length differs from the table's configured pointer width.
    assigned_link: Option<Box<[u8]>>,
}
impl<'a, S: Storage> LTrieRow<'a, S> {
    pub fn new(root: &LTrieRootNode<'a, S>) -> Self {
        Self {
            root: LTrieRootNode { ..*root },
            key: Vec::new(),
            value: None,
            value_is_read_out: false,
            value_start_pointer: -1,
            value_full_length: 0,
            record: None,
            has_key: false,
            assigned_link: None,
        }
    }
    /// A failed point lookup keeps its key. A new row or the missing
    /// extreme of an empty tree has no key, unlike an empty byte key.
    pub fn key_bytes(&self) -> Option<&[u8]> {
        (self.has_key || !self.key.is_empty()).then_some(self.key.as_slice())
    }
    pub fn exists(&self) -> bool {
        self.link_address().is_some()
    }
    pub fn link_to_value(&self) -> Vec<u8> {
        if let Some(link) = &self.assigned_link {
            return link.to_vec();
        }
        self.root.tree.link(self.record.map_or(0, |r| r.ptr))
    }
    /// Keep the key and discard all data cached for the old physical address.
    pub fn set_link_to_value(&mut self, link: impl Into<Box<[u8]>>) {
        self.assigned_link = Some(link.into());
        self.record = None;
        self.value = None;
        self.value_is_read_out = false;
        self.value_start_pointer = -1;
        self.value_full_length = 0;
    }
    /// Start a new lazy read of a record without inheriting another
    /// row's key, loaded bytes or cached address. No I/O until first read.
    pub fn from_link(root: &LTrieRootNode<'a, S>, link: impl Into<Box<[u8]>>) -> Self {
        let mut row = Self::new(root);
        row.set_link_to_value(link);
        row
    }
    fn link_address(&self) -> Option<u64> {
        if let Some(link) = &self.assigned_link {
            let address = row_address(link);
            return (address != 0).then_some(address);
        }
        self.record.map(|r| r.ptr)
    }
    fn resolve_record(&self, committed: bool) -> Result<Option<Record>> {
        if self.assigned_link.is_none() {
            return Ok(self.record);
        }
        if self.value_start_pointer >= 0 && self.record.is_some() {
            return Ok(self.record);
        }
        let Some(ptr) = self.link_address() else {
            return Ok(None);
        };
        record_header(&self.root.tree.storage, committed, ptr).map(|(_, r)| Some(r))
    }
    /// Read and update the public address and length as in LTrieRow.GetFullValue.
    pub fn read_full_value(&mut self, committed: bool) -> Result<Option<Vec<u8>>> {
        self.read_partial_value(0, u32::MAX, committed)
    }
    /// Point lookups ending at an internal draft node initially return
    /// just a link. The first non-empty read fills in the payload address.
    /// For a committed read even a zero-length request refreshes the header.
    /// The bytes themselves stay lazy and ValueIsReadOut does not change.
    pub fn read_partial_value(
        &mut self,
        start: u32,
        length: u32,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        let current = if self.value_is_read_out {
            None
        } else {
            self.resolve_record(committed)?
        };
        let bytes = self.read_bytes(current, start, length, committed)?;
        if self.value_start_pointer < 0
            && let Some(record) = current
        {
            self.record = Some(record);
            self.value_full_length = record.size.unwrap_or_default() as u32;
            if committed || bytes.as_ref().is_some_and(|v| !v.is_empty()) {
                self.value_start_pointer = record.offset as i64;
            }
        }
        Ok(bytes)
    }
    pub fn get_full_value(&self, committed: bool) -> Result<Option<Vec<u8>>> {
        self.get_partial_value(0, u32::MAX, committed)
    }
    pub fn get_partial_value(
        &self,
        start: u32,
        length: u32,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        let current = if self.value_is_read_out {
            None
        } else {
            self.resolve_record(committed)?
        };
        self.read_bytes(current, start, length, committed)
    }
    fn read_bytes(
        &self,
        current: Option<Record>,
        start: u32,
        length: u32,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        let (offset, n) = if self.value_is_read_out {
            let Some(bytes) = &self.value else {
                return Ok(None);
            };
            (0, bytes.len())
        } else if let Some(Record {
            offset,
            size: Some(n),
            ..
        }) = current
        {
            (offset, n)
        } else {
            return Ok(None);
        };
        let Some(part) = net8::range(n, start, length) else {
            return Ok(None);
        };
        if part.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let start = part.start;
        let len = part.len();
        if self.value_is_read_out
            && let Some(bytes) = &self.value
        {
            return bytes
                .get(start..start + len)
                .map(|p| Some(p.to_vec()))
                .ok_or_else(|| invalid("incomplete loaded value"));
        }
        read(
            &self.root.tree.storage,
            committed,
            offset + start as u64,
            len,
        )
        .map(Some)
    }
}
