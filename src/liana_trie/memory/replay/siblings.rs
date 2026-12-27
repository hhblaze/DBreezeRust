//! Multiple first-level roots in the value of one MEMORY record.
//! Rebuild addresses only in the private CLR view. Never publish a
//! translated pointer to the actual in-memory index.
use super::super::{CHILD_APPEND, MAX_SOURCE, MAX_TAIL, PARENT, Removal, leaf};
use super::{Generations, Output, Row, Table, UNSUPPORTED, check, record_end, restore_child};
use crate::{
    Result, invalid,
    liana_trie::{Record, codec},
    storage::pointer,
};
use std::borrow::Cow;

struct Child {
    slot: usize,
    header: [u8; 64],
    count: u64,
    expected: u64,
    tree: Generations,
    active: bool,
    append_only: Option<bool>,
    max_nodes: usize,
}

impl Child {
    fn publish(&mut self, out: &mut Output<'_>, rows: &[Row<'_>], value: u64) -> Result<()> {
        let append_only = self
            .append_only
            .take()
            .ok_or_else(|| invalid(UNSUPPORTED))?;
        if !self.active {
            return Ok(());
        }
        let address = self.tree.finish(out, rows, append_only)?;
        self.active = false;
        self.header[..2].copy_from_slice(&[1, 1]);
        self.header[2..7].copy_from_slice(&address.to_be_bytes()[3..]);
        self.header[7..15].copy_from_slice(&self.count.to_be_bytes());
        self.header[15..33].copy_from_slice(b"dbreeze.tiesky.com");
        self.patch(out, value)
    }

    fn patch(&self, out: &mut Output<'_>, value: u64) -> Result<()> {
        if let Output::Bytes(image, _) = out {
            image.patch_root(value + self.slot as u64 * 64, &self.header)?;
        }
        Ok(())
    }
}

struct Directory {
    children: Vec<Child>,
    rows: Vec<Row<'static>>,
    owners: Vec<usize>,
    parents: Vec<Record>,
    removals: Vec<Erase>,
}

struct Erase {
    op: Removal,
    owner: usize,
    row: Option<usize>,
}

fn child_index(children: &[Child], slot: u32) -> Result<usize> {
    children
        .binary_search_by_key(&(slot as usize), |c| c.slot)
        .map_err(|_| invalid(UNSUPPORTED))
}

// Child records are interleaved with temporary Rust nodes. Their native
// addresses establish the insertion order; the key alone is ambiguous.
fn directory(source: &Table, key: &[u8], parent: Record, slots: &[u64]) -> Result<Directory> {
    let len = parent.size.unwrap_or_default();
    let mut children = Vec::new();
    let mut edits = Vec::new();
    let budget = (source.end().min(MAX_TAIL) - 64) / 7;
    check(
        len.is_multiple_of(64) && len > 0 && parent.offset + len as u64 <= source.end(),
        UNSUPPORTED,
    )?;
    // Visit only slots actually opened by the caller. Check gaps by page
    // so even very sparse parents need no buffer per empty slot.
    let occupied = slots.iter().enumerate().flat_map(|(i, &word)| {
        let mut bits = word;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let bit = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(i * 64 + bit)
        })
    });
    let mut next = 0;
    for slot in occupied {
        check(slot < len / 64, UNSUPPORTED)?;
        source.check_empty_slots(parent.offset + next as u64, slot * 64 - next)?;
        next = (slot + 1) * 64;
        let at = parent.offset + (slot * 64) as u64;
        let header = source.read(at, 64)?;
        let count = pointer(&header[7..15]);
        check(count <= budget - edits.len() as u64, UNSUPPORTED)?;
        let index = codec::load(&header, 5, |p, n| source.read(p, n), |p| source.record(p))?;
        let owner = children.len();
        children.push(Child {
            slot,
            header: [0; 64],
            count: 0,
            expected: count,
            tree: Generations::new(),
            active: false,
            append_only: None,
            max_nodes: 0,
        });
        edits.extend(
            index
                .into_iter()
                .map(|(key, r)| ((Cow::Owned(key), r), owner)),
        );
    }
    source.check_empty_slots(parent.offset + next as u64, len - next)?;
    check(children.len() >= 2, UNSUPPORTED)?;
    let state = &source.memory_root;
    let mut parents = Vec::new();
    if let Some(history) = &state.displaced {
        let slots = state
            .displaced_slots
            .as_ref()
            .ok_or_else(|| invalid(UNSUPPORTED))?;
        let n = state.displaced_count;
        check(edits.len() as u64 + u64::from(n) <= budget, UNSUPPORTED)?;
        for (ptr, slot) in history.offsets(n).into_iter().zip(slots.offsets(n)) {
            let (old, r) = source.record(ptr.into())?;
            if slot == PARENT {
                check(old == key, UNSUPPORTED)?;
                parents.push(r);
            } else {
                let owner = child_index(
                    &children,
                    slot.checked_sub(1).ok_or_else(|| invalid(UNSUPPORTED))?,
                )?;
                edits.push(((Cow::Owned(old), r), owner));
            }
        }
    }
    parents.push(parent);
    check(parents[0].ptr == 64, UNSUPPORTED)?;
    let mut removals = Vec::new();
    if let Some(history) = &state.removals {
        let mut detached = Vec::new();
        for run in history.offsets() {
            let owner = child_index(
                &children,
                run.first.slot.ok_or_else(|| invalid(UNSUPPORTED))?,
            )?;
            for i in 0..=run.extra {
                let op = run.get(i);
                check(
                    op.ptr < op.at
                        && u64::from(op.at) <= source.end()
                        && edits.len() as u64 + u64::from(op.clear_count.max(1)) <= budget,
                    UNSUPPORTED,
                )?;
                if op.clear_count == 0 {
                    let (key, r) = source.record(u64::from(op.ptr))?;
                    edits.push(((Cow::Owned(key), r), owner));
                } else {
                    restore_child(source, op, &mut detached)?;
                    edits.extend(detached.drain(..).map(|row| (row, owner)));
                }
                removals.push(Erase {
                    op,
                    owner,
                    row: None,
                });
            }
        }
    }
    edits.sort_unstable_by_key(|((_, record), _)| record.ptr);
    // Resolve each deletion while pointers still refer to the native
    // table. Reinserting an identical key creates a different record.
    for action in &mut removals {
        if action.op.clear_count == 0 {
            let index = edits
                .binary_search_by_key(&u64::from(action.op.ptr), |((_, r), _)| r.ptr)
                .map_err(|_| invalid(UNSUPPORTED))?;
            check(edits[index].1 == action.owner, UNSUPPORTED)?;
            action.row = Some(index);
        }
    }
    for ((key, _), owner) in &edits {
        children[*owner].max_nodes += key.len();
    }
    for child in &mut children {
        child.max_nodes = 1 + child.max_nodes.min(MAX_TAIL as usize) / 2;
    }
    let (rows, owners) = edits.into_iter().unzip();
    Ok(Directory {
        children,
        rows,
        owners,
        parents,
        removals,
    })
}

