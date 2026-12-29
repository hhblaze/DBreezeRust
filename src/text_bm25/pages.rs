//! Persistent sorted pages over DBreeze dynamic data blocks. Only pages on
//! changed paths are copied. The old root remains readable throughout Commit.
use super::{storage::Head, *};
use crate::{BlockAddress, Transaction};

pub(super) type Link = [u64; 3]; // birth revision, offset, capacity/length
pub(super) type Changes = BTreeMap<Vec<u8>, Vec<u8>>; // empty value removes a key
type Entry = (Vec<u8>, Vec<u8>);
const MIN: usize = 4096;
const START: usize = 16;
const LIMIT: usize = 30;
pub(super) const CLASSES: usize = LIMIT - 12 + 1;
const MAGIC: &[u8] = b"BMPG";

fn u64be(bytes: &[u8]) -> Result<u64> {
    Ok(u64::from_be_bytes(
        bytes.try_into().map_err(|_| invalid(CORRUPT))?,
    ))
}
fn link(data: &[u8]) -> Result<Link> {
    require(data.len() == 24, CORRUPT)?;
    Ok([
        u64be(&data[..8])?,
        u64be(&data[8..16])?,
        u64be(&data[16..])?,
    ])
}
fn encode(v: Link) -> Vec<u8> {
    v.into_iter().flat_map(u64::to_be_bytes).collect()
}
fn address(v: Link) -> BlockAddress {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&v[1].to_be_bytes());
    out[8..].copy_from_slice(&v[2].to_be_bytes());
    out
}
fn class(v: Link) -> Result<usize> {
    let size = v[2] as u32 as usize;
    require(
        v[1] >= 64
            && v[0] > 0
            && size >= MIN
            && size.is_power_of_two()
            && size <= 1 << LIMIT
            && v[2] >> 32 == size as u64,
        CORRUPT,
    )?;
    Ok(size.ilog2() as usize - 12)
}
fn free_key(c: usize, i: u64) -> [u8; 10] {
    let mut k = [0x7f; 10];
    k[1] = c as u8;
    k[2..].copy_from_slice(&i.to_be_bytes());
    k
}

struct Page {
    data: Vec<u8>,
    pos: usize,
}
impl Page {
    fn load(t: &Transaction<'_>, name: &str, v: Link, depth: u8) -> Result<Self> {
        class(v)?;
        let mut data = t.select_data_block(name, address(v))?;
        require(
            data.len() >= START && &data[..4] == MAGIC && u64be(&data[4..12])? == v[0],
            CORRUPT,
        )?;
        let header = u32::from_be_bytes(data[12..16].try_into().unwrap());
        require((header >> 31) as u8 == u8::from(depth > 0), CORRUPT)?;
        let end = (header & 0x7fffffff) as usize;
        require(end > START && end <= data.len(), CORRUPT)?;
        data.truncate(end);
        Ok(Self { data, pos: START })
    }
    fn next(&mut self) -> Result<Option<(&[u8], &[u8])>> {
        let d = &self.data[self.pos..];
        if d.is_empty() {
            return Ok(None);
        }
        require(d.len() >= 8, CORRUPT)?;
        let k = u32::from_be_bytes(d[..4].try_into().unwrap()) as usize;
        let v = u32::from_be_bytes(d[4..8].try_into().unwrap()) as usize;
        require(
            k > 0 && v > 0 && k <= d.len() - 8 && v <= d.len() - 8 - k,
            CORRUPT,
        )?;
        self.pos += 8 + k + v;
        Ok(Some((&d[8..8 + k], &d[8 + k..8 + k + v])))
    }
}

