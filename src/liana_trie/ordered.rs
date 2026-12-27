//! Ordered COW directory for user tables stored in memory.
//! Direct LTrie, nested roots, schema and recovery keep their own indexes.
//! Each nonempty leaf owns a sorted key range. A branch or leaf is copied
//! on first mutation in a draft only if another snapshot still holds it.
#[cfg(test)]
use super::Index;
use super::Record;
use std::{
    borrow::Cow,
    ops::Bound::{self, Excluded, Included, Unbounded},
    sync::Arc,
};

const WIDTH: usize = 128;
// The first eight bytes in lexicographic order, padded with zeroes.
#[derive(Clone, Copy)]
struct Probe<'a> {
    head: u64,
    key: &'a [u8],
}

impl<'a> Probe<'a> {
    fn new(key: &'a [u8]) -> Self {
        let mut buf = [0; 8];
        let n = key.len().min(8);
        buf[..n].copy_from_slice(&key[..n]);
        Self {
            head: u64::from_be_bytes(buf),
            key,
        }
    }
}

// Most fixed-width keys fit in the entry. Cloning a leaf then needs no
// per-key allocation. Long keys retain their full byte representation.
#[derive(Clone)]
enum StoredKey {
    Short([u8; 8], u8),
    Long(Box<[u8]>),
}
impl StoredKey {
    fn new(head: u64, key: Cow<'_, [u8]>) -> Self {
        if key.len() <= 8 {
            Self::Short(head.to_be_bytes(), key.len() as u8)
        } else {
            Self::Long(key.into_owned().into_boxed_slice())
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Self::Short(head, len) => &head[..*len as usize],
            Self::Long(bytes) => bytes,
        }
    }

    fn head(&self) -> u64 {
        match self {
            Self::Short(head, _) => u64::from_be_bytes(*head),
            Self::Long(bytes) => u64::from_be_bytes(bytes[..8].try_into().unwrap()),
        }
    }
}

#[derive(Clone)]
struct Entry {
    key: StoredKey,
    record: Record,
}
impl Entry {
    fn compare(&self, other: Probe<'_>) -> std::cmp::Ordering {
        match &self.key {
            StoredKey::Short(head, len) => u64::from_be_bytes(*head)
                .cmp(&other.head)
                .then_with(|| (*len as usize).cmp(&other.key.len())),
            StoredKey::Long(bytes) => bytes.as_ref().cmp(other.key),
        }
    }
}
type Leaf = Vec<Entry>;
type Group = Vec<Branch>;

// Keep upper bounds adjacent in the parent, so a binary search need only
// fetch a leaf on a prefix tie or when it reaches the selected range.
#[derive(Clone)]
struct Branch {
    upper: u64,
    entries: Arc<Leaf>,
}

impl Branch {
    fn new(entries: Leaf) -> Self {
        Self {
            upper: entries.last().unwrap().key.head(),
            entries: Arc::new(entries),
        }
    }
    fn before(&self, key: Probe<'_>) -> bool {
        self.upper < key.head
            || (self.upper == key.head && self.entries.last().unwrap().compare(key).is_lt())
    }

    fn search(&self, key: Probe<'_>) -> Result<usize, usize> {
        // Consecutive big-endian keys give an exact position. A hole,
        // different width or another prefix falls back to the full search.
        if (1..=8).contains(&key.key.len()) {
            let distance = self.upper.wrapping_sub(key.head) >> (8 * (8 - key.key.len()));
            if distance < self.len() as u64 {
                let i = self.len() - 1 - distance as usize;
                if self[i].compare(key).is_eq() {
                    return Ok(i);
                }
            }
        }
        self.binary_search_by(|entry| entry.compare(key))
    }
}

