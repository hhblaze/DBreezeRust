//! Copy-on-write memory behind a Table. The hot disk suffix is contiguous.
//! Full chunks of a local disk draft live in pending::Prefix.
//! The logical addresses in MEMORY start at the same byte as before.
use std::sync::Arc;

const PAGE: usize = 4096;
const GROUP: usize = 64;
type Page = Arc<Vec<u8>>;
type Group = Arc<Vec<Page>>;

#[derive(Clone)]
pub(super) enum Tail {
    Flat(Vec<u8>),
    Paged { groups: Vec<Group>, len: usize },
    // Only private CLR direct views. Real tables, including snapshots
    // captured by a view, always use the two ordinary variants.
    Mapped(Box<Mapping>),
}

#[derive(Clone)]
pub(super) struct Mapping {
    source: Arc<Tail>,
    packed: Tail,
    spans: Vec<Span>,
}

#[derive(Clone)]
struct Span {
    start: usize,
    end: usize,
    source: usize,
    // Total number of bytes borrowed through the end of this span.
    skipped: usize,
}

impl Mapping {
    fn skipped(&self) -> usize {
        self.spans.last().map_or(0, |span| span.skipped)
    }

    // A reference ends at a span boundary or an underlying page
    // boundary, whichever comes first. EOF is a valid empty slice.
    fn locate(&self, pos: usize) -> (&Tail, usize, usize) {
        let i = self.spans.partition_point(|span| span.end <= pos);
        let next = self.spans.get(i);
        if let Some(span) = next
            && span.start <= pos
        {
            return (
                &self.source,
                span.source + (pos - span.start),
                span.end - pos,
            );
        }
        let skipped = if i == 0 { 0 } else { self.spans[i - 1].skipped };
        (
            &self.packed,
            pos - skipped,
            next.map_or(usize::MAX, |span| span.start - pos),
        )
    }
}

impl Default for Tail {
    fn default() -> Self {
        Self::Flat(Vec::new())
    }
}

