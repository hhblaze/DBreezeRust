//! Merge cursor for the two Multi_Select...FromTo operations.
//! Only cursor indices move in the heap. Each source retains at most one
//! decoded row and its comparison key, including any eager value or hint.
use super::{Decode, Result, Row, Rows};
use crate::exceptions::DBreezeErrorCode;
use std::cmp::Ordering;

struct Source<'a, K, V> {
    rows: Rows<'a, Vec<u8>, V>,
    head: Option<(Vec<u8>, Row<'a, K, V>)>,
}

pub struct MergeRows<'a, K, V> {
    sources: Vec<Source<'a, K, V>>,
    heap: Vec<usize>,
    descending: bool,
    width: Option<usize>,
}

impl<'a, K: Decode, V: Decode + 'a> MergeRows<'a, K, V> {
    pub(super) fn with_capacity(size: usize, descending: bool) -> Self {
        Self {
            heap: Vec::with_capacity(size),
            sources: Vec::with_capacity(size),
            descending,
            width: None,
        }
    }

    pub(super) fn push(&mut self, rows: Rows<'a, Vec<u8>, V>) {
        self.sources.push(Source { rows, head: None });
    }

    fn advance(&mut self, i: usize) -> Result<bool> {
        let source = &mut self.sources[i];
        let Some(raw) = source.rows.next().transpose()? else {
            return Ok(false);
        };
        let mut bytes = raw.key;
        let key = K::decode_merge_key(&mut bytes)?;
        DBreezeErrorCode::DifferentKeySizes
            .require(*self.width.get_or_insert(bytes.len()) == bytes.len())?;
        let row = Row {
            key,
            table_name: raw.table_name,
            source: raw.source,
            cached: raw.cached,
            hint: raw.hint,
            pinned: raw.pinned,
            null_key_net8: raw.null_key_net8,
            lifetime: raw.lifetime,
        };
        source.head = Some((bytes, row));
        Ok(true)
    }
    fn before(&self, a: usize, b: usize) -> bool {
        let key = |i: usize| &self.sources[i].head.as_ref().unwrap().0;
        match key(a).cmp(key(b)) {
            // DBreeze uses insertion order for ties in both directions.
            Ordering::Equal => a < b,
            Ordering::Less => !self.descending,
            Ordering::Greater => self.descending,
        }
    }
    fn sift_down(&mut self, mut pos: usize) {
        let index = self.heap[pos];
        while pos < self.heap.len() / 2 {
            let mut child = pos * 2 + 1;
            if child + 1 < self.heap.len() && self.before(self.heap[child + 1], self.heap[child]) {
                child += 1;
            }
            if self.before(index, self.heap[child]) {
                break;
            }
            self.heap[pos] = self.heap[child];
            pos = child;
        }
        self.heap[pos] = index;
    }
    fn next_row(&mut self) -> Result<Option<Row<'a, K, V>>> {
        if let Some(&i) = self.heap.first() {
            // The previous yield took this head. Advancing here preserves
            // the error boundary if the next key has a different width.
            if !self.advance(i)? {
                self.heap.swap_remove(0);
            }
            if self.heap.len() > 1 {
                self.sift_down(0)
            }
        } else {
            for i in 0..self.sources.len() {
                if self.advance(i)? {
                    self.heap.push(i)
                }
            }
            for pos in (0..self.heap.len() / 2).rev() {
                self.sift_down(pos)
            }
        }
        let Some(&i) = self.heap.first() else {
            return Ok(None);
        };
        let (_, row) = self.sources[i].head.take().unwrap();
        Ok(Some(row))
    }
}
impl<'a, K: Decode, V: Decode + 'a> Iterator for MergeRows<'a, K, V> {
    type Item = Result<Row<'a, K, V>>;
    fn next(&mut self) -> Option<Self::Item> {
        match self.next_row() {
            Ok(Some(row)) => Some(Ok(row)),
            end => {
                self.heap.clear();
                self.sources.clear();
                end.transpose()
            }
        }
    }
}
impl<'a, K: Decode, V: Decode + 'a> std::iter::FusedIterator for MergeRows<'a, K, V> {}