impl std::ops::Deref for Branch {
    type Target = Arc<Leaf>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

#[derive(Default, Clone)]
pub(crate) struct Directory {
    groups: Vec<Arc<Group>>,
    len: usize,
}

// Index of the next boundary in the immutable directory pinned by a scan.
// No key allocation or tree search is needed when crossing a leaf.
pub(crate) struct Position(usize, usize, usize);

// Valid only until the next index mutation. Appending bytes to the table
// cannot move a slot. The directory is copied on write after the append.
enum Slot {
    Found(usize, usize, usize),
    Empty(Vacancy),
}

pub(super) struct Vacancy {
    g: usize,
    p: usize,
    i: usize,
    head: u64,
    append: bool,
}

fn last(group: &Group) -> &Entry {
    group.last().unwrap().last().unwrap()
}

fn locate(group: &Group, key: Probe<'_>) -> usize {
    group
        .partition_point(|p| p.before(key))
        .min(group.len() - 1)
}

impl Directory {
    pub fn len(&self) -> usize {
        self.len
    }
    fn group(&self, key: Probe<'_>) -> usize {
        if self.groups.len() == 1 {
            return 0;
        }
        self.groups
            .partition_point(|g| g.last().unwrap().before(key))
            .min(self.groups.len() - 1)
    }
    pub fn get(&self, key: &[u8]) -> Option<&Record> {
        if self.len == 0 {
            return None;
        }
        let key = Probe::new(key);
        let group = &self.groups[self.group(key)];
        let leaf = &group[locate(group, key)];
        Some(&leaf[leaf.search(key).ok()?].record)
    }

    // Increasing keys are common on the write path. Probe the actual last
    // entry so removals, splits and cloned snapshots need no cached maximum.
    pub(super) fn get_for_write(&self, key: &[u8]) -> Option<&Record> {
        match self.slot(key) {
            Slot::Empty(_) => None,
            Slot::Found(g, p, i) => Some(&self.groups[g][p][i].record),
        }
    }

    pub(super) fn lookup(&self, key: &[u8]) -> Result<Record, Vacancy> {
        match self.slot(key) {
            Slot::Empty(empty) => Err(empty),
            Slot::Found(g, p, i) => Ok(self.groups[g][p][i].record),
        }
    }

    fn slot(&self, bytes: &[u8]) -> Slot {
        let key = Probe::new(bytes);
        let head = key.head;
        if self.len == 0 {
            return Slot::Empty(Vacancy {
                g: 0,
                p: 0,
                i: 0,
                head,
                append: true,
            });
        }
        let g = self.groups.len() - 1;
        let group = &self.groups[g];
        if last(group).compare(key).is_lt() {
            let p = group.len() - 1;
            return Slot::Empty(Vacancy {
                g,
                p,
                i: group[p].len(),
                head,
                append: true,
            });
        }
        let g = self.group(key);
        let group = &self.groups[g];
        let p = locate(group, key);
        match group[p].search(key) {
            Ok(i) => Slot::Found(g, p, i),
            Err(i) => Slot::Empty(Vacancy {
                g,
                p,
                i,
                head,
                append: false,
            }),
        }
    }
    #[cfg(test)]
    pub fn insert(&mut self, key: Vec<u8>, record: Record) -> bool {
        self.replace(key, record).is_some()
    }

    pub fn replace<'k>(&mut self, key: impl Into<Cow<'k, [u8]>>, record: Record) -> Option<Record> {
        let key = key.into();
        match self.slot(&key) {
            Slot::Found(g, p, i) => {
                let group = Arc::make_mut(&mut self.groups[g]);
                let leaf = Arc::make_mut(&mut group[p].entries);
                Some(std::mem::replace(&mut leaf[i].record, record))
            }
            Slot::Empty(slot) => {
                self.insert_at(slot, key, record);
                None
            }
        }
    }