// Directory keys are inclusive upper bounds. The cursor holds owned page
// bytes, never a native table snapshot or a storage lock between advances.
pub(super) struct Cursor<'a> {
    t: &'a Transaction<'a>,
    name: &'a str,
    stack: Vec<(u8, Page)>,
    prefix: Vec<u8>,
    prefix_len: usize,
}
impl<'a> Cursor<'a> {
    pub fn new(t: &'a Transaction<'a>, name: &'a str, h: &Head, prefix: &[u8]) -> Result<Self> {
        let mut stack = vec![];
        if let Some(v) = h.root {
            stack.push((h.depth, Page::load(t, name, v, h.depth)?));
        }
        Ok(Self {
            t,
            name,
            stack,
            prefix: prefix.to_vec(),
            prefix_len: prefix.len(),
        })
    }
    // Continue an ordered scan after releasing the read borrow to write
    // the previous vector batch into a different table.
    pub fn start_at(&mut self, id: u64) {
        self.prefix.truncate(self.prefix_len);
        self.prefix.extend(id.to_be_bytes());
    }
    pub fn advance(&mut self) -> Result<Option<Entry>> {
        while let Some((depth, page)) = self.stack.last_mut() {
            let Some((key, value)) = page.next()? else {
                self.stack.pop();
                continue;
            };
            if key < self.prefix.as_slice() {
                continue;
            }
            if *depth > 0 {
                let level = *depth - 1;
                let child = Page::load(self.t, self.name, link(value)?, level)?;
                self.stack.push((level, child));
            } else if key.starts_with(&self.prefix[..self.prefix_len]) {
                return Ok(Some((key.to_vec(), value.to_vec())));
            } else {
                self.stack.clear();
                break;
            }
        }
        Ok(None)
    }
}
pub(super) fn get(
    t: &Transaction<'_>,
    name: &str,
    h: &Head,
    key: &[u8],
) -> Result<Option<Vec<u8>>> {
    if let Some(data) = h.changes.get(key) {
        return Ok((!data.is_empty()).then(|| data.clone()));
    }
    if let Some(store) = &h.overlay
        && let Some(data) = store.find(key)?
    {
        return Ok((!data.is_empty()).then_some(data));
    }
    let Some(mut item) = h.root else {
        return Ok(None);
    };
    for depth in (0..=h.depth).rev() {
        let mut page = Page::load(t, name, item, depth)?;
        loop {
            let Some((k, value)) = page.next()? else {
                return Ok(None);
            };
            if k < key {
                continue;
            }
            if depth == 0 {
                return Ok((k == key).then(|| value.to_vec()));
            }
            item = link(value)?;
            break;
        }
    }
    Err(invalid(CORRUPT))
}