impl Tail {
    // The writer uses Arc::make_mut on every modified page. Retaining the
    // page here therefore pins exactly the bytes seen on first value access,
    // including when a later commit replaces the table.
    pub(super) fn pin_payload(&self, pos: usize, n: usize) -> Option<super::Payload> {
        let Self::Paged { groups, len } = self else {
            return None;
        };
        let i = pos % PAGE;
        if n == 0 || n > PAGE - i || pos > *len || n > len - pos {
            return None;
        }
        let id = pos / PAGE;
        let page = &groups[id / GROUP][id % GROUP];
        Some(super::Payload::Memory(page.clone(), i..i + n))
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Flat(bytes) => bytes.len(),
            Self::Paged { len, .. } => *len,
            Self::Mapped(map) => map.packed.len() + map.skipped(),
        }
    }

    /// Append a range of the same immutable MEMORY snapshot. Node bytes
    /// are kept in the packed tail, independent of record alignment.
    pub fn append_reference(&mut self, source: &Arc<Self>, offset: usize, len: usize) {
        debug_assert!(len > 0 && offset + len <= source.len());
        debug_assert!(!matches!(source.as_ref(), Self::Mapped(_)));
        let start = self.len();
        if !matches!(self, Self::Mapped(_)) {
            *self = Self::Mapped(Box::new(Mapping {
                source: source.clone(),
                packed: std::mem::take(self),
                spans: Vec::new(),
            }));
        }
        let Self::Mapped(map) = self else {
            unreachable!()
        };
        debug_assert!(Arc::ptr_eq(source, &map.source));
        map.spans.push(Span {
            start,
            end: start + len,
            source: offset,
            skipped: map.skipped() + len,
        });
    }

    /// The caller has already checked the address against the table length.
    /// A page ending exactly at EOF has no successor to borrow.
    pub fn contiguous(&self, pos: usize) -> &[u8] {
        match self {
            Self::Flat(bytes) => &bytes[pos..],
            Self::Mapped(map) => {
                let (tail, offset, limit) = map.locate(pos);
                let bytes = tail.contiguous(offset);
                &bytes[..limit.min(bytes.len())]
            }
            Self::Paged { groups, len } => {
                if pos == *len {
                    return &[];
                }
                let page = pos / PAGE;
                &groups[page / GROUP][page % GROUP][pos % PAGE..]
            }
        }
    }

    pub fn read(&self, mut pos: usize, mut n: usize) -> Vec<u8> {
        let bytes = self.contiguous(pos);
        if n <= bytes.len() {
            return bytes[..n].to_vec();
        }
        let mut out = Vec::with_capacity(n);
        out.extend_from_slice(bytes);
        pos += bytes.len();
        n -= bytes.len();
        while n != 0 {
            let bytes = self.contiguous(pos);
            let take = n.min(bytes.len());
            out.extend_from_slice(&bytes[..take]);
            n -= take;
            pos += take;
        }
        out
    }

    // Insert before a suffix followed by an unused slot. Fail without
    // modifying bytes when the suffix crosses a MEMORY page boundary.
    pub(super) fn insert_edge(&mut self, pos: usize, len: usize, edge: &[u8; 7]) -> bool {
        let bytes = match self {
            Self::Flat(bytes) => &mut bytes[pos..],
            Self::Paged { groups, .. } if len + 7 <= PAGE - pos % PAGE => {
                let id = pos / PAGE;
                let group = Arc::make_mut(&mut groups[id / GROUP]);
                &mut Arc::make_mut(&mut group[id % GROUP])[pos % PAGE..]
            }
            _ => return false,
        };
        bytes.copy_within(..len, 7);
        bytes[..7].copy_from_slice(edge);
        true
    }

    pub fn patch(&mut self, mut pos: usize, mut src: &[u8]) {
        let groups = match self {
            Self::Flat(bytes) => {
                bytes[pos..pos + src.len()].copy_from_slice(src);
                return;
            }
            Self::Paged { groups, .. } => groups,
            Self::Mapped(map) => {
                let (tail, offset, limit) = map.locate(pos);
                if std::ptr::eq(tail, &map.packed) && src.len() <= limit {
                    // Replay only patches nodes and the parent header.
                    map.packed.patch(offset, src);
                    return;
                }
                // Preserve copy-on-write even for a patch crossing into
                // an immutable range. Never modify the captured source.
                let mut bytes = self.read(0, self.len());
                bytes[pos..pos + src.len()].copy_from_slice(src);
                *self = Self::default();
                self.append([bytes.as_slice()], true);
                return;
            }
        };
        while !src.is_empty() {
            let page = pos / PAGE;
            let group = Arc::make_mut(&mut groups[page / GROUP]);
            let bytes = Arc::make_mut(&mut group[page % GROUP]);
            let start = pos % PAGE;
            let take = src.len().min(PAGE - start);
            bytes[start..start + take].copy_from_slice(&src[..take]);
            src = &src[take..];
            pos += take;
        }
    }

    pub fn append<const N: usize>(&mut self, parts: [&[u8]; N], memory: bool) {
        if let Self::Mapped(map) = self {
            map.packed.append(parts, memory);
            return;
        }
        if let Self::Flat(buffer) = self {
            let n = parts.iter().map(|p| p.len()).sum::<usize>();
            if !memory || n + buffer.len() <= PAGE {
                let limit = crate::storage::spill::CHUNK;
                if !memory
                    && buffer.capacity() > limit / 2
                    && buffer.len() + n <= limit
                    && buffer.len() + n > buffer.capacity()
                {
                    buffer.reserve_exact(limit - buffer.len());
                } else {
                    buffer.reserve(n);
                }
                for part in parts {
                    buffer.extend_from_slice(part);
                }
                return;
            }
            // Promote only when a second page is actually needed.
            let len = buffer.len();
            let groups = if len == 0 {
                Vec::new()
            } else {
                vec![Arc::new(vec![Arc::new(std::mem::take(buffer))])]
            };
            *self = Self::Paged { groups, len };
        }
        let Self::Paged { groups, len } = self else {
            unreachable!()
        };
        // Header, key and value usually fit on a single page. Make each
        // group and page writable once per page, including split records.
        let mut chunks = parts.into_iter().filter(|part| !part.is_empty());
        let Some(mut src) = chunks.next() else {
            return;
        };
        loop {
            let page = *len / PAGE;
            if page / GROUP == groups.len() {
                groups.push(Arc::new(Vec::new()));
            }
            let group = Arc::make_mut(&mut groups[page / GROUP]);
            if len.is_multiple_of(PAGE) {
                group.push(Arc::new(Vec::with_capacity(PAGE)));
            }
            let bytes = Arc::make_mut(&mut group[page % GROUP]);
            while bytes.len() < PAGE {
                let take = src.len().min(PAGE - bytes.len());
                bytes.extend_from_slice(&src[..take]);
                *len += take;
                src = &src[take..];
                if src.is_empty() {
                    let Some(next) = chunks.next() else {
                        return;
                    };
                    src = next;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Result, liana_trie::Table};

    #[test]
    fn mapped_records_borrow_only_their_ranges_and_preserve_both_snapshots() {
        let bytes = (0..PAGE * 6)
            .map(|i| (i * 3 + i / 256) as u8)
            .collect::<Vec<_>>();
        let mut source = Tail::default();
        source.append([bytes.as_slice()], true);
        let mut source = Arc::new(source);
        let mut view = Tail::default();
        let mut expected = Vec::new();
        for (start, len, gap) in [
            (7, PAGE, 9),
            (3 * PAGE + 3, 2 * PAGE + 7, 0),
            (2, PAGE + 1, PAGE + 17),
        ] {
            view.append([vec![0x34; gap].as_slice()], true);
            expected.extend(vec![0x34; gap]);
            let pos = expected.len();
            view.append_reference(&source, start, len);
            expected.extend_from_slice(&bytes[start..start + len]);
            assert_eq!(
                view.contiguous(pos).as_ptr(),
                source.contiguous(start).as_ptr()
            );
            assert!(view.contiguous(view.len()).is_empty());
        }
        view.append([&[4, 5, 6][..]], true);
        expected.extend([4, 5, 6]);
        let snapshot = view.clone();
        let last = expected.len() - 3;
        view.patch(last, &[7, 8, 9]);
        assert!(matches!(view, Tail::Mapped(_)));
        Arc::make_mut(&mut source).patch(7, &[2, 4, 6]);
        assert_eq!(snapshot.read(0, snapshot.len()), expected);
        expected[last..].copy_from_slice(&[7, 8, 9]);
        assert_eq!(view.read(0, view.len()), expected);
        // A write straddling a borrowed range must detach from the source.
        view.patch(8, &[10, 11, 12]);
        expected[8..11].copy_from_slice(&[10, 11, 12]);
        view.append([&[13][..]], true);
        expected.push(13);
        assert_eq!(view.read(0, view.len()), expected);
        assert_eq!(source.read(7, 3), [2, 4, 6]);
        assert_eq!(snapshot.read(9, 3), bytes[7..10]);
    }

    #[test]
    fn memory_pages_split_headers_keys_and_values_without_changing_links() -> Result<()> {
        for before in [0, 1, 2, 6, 7, 10, 11, 15, 16, 27, 64, PAGE - 1] {
            let mut t = Table::default();
            let padding = vec![7; PAGE - before];
            t.append(&padding)?;
            let key = b"eight123";
            let original = vec![3; PAGE * 2 + 9];
            let record = t.put(key.to_vec(), Some(&original))?;
            assert_eq!(record.ptr, 64 + padding.len() as u64);
            let snapshot = t.clone();
            let modified = vec![5; PAGE + 9];
            let shorter = t.put(key.to_vec(), Some(&modified))?;
            assert_eq!(shorter.ptr, record.ptr);
            assert_eq!(shorter.offset, record.offset + 4);
            for (table, data) in [(&t, &modified), (&snapshot, &original)] {
                let (found, location) = table.record(record.ptr)?;
                assert_eq!(found, key);
                assert_eq!(table.value(location)?.as_ref(), Some(data));
                assert_eq!(table.read(64, padding.len())?, padding);
                assert!(table.read(table.end(), 0)?.is_empty());
                assert!(table.read(table.end(), 1).is_err());
                assert!(table.record(table.end()).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn fragmented_append_stops_at_exact_page_and_group_boundaries() {
        for boundary in [PAGE, 2 * PAGE, GROUP * PAGE] {
            for overlap in [0, 1, 4, 7, 11, 18, 19] {
                let mut initial = Tail::default();
                let mut expected = vec![3; boundary - overlap];
                initial.append([&expected], true);
                let mut draft = initial.clone();
                let header = [0, 0, 4, 0, 0, 0, 8];
                let key = [1, 2, 3, 4];
                let payload = [9; 8];
                let pieces: [&[u8]; 7] = [&[], &header, &[], &key, &[], &payload, &[]];
                draft.append(pieces, true);
                draft.append([&[], &[]], true);
                draft.append([], true);
                assert_eq!(initial.read(0, initial.len()), expected);
                expected.extend_from_slice(&header);
                expected.extend_from_slice(&key);
                expected.extend_from_slice(&payload);
                assert_eq!(draft.len(), expected.len());
                assert_eq!(draft.read(0, draft.len()), expected);
                if let Tail::Paged { groups, len } = &draft {
                    let pages = groups.iter().map(|g| g.len()).sum::<usize>();
                    assert_eq!(pages, len.div_ceil(PAGE));
                    assert_eq!(groups.len(), pages.div_ceil(GROUP));
                }
                draft.append([&[5]], true);
                assert_eq!(draft.read(expected.len() - 1, 2), [9, 5]);
                assert_eq!(initial.len(), boundary - overlap);
            }
        }
    }

    #[test]
    fn edits_touch_only_the_overlapping_pages_in_shared_groups() {
        let n = GROUP * PAGE;
        let mut original = Tail::default();
        original.append([&vec![1; 3 * n][..]], true);
        let mut draft = original.clone();
        draft.patch(n - 1, &[3, 4]);
        let Tail::Paged { groups: base, .. } = &original else {
            panic!()
        };
        let Tail::Paged { groups: next, .. } = &draft else {
            panic!()
        };
        assert!(Arc::ptr_eq(&base[2], &next[2]));
        for i in 0..2 * GROUP {
            assert_eq!(
                Arc::ptr_eq(&base[i / GROUP][i % GROUP], &next[i / GROUP][i % GROUP]),
                i != GROUP - 1 && i != GROUP
            );
        }
        assert_eq!(draft.read(n - 2, 4), [1, 3, 4, 1]);
        assert_eq!(original.read(n - 2, 4), [1, 1, 1, 1]);
        assert!(original.contiguous(original.len()).is_empty());
        draft.append([&[2u8; 1][..]], true);
        assert_eq!(draft.read(3 * n - 1, 2), [1, 2]);
        assert_eq!(original.len(), 3 * n);
    }

    #[test]
    fn flat_disk_and_paged_memory_have_the_same_bytes_after_mixed_writes() {
        let mut disk = Tail::default();
        let mut memory = Tail::default();
        let mut state = 1u32;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state as usize
        };
        for i in 0..1024 {
            let size = random() % (PAGE * 3);
            let bytes = vec![i as u8; size];
            if i % 5 == 0 || size > disk.len() {
                let at = random() % (size + 1);
                let parts = [&bytes[..at], &bytes[at..]];
                disk.append(parts, false);
                memory.append(parts, true);
            } else {
                let pos = random() % (disk.len() - size + 1);
                disk.patch(pos, &bytes);
                memory.patch(pos, &bytes);
            }
            let start = random() % (disk.len() + 1);
            let count = (random() % (PAGE + 1)).min(disk.len() - start);
            assert_eq!(disk.read(start, count), memory.read(start, count));
        }
        assert!(matches!(disk, Tail::Flat(_)));
        assert_eq!(disk.read(0, disk.len()), memory.read(0, memory.len()));
    }
}