    pub(super) fn insert_at(&mut self, slot: Vacancy, key: Cow<'_, [u8]>, record: Record) {
        let Vacancy {
            g,
            p,
            i,
            head,
            append,
        } = slot;
        if self.len == 0 {
            self.groups.push(Arc::new(vec![Branch::new(vec![Entry {
                key: StoredKey::new(head, key),
                record,
            }])]));
            self.len = 1;
            return;
        }
        let group = Arc::make_mut(&mut self.groups[g]);
        // A small independently committed append would clone every
        // boxed key and then grow the cloned Vec. Close the shared right
        // edge early once it is at least one quarter full. The writer
        // can still fill private leaves to WIDTH in a single batch.
        if append
            && (group[p].len() == WIDTH
                || group[p].len() >= WIDTH / 4 && Arc::strong_count(&group[p]) > 1)
        {
            group.push(Branch::new(vec![Entry {
                key: StoredKey::new(head, key),
                record,
            }]));
        } else {
            let branch = &mut group[p];
            let leaf = Arc::make_mut(&mut branch.entries);
            leaf.insert(
                i,
                Entry {
                    key: StoredKey::new(head, key),
                    record,
                },
            );
            if leaf.len() > WIDTH {
                let right = leaf.split_off(WIDTH / 2);
                branch.upper = leaf.last().unwrap().key.head();
                group.insert(p + 1, Branch::new(right));
            } else if i + 1 == leaf.len() {
                branch.upper = head;
            }
        }
        self.len += 1;
        if group.len() > WIDTH {
            let right = group.split_off(if append { WIDTH } else { WIDTH / 2 });
            self.groups.insert(g + 1, Arc::new(right));
        }
    }

    pub fn remove(&mut self, key: &[u8]) -> Option<Record> {
        if self.len == 0 {
            return None;
        }
        let key = Probe::new(key);
        let g = self.group(key);
        let group = &self.groups[g];
        let p = locate(group, key);
        let i = group[p].search(key).ok()?;
        let record = group[p][i].record;
        let group = Arc::make_mut(&mut self.groups[g]);
        if group[p].len() == 1 {
            group.remove(p);
            if group.is_empty() {
                self.groups.remove(g);
            }
        } else {
            let branch = &mut group[p];
            let leaf = Arc::make_mut(&mut branch.entries);
            leaf.remove(i);
            if i == leaf.len() {
                branch.upper = leaf.last().unwrap().key.head();
            }
        }
        self.len -= 1;
        Some(record)
    }

