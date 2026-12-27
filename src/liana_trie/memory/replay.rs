//! Reconstruct the CLR generation map for noncanonical direct reads.
//! All addresses and modified nodes below belong to a private view.
use super::super::{Record, Table};
use crate::{Result, check};
use std::borrow::Cow;

pub(super) mod siblings;

const UNSUPPORTED: &str = "unsupported memory split history";

// Current keys can borrow the immutable snapshot. The restored history
// and nested roots own keys decoded from earlier physical records.
type Row<'a> = (Cow<'a, [u8]>, Record);

pub(super) fn entries(source: &Table) -> Result<Vec<Row<'_>>> {
    let count = source.count();
    check(
        source.end() <= super::MAX_SOURCE
            && count <= source.end().min(super::MAX_TAIL).saturating_sub(64) / 7,
        UNSUPPORTED,
    )?;
    let mut rows = Vec::with_capacity(count as usize);
    if let Some(directory) = &source.rows {
        rows.extend(directory.entries().map(|(key, r)| (Cow::Borrowed(key), r)));
    } else {
        rows.extend(
            source
                .index
                .iter()
                .map(|(key, &r)| (Cow::Borrowed(key.as_slice()), r)),
        );
    }
    check(rows.len() == count as usize, UNSUPPORTED)?;
    Ok(rows)
}

#[derive(Clone, Copy)]
enum Link {
    Record(usize),
    Node(usize),
}

// Most nodes on a long shared prefix have exactly one child. Store that
// edge inline and allocate a sorted slice only when the path branches.
type Edge = (u8, Link);
#[derive(Default)]
enum Edges {
    #[default]
    Empty,
    One(Edge),
    Branch(Vec<Edge>),
}

impl Edges {
    fn entries(&self) -> &[Edge] {
        match self {
            Self::Empty => &[],
            Self::One(edge) => std::slice::from_ref(edge),
            Self::Branch(edges) => edges,
        }
    }

    fn find(&self, label: u8) -> std::result::Result<usize, usize> {
        self.entries().binary_search_by_key(&label, |e| e.0)
    }

    fn get(&self, label: u8) -> Option<Link> {
        self.find(label).ok().map(|pos| self.entries()[pos].1)
    }

    fn insert(&mut self, label: u8, link: Link) {
        let next = (label, link);
        match self {
            Self::Empty => *self = Self::One(next),
            Self::One(old) if old.0 == label => *old = next,
            Self::One(old) => {
                *self = Self::Branch(if old.0 < label {
                    vec![*old, next]
                } else {
                    vec![next, *old]
                });
            }
            Self::Branch(edges) => match edges.binary_search_by_key(&label, |e| e.0) {
                Ok(i) => edges[i] = next,
                Err(i) => edges.insert(i, next),
            },
        }
    }

    fn remove(&mut self, label: u8) -> Option<Link> {
        let pos = self.find(label).ok()?;
        if let Self::Branch(edges) = self {
            return Some(edges.remove(pos).1);
        }
        let link = self.entries()[pos].1;
        *self = Self::Empty;
        Some(link)
    }
}

#[derive(Default)]
struct Node {
    terminal: Option<usize>,
    links: Edges,
    address: u64,
    capacity: usize,
    changed: bool,
}

impl Node {
    fn set_record(&mut self, label: Option<u8>, i: usize) {
        self.changed = true;
        if let Some(b) = label {
            self.links.insert(b, Link::Record(i));
        } else {
            self.terminal = Some(i);
        }
    }
}

// The zero-link check needs only the space after the root. Measuring
// uses the same generation map without reading any value or node bytes.
enum Output<'a> {
    Bytes(&'a mut Table, u64),
    Size(u64),
}

impl Output<'_> {
    fn end(&self) -> u64 {
        match self {
            Self::Bytes(image, _) => image.end(),
            Self::Size(end) => *end,
        }
    }

    fn record(&mut self, source: &Table, ptr: u64, end: u64) -> Result<u64> {
        let len = end - ptr;
        if len >= 4096
            && let Self::Bytes(image, limit) = self
        {
            check(
                source.base == 64 && ptr >= source.base && end <= source.end(),
                UNSUPPORTED,
            )?;
            let address = image.end();
            std::sync::Arc::make_mut(&mut image.tail).append_reference(
                &source.tail,
                (ptr - source.base) as usize,
                len as usize,
            );
            // Only materialized bytes count against the scratch budget.
            *limit = limit.saturating_add(len);
            return Ok(address);
        }
        self.append(len, || source.read(ptr, len as usize))
    }

    fn append(&mut self, len: u64, read: impl FnOnce() -> Result<Vec<u8>>) -> Result<u64> {
        match self {
            Self::Bytes(image, limit) => {
                check(image.end() + len <= *limit, UNSUPPORTED)?;
                image.append(&read()?)
            }
            Self::Size(end) => {
                let ptr = *end;
                *end += len;
                Ok(ptr)
            }
        }
    }
}

