//! Sorted byte ranges for one storage transaction.
//! The regular 501-operation flush fits in the reusable array. A transaction
//! can accumulate many more undo records, so cap linear insertions and switch
//! to an ordered tree once the bound is reached.

use std::collections::BTreeMap;

const LIMIT: usize = 512;

pub(super) struct Ranges<T> {
    // At most one collection contains entries. Neither retains payloads on clear.
    slots: Vec<(u64, T)>,
    tree: BTreeMap<u64, T>,
}

impl<T> Default for Ranges<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            tree: BTreeMap::new(),
        }
    }
}

impl<T> Ranges<T> {
    pub(super) fn clear(&mut self) {
        self.slots.clear();
        self.tree.clear();
    }

    // Release each payload as soon as its write completes. Keep only the
    // bounded index capacity for the next flush.
    pub(super) fn drain(&mut self) -> impl Iterator<Item = (u64, T)> {
        self.slots.drain(..).chain(std::mem::take(&mut self.tree))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.tree.is_empty()
    }

    pub(super) fn get_mut(&mut self, pos: &u64) -> Option<&mut T> {
        if !self.tree.is_empty() {
            return self.tree.get_mut(pos);
        }
        let i = self.slots.binary_search_by_key(pos, |e| e.0).ok()?;
        Some(&mut self.slots[i].1)
    }

    pub(super) fn remove(&mut self, pos: &u64) -> Option<T> {
        if !self.tree.is_empty() {
            return self.tree.remove(pos);
        }
        let i = self.slots.binary_search_by_key(pos, |e| e.0).ok()?;
        Some(self.slots.remove(i).1)
    }

    pub(super) fn insert(&mut self, pos: u64, value: T) {
        if self.tree.is_empty() {
            if self.slots.len() < LIMIT {
                if self.slots.last().is_none_or(|e| e.0 < pos) {
                    self.slots.push((pos, value));
                } else {
                    match self.slots.binary_search_by_key(&pos, |e| e.0) {
                        Ok(i) => self.slots[i].1 = value,
                        Err(i) => self.slots.insert(i, (pos, value)),
                    }
                }
                return;
            }
            self.tree.extend(self.slots.drain(..));
        }
        self.tree.insert(pos, value);
    }

    pub(super) fn previous(&self, pos: u64) -> Option<(&u64, &T)> {
        if !self.tree.is_empty() {
            return self.tree.range(..=pos).next_back();
        }
        let end = self.slots.partition_point(|e| e.0 <= pos);
        self.slots[..end].last().map(|(p, v)| (p, v))
    }

    pub(super) fn iter_from(&self, pos: u64) -> impl Iterator<Item = (&u64, &T)> {
        let start = self.slots.partition_point(|e| e.0 < pos);
        self.slots[start..]
            .iter()
            .map(|(p, v)| (p, v))
            .chain(self.tree.range(pos..))
    }
}

#[test]
fn promotion_preserves_range_order_and_bounds_reusable_capacity() {
    let mut index = Ranges::default();
    let mut expected = BTreeMap::new();
    for round in [LIMIT + 1, LIMIT, 2 * LIMIT, 1] {
        for i in 0..round {
            let pos = ((197 * i) % (2 * LIMIT)) as u64 * 3;
            index.insert(pos, i);
            expected.insert(pos, i);
        }
        assert_eq!(index.tree.is_empty(), round <= LIMIT);
        for pos in [0, 1, 2, 3, 5, 1512, 1801, 2_994, u64::MAX] {
            assert_eq!(index.previous(pos), expected.range(..=pos).next_back());
            assert!(index.iter_from(pos).eq(expected.range(pos..)));
            assert_eq!(index.remove(&pos), expected.remove(&pos));
        }
        assert!(index.drain().eq(std::mem::take(&mut expected)));
        assert!(index.is_empty());
        assert!(index.slots.capacity() <= LIMIT);
    }
}