    pub fn retain(&mut self, keep: impl Fn(&[u8]) -> bool) {
        let mut next = Self::default();
        for group in &self.groups {
            for leaf in group.iter() {
                for e in leaf.iter() {
                    if keep(e.key.bytes()) {
                        next.replace(e.key.bytes(), e.record);
                    }
                }
            }
        }
        *self = next;
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = (&[u8], Record)> {
        self.groups
            .iter()
            .flat_map(|g| g.iter())
            .flat_map(|p| p.iter())
            .map(|e| (e.key.bytes(), e.record))
    }

    #[cfg(test)]
    fn materialize(&self) -> Index {
        self.entries().map(|(key, r)| (key.to_vec(), r)).collect()
    }

    /// The initial bound is inclusive or exclusive in the scan direction.
    /// Skip across leaves without building a Vec of skipped keys.
    pub fn seek(
        &self,
        bound: Bound<&[u8]>,
        reverse: bool,
        skip: usize,
    ) -> Option<(&[u8], &Record)> {
        self.advance(&mut None, bound, reverse, skip)
    }

    pub(crate) fn advance(
        &self,
        position: &mut Option<Position>,
        bound: Bound<&[u8]>,
        reverse: bool,
        mut skip: usize,
    ) -> Option<(&[u8], &Record)> {
        if skip >= self.len {
            return None;
        }
        let (mut g, mut p, mut pos) = if let Some(Position(g, p, pos)) = *position {
            (g, p, pos)
        } else {
            match bound {
                Unbounded if !reverse => (0, 0, 0),
                Unbounded => {
                    let g = self.groups.len() - 1;
                    let p = self.groups[g].len() - 1;
                    (g, p, self.groups[g][p].len())
                }
                Included(k) | Excluded(k) => {
                    let k = Probe::new(k);
                    let g = self.group(k);
                    let p = locate(&self.groups[g], k);
                    let leaf = &self.groups[g][p];
                    let pos = match leaf.search(k) {
                        Ok(i) => i + usize::from(reverse == matches!(bound, Included(_))),
                        Err(i) => i,
                    };
                    (g, p, pos)
                }
            }
        };
        loop {
            let leaf = &self.groups[g][p];
            let available = if reverse { pos } else { leaf.len() - pos };
            if skip < available {
                let i = if reverse { pos - 1 - skip } else { pos + skip };
                *position = Some(Position(g, p, i + usize::from(!reverse)));
                let e = &leaf[i];
                return Some((e.key.bytes(), &e.record));
            }
            skip -= available;
            if reverse {
                if p == 0 {
                    g = g.checked_sub(1)?;
                    p = self.groups[g].len();
                }
                p -= 1;
                pos = self.groups[g][p].len();
            } else {
                p += 1;
                if p == self.groups[g].len() {
                    g += 1;
                    if g == self.groups.len() {
                        return None;
                    }
                    p = 0;
                }
                pos = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(ptr: u64) -> Record {
        Record {
            ptr,
            offset: ptr + 8,
            size: Some(10),
        }
    }
    fn check_entries(tree: &Directory, reference: &Index) {
        assert_eq!(tree.len(), reference.len());
        let index = tree.materialize();
        assert_eq!(index.len(), reference.len());
        for ((key, expected), (item, actual)) in reference.iter().zip(&index) {
            assert_eq!(key, item);
            assert_eq!(expected.ptr, actual.ptr);
            assert_eq!(tree.get(key).unwrap().ptr, expected.ptr);
            assert_eq!(tree.get_for_write(key).unwrap().ptr, expected.ptr);
        }
    }

    #[test]
    fn scan_position_crosses_splits_in_both_directions_on_its_own_snapshot() {
        let mut tree = Directory::default();
        let mut model = Index::new();
        for i in 0..20_003u64 {
            let n = (i * 13_057) % 20_003;
            let mut k = n.to_be_bytes().to_vec();
            if n % 17 == 0 {
                k.extend_from_slice(&[0, 0, 19]);
            }
            tree.insert(k.clone(), record(n));
            model.insert(k, record(n));
        }
        for n in 0..=10 {
            let key = vec![0u8; n];
            tree.insert(key.clone(), record(99));
            model.insert(key, record(99));
        }
        let pinned = tree.clone();
        for key in model.keys().step_by(2) {
            tree.remove(key).unwrap();
        }
        check_entries(&pinned, &model);
        for reverse in [false, true] {
            let mut expected = model.iter().collect::<Vec<_>>();
            if reverse {
                expected.reverse();
            }
            for skip in [0, 128, 9_013, expected.len() - 1] {
                let mut pos = None;
                for (i, (k, r)) in expected.iter().skip(skip).enumerate() {
                    let (key, found) = pinned
                        .advance(&mut pos, Unbounded, reverse, if i == 0 { skip } else { 0 })
                        .unwrap();
                    assert_eq!(key, k.as_slice());
                    assert_eq!(found.ptr, r.ptr);
                }
                assert!(pinned.advance(&mut pos, Unbounded, reverse, 0).is_none());
            }
        }
        let remaining = model.into_iter().skip(1).step_by(2).collect();
        check_entries(&tree, &remaining);
    }

    #[test]
    fn right_edge_respects_long_prefixes_removal_and_snapshot() {
        let mut tree = Directory::default();
        let prefix = [0; 8];
        let key = |n: u32| [prefix.as_slice(), &n.to_be_bytes()].concat();
        assert!(tree.get_for_write(&prefix).is_none());
        for i in 0..=(WIDTH * WIDTH) as u32 {
            let k = key(i);
            assert!(tree.get_for_write(&k).is_none());
            assert!(!tree.insert(k, record(i.into())));
        }
        let max = (WIDTH * WIDTH) as u32;
        let saved = tree.clone();
        assert_eq!(
            tree.replace(key(max), record(77)).unwrap().ptr,
            u64::from(max)
        );
        assert_eq!(tree.remove(&key(max)).unwrap().ptr, 77);
        assert!(tree.get_for_write(&key(max)).is_none());
        assert_eq!(saved.get_for_write(&key(max)).unwrap().ptr, u64::from(max));
        assert!(!tree.insert(prefix.to_vec(), record(78)));
        assert_eq!(tree.get_for_write(&prefix).unwrap().ptr, 78);
        assert!(!tree.insert(key(max + 1), record(79)));
        assert!(!tree.insert(key(max), record(80)));
        assert_eq!(tree.get_for_write(&key(max)).unwrap().ptr, 80);
        assert_eq!(tree.get_for_write(&key(max + 1)).unwrap().ptr, 79);
    }

    #[test]
    fn splits_deletes_and_snapshots_keep_exact_bounds() {
        let mut tree = Directory::default();
        let mut reference = Index::new();
        let mut state = 8953u32;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state
        };
        for i in 0..40000 {
            let key = if i == 0 {
                Vec::new()
            } else {
                (random() % 67_000).to_be_bytes().to_vec()
            };
            let rec = record(i);
            assert_eq!(
                tree.insert(key.clone(), rec),
                reference.insert(key, rec).is_some()
            );
        }
        for n in 0..=23 {
            for b in [0, 1, 128, 255] {
                let mut key = vec![0; n];
                key.push(b);
                let rec = record(70_000 + n as u64);
                assert_eq!(
                    tree.insert(key.clone(), rec),
                    reference.insert(key, rec).is_some()
                );
            }
        }
        check_entries(&tree, &reference);
        let saved = tree.clone();
        let previous = reference.clone();
        for i in 0..20000 {
            let key = (random() % 67_000).to_be_bytes().to_vec();
            if i % 7 == 0 {
                let rec = record(100_000 + i);
                assert_eq!(
                    tree.insert(key.clone(), rec),
                    reference.insert(key, rec).is_some()
                );
            } else {
                assert_eq!(
                    tree.remove(&key).map(|r| r.ptr),
                    reference.remove(&key).map(|r| r.ptr)
                );
            }
        }
        check_entries(&tree, &reference);
        check_entries(&saved, &previous);
        let ordered = reference.iter().collect::<Vec<_>>();
        let mut keys = vec![vec![], vec![255], vec![0; 4], vec![0; 5]];
        keys.extend((0..1000).map(|_| (random() % 69_000).to_be_bytes().to_vec()));
        keys.extend(reference.keys().filter(|k| k.len() > 4).cloned());
        for key in keys {
            let k = key.as_slice();
            for bound in [Included(k), Excluded(k), Unbounded] {
                for reverse in [false, true] {
                    let at = match bound {
                        Unbounded if reverse => ordered.len(),
                        Unbounded => 0,
                        Included(_) if reverse => {
                            ordered.partition_point(|(key, _)| key.as_slice() <= k)
                        }
                        Excluded(_) if !reverse => {
                            ordered.partition_point(|(key, _)| key.as_slice() <= k)
                        }
                        _ => ordered.partition_point(|(key, _)| key.as_slice() < k),
                    };
                    for skip in [
                        0,
                        1,
                        WIDTH - 1,
                        WIDTH,
                        WIDTH + 1,
                        9000,
                        ordered.len() - 1,
                        usize::MAX,
                    ] {
                        let i = if reverse {
                            at.checked_sub(skip).and_then(|i| i.checked_sub(1))
                        } else {
                            at.checked_add(skip)
                        };
                        let want = i
                            .and_then(|idx| ordered.get(idx))
                            .map(|(key, r)| (key.as_slice(), r.ptr));
                        let got = tree.seek(bound, reverse, skip).map(|(key, r)| (key, r.ptr));
                        assert_eq!(got, want);
                    }
                }
            }
        }
        for k in reference.keys() {
            assert!(tree.remove(k).is_some());
        }
        assert!(tree.groups.is_empty());
        assert_eq!(tree.len(), 0);
        assert!(tree.seek(Unbounded, true, 0).is_none());
        assert!(!tree.insert(Vec::new(), record(42)));
        assert_eq!(tree.get(&[]).unwrap().ptr, 42);
        check_entries(&saved, &previous);
    }

    #[test]
    fn committed_appends_keep_snapshots_across_leaf_and_group_boundaries() {
        let mut tree = Directory::default();
        let n = (WIDTH * WIDTH / 4 + 3) as u32;
        for i in 0..n {
            let snapshot = tree.clone();
            let key = i.to_be_bytes();
            assert!(!tree.insert(key.to_vec(), record(u64::from(i))));
            assert!(snapshot.get(&key).is_none());
            if i > 0 {
                let (last_key, r) = snapshot.seek(Unbounded, true, 0).unwrap();
                assert_eq!(last_key, &(i - 1).to_be_bytes());
                assert_eq!(r.ptr, u64::from(i - 1));
            }
        }
        assert_eq!(tree.groups.len(), 2);
        let full = &tree.groups[0];
        assert_eq!(full.len(), WIDTH);
        assert!(full.iter().all(|l| l.len() == WIDTH / 4));
        for i in 0..n {
            let key = i.to_be_bytes();
            let (_, r) = tree.seek(Unbounded, true, (n - 1 - i) as usize).unwrap();
            assert_eq!(r.ptr, u64::from(i));
            assert_eq!(tree.get(&key).unwrap().ptr, r.ptr);
        }
        let old = tree.clone();
        for i in (0..n).step_by(2) {
            assert!(tree.remove(&i.to_be_bytes()).is_some());
        }
        for i in (0..n).step_by(2) {
            let mut k = i.to_be_bytes().to_vec();
            k.push(0);
            assert!(!tree.insert(k, record(u64::from(n + i))));
        }
        assert_eq!(tree.len(), old.len());
        for i in 0..n {
            let (_, r) = tree.seek(Unbounded, false, i as usize).unwrap();
            assert_eq!(r.ptr, u64::from(if i % 2 == 0 { n + i } else { i }));
            assert_eq!(old.get(&i.to_be_bytes()).unwrap().ptr, u64::from(i));
        }
    }

    #[test]
    fn sequential_append_retains_full_leaves() {
        let mut source = Directory::default();
        for n in 0..(WIDTH * WIDTH) as u32 {
            source.insert(n.to_be_bytes().to_vec(), record(u64::from(n)));
        }
        let mut draft = source.clone();
        let k = (WIDTH * WIDTH) as u32;
        assert!(!draft.insert(k.to_be_bytes().to_vec(), record(45)));
        assert_eq!(draft.groups.len(), 2);
        assert!(source.groups[0].iter().all(|leaf| leaf.len() == WIDTH));
        for (old, new) in source.groups[0].iter().zip(draft.groups[0].iter()) {
            assert!(Arc::ptr_eq(old, new));
        }
        assert!(source.get(&k.to_be_bytes()).is_none());
        assert_eq!(draft.get(&k.to_be_bytes()).unwrap().ptr, 45);
    }
    #[test]
    fn replacing_an_address_copies_one_leaf() {
        let mut source = Directory::default();
        for i in 0..30_000u32 {
            source.insert(i.to_be_bytes().to_vec(), record(u64::from(i)));
        }
        let mut draft = source.clone();
        let key = 15_000u32.to_be_bytes();
        assert!(draft.insert(key.to_vec(), record(54321)));
        assert_eq!(source.get(&key).unwrap().ptr, 15_000);
        assert_eq!(draft.get(&key).unwrap().ptr, 54321);
        let mut groups = 0;
        let mut leaves = 0;
        for (old, new) in source.groups.iter().zip(&draft.groups) {
            if !Arc::ptr_eq(old, new) {
                groups += 1;
            }
            for (a, b) in old.iter().zip(new.iter()) {
                if !Arc::ptr_eq(a, b) {
                    leaves += 1;
                }
            }
        }
        assert_eq!((groups, leaves), (1, 1));
        draft.retain(|k| k[3] % 2 == 0);
        assert_eq!(draft.len(), 15_000);
        assert_eq!(source.len(), 30_000);
    }
}