struct Parent {
    label: Option<u8>,
    record: u64,
    value: u64,
    size: usize,
    node: Option<u64>,
}

impl Parent {
    fn save(&mut self, out: &mut Output<'_>) -> Result<()> {
        check(self.record >= 64, UNSUPPORTED)?;
        let bytes = || leaf(&[(self.record, self.label)], 1, false);
        if let Some(ptr) = self.node {
            if let Output::Bytes(image, _) = out {
                image.patch_node(ptr, &bytes()?)?;
            }
        } else {
            self.node = Some(out.append(14, bytes)?);
        }
        Ok(())
    }

    fn move_to(
        &mut self,
        out: &mut Output<'_>,
        source: &Table,
        record: Record,
        children: &[Child],
    ) -> Result<u64> {
        let size = record.size.unwrap_or_default();
        check(size > self.size && size.is_multiple_of(64), UNSUPPORTED)?;
        let end = record.offset + size as u64;
        self.record = out.record(source, record.ptr, end)?;
        self.value = self.record + (record.offset - record.ptr);
        self.size = size;
        // A relocation copies the previous commit's headers. Changes in
        // this batch are published only into the most recent parent.
        for child in children.iter().take_while(|c| c.slot < size / 64) {
            child.patch(out, self.value)?;
        }
        if self.node.is_some() {
            self.save(out)?;
        }
        Ok(end)
    }
}