struct Writer<'a, 'b> {
    t: &'a mut Transaction<'b>,
    name: &'a str,
    rev: u64,
    free: [u64; CLASSES],
    pins: BTreeSet<u64>,
    retired: Vec<(Link, u64)>,
}
fn retired_at(t: &Transaction<'_>, name: &str, c: usize, i: u64) -> Result<(Link, u64)> {
    let row = t
        .select::<_, Vec<u8>>(name, free_key(c, i))?
        .value()?
        .ok_or_else(|| invalid(CORRUPT))?;
    require(row.len() == 32, CORRUPT)?;
    let v = link(&row[..24])?;
    let until = u64be(&row[24..])?;
    require(class(v)? == c && (until == 0 || until > v[0]), CORRUPT)?;
    Ok((v, until))
}
fn available(pins: &BTreeSet<u64>, v: Link, until: u64) -> bool {
    until == 0 || pins.range(v[0]..until).next().is_none()
}
impl Writer<'_, '_> {
    fn allocate(&mut self, c: usize, data: Vec<u8>) -> Result<Link> {
        // Retired slots of this commit are added only after the new root is
        // complete. No concurrent reader can acquire a superseded root.
        let mut slot = None;
        while self.free[c] > 0 {
            self.free[c] -= 1;
            let (v, until) = retired_at(self.t, self.name, c, self.free[c])?;
            if available(&self.pins, v, until) {
                slot = Some(v);
                break;
            }
            self.retired.push((v, until));
        }
        let ptr = match slot {
            Some(v) => self.t.update_data_block(self.name, address(v), data)?,
            None => self.t.insert_data_block(self.name, data)?,
        };
        Ok([self.rev, u64be(&ptr[..8])?, u64be(&ptr[8..])?])
    }
    fn flush(&mut self, chunk: &[Entry], branch: bool) -> Result<Entry> {
        let used = chunk.iter().try_fold(START, |n, (k, v)| {
            n.checked_add(8 + k.len() + v.len())
                .ok_or_else(|| invalid(INVALID))
        })?;
        require(used <= 1 << LIMIT, INVALID)?;
        let size = used.next_power_of_two().max(MIN);
        let mut data = Vec::with_capacity(size);
        data.extend(MAGIC);
        data.extend(self.rev.to_be_bytes());
        data.extend(((used as u32) | ((branch as u32) << 31)).to_be_bytes());
        for (k, v) in chunk {
            data.extend((k.len() as u32).to_be_bytes());
            data.extend((v.len() as u32).to_be_bytes());
            data.extend(k);
            data.extend(v);
        }
        data.resize(size, 0);
        let v = self.allocate(size.ilog2() as usize - 12, data)?;
        Ok((chunk.last().unwrap().0.clone(), encode(v)))
    }
    fn split(&mut self, entries: Vec<Entry>, branch: bool) -> Result<Vec<Entry>> {
        let mut out = vec![];
        let mut start = 0;
        let mut used = START;
        for (i, (k, v)) in entries.iter().enumerate() {
            let n = 8 + k.len() + v.len();
            // Even two maximum-length separators must share a branch.
            if i - start >= if branch { 2 } else { 1 } && used + n > MIN {
                out.push(self.flush(&entries[start..i], branch)?);
                start = i;
                used = START;
            }
            used += n;
        }
        if start < entries.len() {
            out.push(self.flush(&entries[start..], branch)?);
        }
        Ok(out)
    }
    fn edit(
        &mut self,
        old: Option<Link>,
        depth: u8,
        updates: &mut std::iter::Peekable<std::collections::btree_map::IntoIter<Vec<u8>, Vec<u8>>>,
        limit: Option<&[u8]>,
    ) -> Result<Vec<Entry>> {
        let mut entries = vec![];
        if let Some(v) = old {
            let mut page = Page::load(self.t, self.name, v, depth)?;
            while let Some((k, value)) = page.next()? {
                entries.push((k.to_vec(), value.to_vec()));
            }
            self.retired
                .push((v, if v[0] == self.rev { 0 } else { self.rev }));
        }
        if depth == 0 {
            // Merge directly into one leaf at a time. Never clone the full
            // update set, even when creating a tree from an empty root.
            let mut old = entries.into_iter().peekable();
            let mut leaf = Vec::new();
            let mut output = Vec::new();
            let mut used = START;
            loop {
                let row = if let Some((key, _)) = updates
                    .peek()
                    .filter(|(k, _)| limit.is_none_or(|end| k.as_slice() <= end))
                {
                    match old.peek().map(|(k, _)| k.cmp(key)) {
                        Some(std::cmp::Ordering::Less) => old.next().unwrap(),
                        order => {
                            if order == Some(std::cmp::Ordering::Equal) {
                                old.next();
                            }
                            updates.next().unwrap()
                        }
                    }
                } else if let Some(row) = old.next() {
                    row
                } else {
                    break;
                };
                if row.1.is_empty() {
                    continue;
                }
                let len = 8 + row.0.len() + row.1.len();
                if !leaf.is_empty() && used + len > MIN {
                    output.push(self.flush(&leaf, false)?);
                    leaf.clear();
                    used = START;
                }
                used += len;
                leaf.push(row);
            }
            if !leaf.is_empty() {
                output.push(self.flush(&leaf, false)?);
            }
            return Ok(output);
        }
        let mut children = vec![];
        let last = entries.len() - 1;
        for (i, (end, ptr)) in entries.into_iter().enumerate() {
            let bound = if i == last {
                limit
            } else {
                Some(end.as_slice())
            };
            if updates
                .peek()
                .is_some_and(|(k, _)| bound.is_none_or(|b| k.as_slice() <= b))
            {
                children.extend(self.edit(Some(link(&ptr)?), depth - 1, updates, bound)?);
            } else {
                children.push((end, ptr));
            }
        }
        self.split(children, true)
    }
}