// Save from the deepest active node up. A new label can force a larger
// allocation. In that case the earlier bytes must remain in the image.
fn flush(
    output: &mut Output<'_>,
    rows: &[Row<'_>],
    nodes: &mut [Node],
    path: &mut Vec<usize>,
    keep: usize,
    append_only: bool,
) -> Result<()> {
    // At most 256 labels and one terminal pointer. Reuse this buffer for
    // the entire descent, including all single-edge generations.
    let mut buffer = [0u8; 7 + 256 * 7];
    while path.len() > keep {
        let i = path.pop().unwrap();
        // A child overwritten at the same address leaves its parent
        // unchanged. Saving that parent again would incorrectly round
        // the exact capacity inherited from an append-only batch.
        if !std::mem::take(&mut nodes[i].changed) {
            continue;
        }
        let node = &nodes[i];
        // Disabled overwrites use the larger of the old reservation and
        // the actual label count. The CLR skips power-of-two growth here.
        let children = node.links.entries().len();
        let slots = if append_only {
            children.max(node.capacity)
        } else {
            children.next_power_of_two().max(node.capacity)
        };
        let relocate = append_only || slots > node.capacity;
        let len = 5 + 7 * slots;
        if relocate && let Some(&parent) = path.last() {
            nodes[parent].changed = true;
        }
        let node = &nodes[i];
        let image = match output {
            Output::Bytes(image, limit) => {
                if relocate {
                    check(image.end() + (len + 2) as u64 <= *limit, UNSUPPORTED)?;
                }
                image
            }
            Output::Size(end) => {
                if relocate {
                    nodes[i].address = *end;
                    nodes[i].capacity = slots;
                    *end += (len + 2) as u64;
                }
                continue;
            }
        };
        let bytes = &mut buffer[..len + 2];
        bytes[..2].copy_from_slice(&(len as u16).to_be_bytes());
        let terminal = node.terminal.map_or(0, |r| rows[r].1.ptr);
        bytes[2..7].copy_from_slice(&terminal.to_be_bytes()[3..]);
        for (edge, &(label, target)) in bytes[7..]
            .as_chunks_mut::<7>()
            .0
            .iter_mut()
            .zip(node.links.entries())
        {
            let (kind, ptr) = match target {
                Link::Record(r) => (1, rows[r].1.ptr),
                Link::Node(n) => (0, nodes[n].address),
            };
            check(ptr != 0, UNSUPPORTED)?;
            edge[..2].copy_from_slice(&[label, kind]);
            edge[2..].copy_from_slice(&ptr.to_be_bytes()[3..]);
        }
        bytes[7 + 7 * children..].fill(0);
        if relocate {
            nodes[i].address = image.append(bytes)?;
            nodes[i].capacity = slots;
        } else {
            image.patch_node(node.address, bytes)?;
        }
    }
    Ok(())
}

pub(super) fn write(
    source: &Table,
    image: &mut Table,
    rows: Vec<Row<'_>>,
    boundaries: &[u32],
    outer: Option<(&[u8], u64)>,
) -> Result<(u64, Option<u64>)> {
    let limit = if source.end() > super::MAX_TAIL {
        super::MAX_TAIL
    } else {
        u64::MAX
    };
    let mut output = Output::Bytes(image, limit);
    // Large zero-filled prefixes can borrow the original snapshot. Keep
    // the header writable for the new node address after replay.
    let node = if let Some((node, at)) = outer {
        output.record(source, 64, at)?;
        output.append(64, || Ok(vec![0; 64]))?;
        Some(node)
    } else {
        None
    };
    replay(source, &mut output, rows, boundaries, node)
}

pub(super) fn nested_span(source: &Table, boundaries: &[u32]) -> Result<u64> {
    if source.memory_root.sibling_slots.is_some() {
        let rows = entries(source)?;
        check(rows.len() == 1, UNSUPPORTED)?;
        let (root, end) = siblings::layout(source, None, boundaries, rows[0].1.ptr)?;
        return Ok(end - root);
    }
    let (at, _, rows) = source.nested_memory_layout()?;
    let mut size = Output::Size(at + 64);
    // The sole parent has a seven-byte header and a single reserved link.
    // Size only uses the length and never materializes the leaf.
    let (_, parent) = replay(
        source,
        &mut size,
        rows.into_iter().map(|(key, r)| (key.into(), r)).collect(),
        boundaries,
        Some(&[0; 14]),
    )?;
    Ok(size.end() - parent.ok_or_else(|| crate::invalid(UNSUPPORTED))?)
}

pub(super) fn span(source: &Table, boundaries: &[u32]) -> Result<u64> {
    check(source.rows.is_some(), UNSUPPORTED)?;
    let rows = entries(source)?;
    let mut size = Output::Size(64);
    let (root, _) = replay(source, &mut size, rows, boundaries, None)?;
    Ok(size.end() - root)
}

// Protocol 1 preserves its original capacity after an in-place shrink.
// The next record starts after that space, including any unused bytes.
fn record_end(source: &Table, key: &[u8], r: Record) -> Result<u64> {
    let length = r.size.unwrap_or_default() as u64;
    let occupied = match r.offset - r.ptr - key.len() as u64 {
        7 => length,
        11 => {
            let cap = crate::storage::pointer(&source.read(r.ptr + 7, 4)?);
            check(cap >= length && r.offset + cap <= source.end(), UNSUPPORTED)?;
            cap
        }
        _ => return Err(crate::invalid(UNSUPPORTED)),
    };
    Ok(r.offset + occupied)
}

// Decode detached roots only on an explicit CLR read. Limit every
// pointer to what already existed at the time of the clear.
fn restore_child(source: &Table, op: super::Removal, rows: &mut Vec<Row<'_>>) -> Result<()> {
    let end = u64::from(op.at);
    let old = super::super::codec::walk_from(
        u64::from(op.ptr),
        5,
        |p, n| {
            check(p + n as u64 <= end, UNSUPPORTED)?;
            source.read(p, n)
        },
        |p| {
            check(p + 7 <= end, UNSUPPORTED)?;
            let (key, record) = source.record(p)?;
            check(record_end(source, &key, record)? <= end, UNSUPPORTED)?;
            Ok((key, record))
        },
    )?;
    check(old.len() == op.clear_count as usize, UNSUPPORTED)?;
    rows.extend(old.into_iter().map(|(key, r)| (key.into(), r)));
    Ok(())
}

fn restore_history(
    source: &Table,
    rows: &mut Vec<Row<'_>>,
    nested: bool,
) -> Result<Vec<(super::Removal, Option<usize>)>> {
    let runs = source
        .memory_root
        .removals
        .as_ref()
        .map(|b| b.offsets())
        .unwrap_or_default();
    let count: usize = runs.iter().map(|run| usize::from(run.extra) + 1).sum();
    check(
        count as u64 <= source.end().min(super::MAX_TAIL).saturating_sub(64) / 7,
        UNSUPPORTED,
    )?;
    let removals = || {
        runs.iter()
            .flat_map(|run| (0..=run.extra).map(|i| run.get(i)))
    };
    let mut displaced = source
        .memory_root
        .displaced
        .as_ref()
        .map(|b| b.offsets(source.memory_root.displaced_count))
        .unwrap_or_default();
    if !runs.is_empty() {
        let mut through = 64;
        let mut total = rows.len() + displaced.len();
        for op in removals() {
            check(
                op.slot.is_some() == nested && op.ptr < op.at && u64::from(op.at) <= source.end(),
                UNSUPPORTED,
            )?;
            total += op.clear_count.max(1) as usize;
        }
        check(
            total as u64 <= (source.end().min(super::MAX_TAIL) - 64) / 7,
            UNSUPPORTED,
        )?;
        rows.reserve(total - rows.len());
        for op in runs.iter().map(|run| run.first) {
            if op.clear_count != 0 {
                if nested {
                    restore_child(source, op, rows)?;
                } else {
                    // A plain tail contains all rows in append order,
                    // including individual removals and relocated versions.
                    let end = u64::from(op.at);
                    while through < end {
                        let (key, r) = source.record(through)?;
                        through = record_end(source, &key, r)?;
                        rows.push((key.into(), r));
                    }
                    check(through == end, UNSUPPORTED)?;
                }
            }
        }
        for op in removals() {
            if op.clear_count == 0 && u64::from(op.ptr) >= through {
                let (key, r) = source.record(u64::from(op.ptr))?;
                rows.push((key.into(), r));
            }
        }
        displaced.retain(|&p| u64::from(p) >= through);
        check(rows.len() + displaced.len() == total, UNSUPPORTED)?;
    }
    if !displaced.is_empty() {
        if !runs.is_empty() {
            // A superseded version may belong to a key deleted later on.
            // Put the newest record of each key first for the lookup below.
            rows.sort_unstable_by(|(ka, a), (kb, b)| ka.cmp(kb).then(b.ptr.cmp(&a.ptr)));
        }
        // Only replay versions superseded by a later row of the same key.
        let live = rows.len();
        rows.reserve(displaced.len());
        for ptr in displaced {
            let (key, old) = source.record(u64::from(ptr))?;
            let k =
                rows[..live].partition_point(|(candidate, _)| candidate.as_ref() < key.as_slice());
            check(
                k < live && rows[k].0 == key && old.ptr < rows[k].1.ptr,
                UNSUPPORTED,
            )?;
            rows.push((key.into(), old));
        }
    }
    rows.sort_unstable_by_key(|(_, r)| r.ptr);
    // Resolve the native pointers before replacing them by private addresses.
    let mut resolved = Vec::with_capacity(count);
    for op in removals() {
        let index = if op.clear_count != 0 {
            None
        } else {
            Some(
                rows.binary_search_by_key(&u64::from(op.ptr), |(_, r)| r.ptr)
                    .map_err(|_| crate::invalid(UNSUPPORTED))?,
            )
        };
        resolved.push((op, index));
    }
    Ok(resolved)
}

struct Generations {
    nodes: Vec<Node>,
    path: Vec<usize>,
}

impl Generations {
    fn new() -> Self {
        Self {
            nodes: vec![Node::default()],
            path: vec![0],
        }
    }

    // A generation path belongs to one root. Siblings share the output
    // file, but a collision in one must never flush another's path.
    fn change(
        &mut self,
        image: &mut Output<'_>,
        rows: &[Row<'_>],
        i: usize,
        erase: bool,
        append_only: bool,
        max_nodes: usize,
    ) -> Result<bool> {
        let Self { nodes, path } = self;
        let mut replaced = false;
        let (key, _) = &rows[i];
        let mut parent = 0;
        let mut depth = 0;
        while let Some(&b) = key.get(depth) {
            let Some(link) = nodes[parent].links.get(b) else {
                break;
            };
            if let Link::Record(old) = link
                && rows[old].0 == *key
            {
                // Replacing a record changes its incoming pointer only.
                // Splitting here would create a spurious generation.
                replaced = true;
                break;
            }
            // Only descend on a collision. Inserting a free label in an
            // ancestor does not close the active path in DBreeze.Net8.
            if let Link::Node(n) = link
                && path.get(depth + 1) == Some(&n)
            {
                parent = n;
                depth += 1;
                continue;
            }
            flush(image, rows, nodes, path, depth + 1, append_only)?;
            parent = match link {
                Link::Node(n) => n,
                Link::Record(old) => {
                    check(!erase, UNSUPPORTED)?;
                    check(nodes.len() < max_nodes, UNSUPPORTED)?;
                    let mut node = Node::default();
                    node.set_record(rows[old].0.get(depth + 1).copied(), old);
                    let n = nodes.len();
                    nodes.push(node);
                    nodes[parent].links.insert(b, Link::Node(n));
                    n
                }
            };
            path.push(parent);
            depth += 1;
        }
        let label = key.get(depth).copied();
        if erase {
            let node = &mut nodes[parent];
            let removed = match label {
                Some(b) => matches!(node.links.remove(b), Some(Link::Record(old)) if old == i),
                None => node.terminal.take() == Some(i),
            };
            check(removed, UNSUPPORTED)?;
            // The CLR retains even an empty generation and its reservation.
            node.changed = true;
            return Ok(false);
        }
        replaced |= label.is_none() && nodes[parent].terminal.is_some();
        nodes[parent].set_record(label, i);
        Ok(replaced)
    }

    fn clear(&mut self) {
        // RemoveAllKids empties the zero node without rewriting
        // detached descendants. Keep its original slot reservation.
        self.nodes.truncate(1);
        self.path.truncate(1);
        self.nodes[0].links = Edges::Empty;
        self.nodes[0].terminal = None;
        self.nodes[0].changed = true;
    }

    fn finish(
        &mut self,
        image: &mut Output<'_>,
        rows: &[Row<'_>],
        append_only: bool,
    ) -> Result<u64> {
        flush(image, rows, &mut self.nodes, &mut self.path, 0, append_only)?;
        self.path.push(0);
        Ok(self.nodes[0].address)
    }
}

fn replay(
    source: &Table,
    image: &mut Output<'_>,
    mut rows: Vec<Row<'_>>,
    boundaries: &[u32],
    outer: Option<&[u8]>,
) -> Result<(u64, Option<u64>)> {
    let nested = outer.is_some();
    let mut parent_ptr = None;
    let mut removals = restore_history(source, &mut rows, nested)?
        .into_iter()
        .peekable();
    let mut end = image.end();
    let mut tree = Generations::new();
    // Every non-root generation requires two physical keys sharing a
    // byte at that depth. Bound the total arena by the replay budget,
    // independently of the depth of any given 16-bit-length key.
    let max_nodes = 1 + source.end().min(super::MAX_TAIL).saturating_sub(64) as usize / 2;
    let append_from = u64::from(source.memory_root.append_from);
    let mut append_only = false;
    let mut batch = 0;
    let mut next = 0;
    loop {
        let ptr = rows.get(next).map_or(u64::MAX, |(_, r)| r.ptr);
        let boundary = boundaries
            .get(batch)
            .map(|offset| u64::from(offset & !super::CHILD_APPEND));
        // A removal precedes a new record at the same offset, but can
        // belong to a later batch than another removal at that offset.
        let erase =
            removals.next_if(|(op, _)| usize::from(op.batch) == batch && u64::from(op.at) <= ptr);
        // Opening the same nested slot twice can also force the parent
        // out before the child. Even an in-place edit may be the last
        // operation of the first batch and leave no new record here.
        if let Some(node) = outer
            && parent_ptr.is_none()
            && source.memory_root.reopened_at != 0
            && erase.as_ref().map_or(ptr, |(op, _)| u64::from(op.at))
                >= u64::from(source.memory_root.reopened_at)
        {
            parent_ptr = Some(image.append(node.len() as u64, || Ok(node.to_vec()))?);
        }
        if erase.is_none()
            && let Some(boundary) = boundary
            && ptr >= boundary
        {
            check(next != 0 && end <= boundary, UNSUPPORTED)?;
            tree.finish(image, &rows, append_only)?;
            if let Some(node) = outer
                && parent_ptr.is_none()
            {
                parent_ptr = Some(image.append(node.len() as u64, || Ok(node.to_vec()))?);
            }
            batch += 1;
            continue;
        }
        let (i, at) = if let Some((op, index)) = erase {
            check(
                index.is_none_or(|i| i < next) && boundary.is_none_or(|b| u64::from(op.at) <= b),
                UNSUPPORTED,
            )?;
            (index, u64::from(op.at))
        } else if next < rows.len() {
            next += 1;
            (Some(next - 1), ptr)
        } else {
            break;
        };
        // No gaps for a plain table. For a nested table the
        // native writer intersperses temporary nodes between records.
        check(at == end || nested && at > end, UNSUPPORTED)?;
        append_only = if nested {
            boundaries
                .get(batch)
                .map_or(source.memory_root.child_append, |end| {
                    end & super::CHILD_APPEND != 0
                })
        } else {
            append_from != 0 && at >= append_from
        };
        let Some(i) = i else {
            tree.clear();
            continue;
        };
        tree.change(image, &rows, i, erase.is_some(), append_only, max_nodes)?;
        if erase.is_some() {
            continue;
        }
        let (key, r) = &rows[i];
        end = record_end(source, key, *r)?;
        rows[i].1.ptr = image.record(source, r.ptr, end)?;
    }
    check(
        removals.next().is_none() && (nested || end == source.end()),
        UNSUPPORTED,
    )?;
    let root = tree.finish(image, &rows, append_only)?;
    if let Some(node) = outer
        && parent_ptr.is_none()
    {
        parent_ptr = Some(image.append(node.len() as u64, || Ok(node.to_vec()))?);
    }
    Ok((root, parent_ptr))
}