pub(in crate::liana_trie::memory) fn layout(
    source: &Table,
    image: Option<&mut Table>,
    boundaries: &[u32],
    current: u64,
) -> Result<(u64, u64)> {
    let state = &source.memory_root;
    let slots = state
        .sibling_slots
        .as_ref()
        .ok_or_else(|| invalid(UNSUPPORTED))?;
    check(
        source.base == 64 && source.end() <= MAX_SOURCE && !state.incomplete && !source.append_only,
        UNSUPPORTED,
    )?;
    let (key, latest) = source.record(current)?;
    let Directory {
        mut children,
        mut rows,
        owners,
        parents,
        removals,
    } = directory(source, &key, latest, &slots.bits)?;
    let registrations = slots
        .writes
        .as_ref()
        .ok_or_else(|| invalid(UNSUPPORTED))?
        .offsets();
    let first_multi = usize::from(registrations[0].batch);
    let mut registrations = registrations.into_iter().peekable();
    let mut touches = Vec::new();
    if let Some(history) = &slots.touches {
        for touch in history.offsets() {
            let index = rows
                .binary_search_by_key(&u64::from(touch.ptr), |(_, r)| r.ptr)
                .map_err(|_| invalid(UNSUPPORTED))?;
            touches.push((touch, index));
        }
    }
    let mut touches = touches.into_iter().peekable();
    let mut removed = 0;
    let mut removals = removals.into_iter().peekable();
    let mut out = match image {
        Some(table) => Output::Bytes(
            table,
            if source.end() > MAX_TAIL {
                MAX_TAIL
            } else {
                u64::MAX
            },
        ),
        None => Output::Size(64),
    };
    let mut parent = Parent {
        label: key.first().copied(),
        record: 0,
        value: 0,
        size: 0,
        node: None,
    };
    let mut versions = parents.into_iter().peekable();
    let mut order = Vec::new();
    let mut end = 64;
    let mut next = 0;
    for (batch, boundary) in boundaries
        .iter()
        .copied()
        .map(|b| u64::from(b & !CHILD_APPEND))
        .chain([source.end()])
        .enumerate()
    {
        if batch < first_multi {
            // Before the second slot opened the original boundary flag
            // fully describes the policy of the only possible child.
            let slot = state.first_slot.ok_or_else(|| invalid(UNSUPPORTED))?;
            let owner = child_index(&children, slot)?;
            let boundary = boundaries.get(batch).ok_or_else(|| invalid(UNSUPPORTED))?;
            children[owner].append_only = Some(boundary & CHILD_APPEND != 0);
            order.push(owner);
        }
        while let Some(edit) = registrations.next_if(|edit| usize::from(edit.batch) == batch) {
            let owner = child_index(&children, edit.slot)?;
            children[owner].append_only = Some(edit.append_only);
            order.push(owner);
        }
        loop {
            let first = versions.peek().map_or(u64::MAX, |r| r.ptr);
            let row = rows.get(next).map_or(u64::MAX, |(_, r)| r.ptr);
            let ptr = first.min(row);
            if let Some((touch, index)) = touches.next_if(|(touch, _)| {
                usize::from(touch.batch) == batch
                    && touch.after == removed
                    && u64::from(touch.at) <= ptr
            }) {
                check(
                    index < next && u64::from(touch.at) >= end && u64::from(touch.at) <= boundary,
                    UNSUPPORTED,
                )?;
                let child = &mut children[owners[index]];
                let append_only = child.append_only.ok_or_else(|| invalid(UNSUPPORTED))?;
                let replaced = child.tree.change(
                    &mut out,
                    &rows,
                    index,
                    false,
                    append_only,
                    child.max_nodes,
                )?;
                check(replaced, UNSUPPORTED)?;
                child.active = true;
                continue;
            }
            let erase = removals.next_if(|item| {
                usize::from(item.op.batch) == batch && u64::from(item.op.at) <= ptr
            });
            if erase.is_none() && ptr >= boundary {
                break;
            }
            let at = erase.as_ref().map_or(ptr, |item| u64::from(item.op.at));
            check(at >= end && at <= boundary, UNSUPPORTED)?;
            if parent.node.is_none() && state.reopened_at != 0 && at >= u64::from(state.reopened_at)
            {
                parent.save(&mut out)?;
            }
            if erase.is_none() && first < row {
                end = parent.move_to(&mut out, source, versions.next().unwrap(), &children)?;
            } else {
                let owner = erase
                    .as_ref()
                    .map_or_else(|| owners[next], |item| item.owner);
                let child = &mut children[owner];
                check(child.slot < parent.size / 64, UNSUPPORTED)?;
                let append_only = child.append_only.ok_or_else(|| invalid(UNSUPPORTED))?;
                child.active = true;
                if let Some(action) = erase {
                    removed += 1;
                    if let Some(index) = action.row {
                        check(index < next && child.count != 0, UNSUPPORTED)?;
                        child.tree.change(
                            &mut out,
                            &rows,
                            index,
                            true,
                            append_only,
                            child.max_nodes,
                        )?;
                        child.count -= 1;
                    } else {
                        check(child.count == u64::from(action.op.clear_count), UNSUPPORTED)?;
                        child.tree.clear();
                        child.count = 0;
                    }
                    continue;
                }
                let replaced = child.tree.change(
                    &mut out,
                    &rows,
                    next,
                    false,
                    append_only,
                    child.max_nodes,
                )?;
                let (key, r) = &rows[next];
                end = record_end(source, key, *r)?;
                rows[next].1.ptr = out.record(source, ptr, end)?;
                child.count += u64::from(!replaced);
                next += 1;
            }
        }
        check(end <= boundary, UNSUPPORTED)?;
        if parent.node.is_none() && state.reopened_at != 0 {
            parent.save(&mut out)?;
        }
        // The coordinator saves modified children in registration order,
        // then saves a still-pending parent generation.
        for owner in order.drain(..) {
            children[owner].publish(&mut out, &rows, parent.value)?;
        }
        if parent.node.is_none() {
            parent.save(&mut out)?;
        }
    }
    check(
        versions.next().is_none()
            && registrations.next().is_none()
            && touches.next().is_none()
            && next == rows.len()
            && removals.next().is_none()
            && children
                .iter()
                .all(|c| c.count == c.expected && c.header[0] == 1),
        UNSUPPORTED,
    )?;
    Ok((parent.node.ok_or_else(|| invalid(UNSUPPORTED))?, out.end()))
}