pub(super) fn publish(
    t: &mut Transaction<'_>,
    name: &str,
    h: &mut Head,
    pins: BTreeSet<u64>,
) -> Result<()> {
    if h.changes.is_empty() {
        return Ok(());
    }
    let mut changes = std::mem::take(&mut h.changes).into_iter().peekable();
    let mut w = Writer {
        t,
        name,
        rev: h.revision,
        free: h.free,
        pins,
        retired: vec![],
    };
    let mut root = w.edit(h.root, h.depth, &mut changes, None)?;
    while root.len() > 1 {
        h.depth += 1;
        require(h.depth <= 32, CORRUPT)?;
        root = w.split(root, true)?;
    }
    h.root = root.first().map(|(_, v)| link(v)).transpose()?;
    if h.root.is_none() {
        h.depth = 0;
    }
    for (v, until) in w.retired {
        let c = class(v)?;
        let mut data = encode(v);
        data.extend(until.to_be_bytes());
        w.t.insert(name, free_key(c, w.free[c]), data)?;
        w.free[c] += 1;
    }
    h.free = w.free;
    Ok(())
}
pub(super) fn compact(
    t: &mut Transaction<'_>,
    name: &str,
    h: &Head,
    pins: &BTreeSet<u64>,
) -> Result<usize> {
    let mut count = 0;
    for (c, &n) in h.free.iter().enumerate() {
        for i in 0..n {
            let (v, until) = retired_at(t, name, c, i)?;
            if until != 0 && available(pins, v, until) {
                let mut data = encode(v);
                data.extend(0u64.to_be_bytes());
                t.insert(name, free_key(c, i), data)?;
                count += 1;
            }
        }
    }
    Ok(count)
}

/// Validate the immutable tree of the selected revision. The writer's free
/// list is intentionally not traversed here: it can advance during a read.
pub(super) fn verify(t: &Transaction<'_>, name: &str, h: &Head) -> Result<()> {
    struct Check<'a> {
        t: &'a Transaction<'a>,
        name: &'a str,
        seen: runs::Runs,
        visits: u64,
        last: Vec<u8>,
    }
    impl Check<'_> {
        fn walk(&mut self, v: Link, depth: u8, limit: u64) -> Result<()> {
            require(v[0] <= limit, CORRUPT)?;
            self.seen.put(v[1].to_be_bytes().to_vec(), vec![])?;
            self.visits += 1;
            let mut page = Page::load(self.t, self.name, v, depth)?;
            while let Some((key, value)) = page.next()? {
                if depth == 0 {
                    require(
                        key > self.last.as_slice() && (1..=7).contains(&key[0]),
                        CORRUPT,
                    )?;
                    self.last = key.to_vec();
                } else {
                    self.walk(link(value)?, depth - 1, v[0])?;
                    require(self.last == key, CORRUPT)?;
                }
            }
            Ok(())
        }
    }
    if let Some(root) = h.root {
        let mut check = Check {
            t,
            name,
            seen: runs::Runs::new(t, name)?,
            visits: 0,
            last: vec![],
        };
        check.walk(root, h.depth, h.revision)?;
        // Runs collapse identical offsets, including duplicates in separate spills.
        let unique = check
            .seen
            .rows()?
            .try_fold(0u64, |n, row| row.map(|_| n + 1))?;
        require(unique == check.visits, CORRUPT)?;
    }
    Ok(())
}
