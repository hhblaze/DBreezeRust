//! Preserve the original draft IDs, including the bottom-up serialization
//! order. Eviction only changes where a line lives, never its parent edge.
use super::{Edge, Line};
use crate::cache::Cache;
use crate::{
    Result, check,
    storage::{
        Disk,
        spill::{Block, Store},
    },
};
use std::{
    collections::VecDeque,
    ops::Index,
    sync::{Arc, atomic::Ordering},
};

const UNIT: usize = 64 << 10;
const HEADER: usize = 18;
const MAX_BYTES: usize = HEADER + 256 * 8;

impl Line {
    fn charge(&self) -> usize {
        size_of::<Line>() + 2 * size_of::<usize>() + self.edges.capacity() * size_of::<Edge>()
    }

    // Private scratch format only. Edges may still contain draft IDs.
    fn store(&self, file: &Arc<Store>) -> Result<Block> {
        let mut buf = [0; MAX_BYTES];
        let (ptr, cap) = self.original.unwrap_or_default();
        buf[..8].copy_from_slice(&self.terminal.to_le_bytes());
        buf[8..16].copy_from_slice(&ptr.to_le_bytes());
        buf[16..HEADER].copy_from_slice(&(cap as u16).to_le_bytes());
        for (out, edge) in buf[HEADER..]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(&self.edges)
        {
            out.copy_from_slice(&edge.0.to_le_bytes());
        }
        file.put(&buf[..HEADER + self.edges.len() * 8])
    }

    fn restore(block: &Block) -> Result<Arc<Self>> {
        let mut buf = [0; MAX_BYTES];
        let bytes = &mut buf[..block.len()];
        block.read(0, bytes)?;
        let ptr = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let cap = u16::from_le_bytes(bytes[16..HEADER].try_into().unwrap()) as usize;
        Ok(Arc::new(Self {
            terminal: u64::from_le_bytes(bytes[..8].try_into().unwrap()),
            original: (ptr != 0).then_some((ptr, cap)),
            edges: bytes[HEADER..]
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&b| Edge(u64::from_le_bytes(b)))
                .collect(),
        }))
    }
}

#[derive(Clone)]
pub(super) enum Entry {
    Hot(Arc<Line>, bool),
    Cold(Block),
}

impl Entry {
    pub fn inspect<R>(&self, f: impl FnOnce(&Arc<Line>) -> R) -> Result<R> {
        match self {
            Self::Hot(line, _) => Ok(f(line)),
            Self::Cold(block) => Ok(f(&Line::restore(block)?)),
        }
    }

    // Nested trees and resources have no primary cache and never evict.
    pub fn into_resident(self) -> Arc<Line> {
        let Self::Hot(line, _) = self else {
            unreachable!("nested node evicted")
        };
        line
    }
}

#[derive(Clone)]
struct Clock {
    file: Arc<Store>,
    queue: VecDeque<usize>,
}

#[derive(Clone, Default)]
pub(super) struct Arena {
    pub entries: Vec<Entry>,
    bytes: usize,
    clock: Option<Box<Clock>>,
    claim: Claim,
}

// Account in 64 KiB increments. Writers never wait on other tables and
// never evict a node under another table's lock. A cloned snapshot shares
// its lines. A new writer on that copy obtains its own claim on first edit.
#[derive(Default)]
struct Claim {
    cache: Option<Arc<Cache>>,
    bytes: usize,
}

impl Clone for Claim {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(cache) = &self.cache {
            cache
                .draft_reserved
                .fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

impl Claim {
    fn limit(&mut self, cache: &Arc<Cache>, used: usize) -> usize {
        let budget = cache.draft_limit.load(Ordering::Relaxed);
        let mut total = cache.draft_reserved.load(Ordering::Relaxed);
        if used <= self.bytes && total <= budget {
            return self.bytes;
        }
        let want = used.next_multiple_of(UNIT);
        loop {
            let others = total - self.bytes;
            let grant = budget.saturating_sub(others).min(want);
            if grant == self.bytes {
                break;
            }
            match cache.draft_reserved.compare_exchange_weak(
                total,
                others + grant,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    if self.cache.is_none() {
                        self.cache = Some(cache.clone());
                    }
                    self.bytes = grant;
                    break;
                }
                Err(current) => total = current,
            }
        }
        self.bytes.max(UNIT)
    }
}

#[test]
fn reservations_are_shared_and_released_even_with_pinned_copies() -> Result<()> {
    let cache = Arc::new(Cache::new(Default::default())?);
    cache.draft_limit.store(32 * UNIT, Ordering::Relaxed);
    let mut a = Claim::default();
    let mut b = Claim::default();
    assert_eq!(a.limit(&cache, 19 * UNIT - 10), 19 * UNIT);
    assert_eq!(b.limit(&cache, 16 * UNIT), 13 * UNIT);
    let copy = a.clone();
    assert_eq!(cache.draft_reserved.load(Ordering::Relaxed), 32 * UNIT);
    drop(copy);
    drop(a);
    assert_eq!(b.limit(&cache, 16 * UNIT), 16 * UNIT);
    cache.draft_limit.store(9 * UNIT, Ordering::Relaxed);
    assert_eq!(b.limit(&cache, 18 * UNIT), 9 * UNIT);
    drop(b);
    assert_eq!(cache.draft_reserved.load(Ordering::Relaxed), 0);
    Ok(())
}

impl Index<usize> for Arena {
    type Output = Arc<Line>;
    fn index(&self, id: usize) -> &Arc<Line> {
        let Entry::Hot(line, _) = &self.entries[id] else {
            unreachable!("node not staged")
        };
        line
    }
}

impl Arena {
    pub fn spilling(&self) -> bool {
        self.clock.is_some()
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.clock = None;
        self.claim = Claim::default();
    }
    pub fn push(&mut self, line: Arc<Line>) {
        if let Some(clock) = &mut self.clock {
            clock.queue.push_back(self.entries.len());
        }
        self.bytes += line.charge();
        self.entries.push(Entry::Hot(line, false));
    }
    pub fn edit(&mut self, id: usize, edit: impl FnOnce(&mut Line)) {
        let Entry::Hot(line, _) = &mut self.entries[id] else {
            unreachable!("node not staged")
        };
        self.bytes -= line.charge();
        edit(Arc::make_mut(line));
        self.bytes += line.charge();
    }
    pub fn touch(&mut self, id: usize) -> Result<()> {
        match &mut self.entries[id] {
            Entry::Hot(_, used) => *used = true,
            Entry::Cold(block) => {
                let line = Line::restore(block)?;
                self.bytes += line.charge();
                self.entries[id] = Entry::Hot(line, false);
                self.clock
                    .as_mut()
                    .expect("active clock")
                    .queue
                    .push_back(id);
            }
        }
        Ok(())
    }

    // Run before a mutation. An I/O error cannot expose a half-applied edit.
    // Allow one full key path above the watermark, including long splits.
    pub fn trim(&mut self, disk: &Disk, cache: &Arc<Cache>) -> Result<()> {
        if self.bytes > UNIT && !disk.is_remote() {
            let limit = self.claim.limit(cache, self.bytes);
            if self.bytes > limit {
                self.reduce(disk, limit - limit / 8)?;
            }
        }
        Ok(())
    }
    #[cold]
    fn reduce(&mut self, disk: &Disk, target: usize) -> Result<()> {
        if self.clock.is_none() {
            self.clock = Some(Box::new(Clock {
                file: Store::open(&disk.path)?,
                queue: (0..self.entries.len()).collect(),
            }));
        }
        let clock = self.clock.as_mut().unwrap();
        while self.bytes > target {
            check(!clock.queue.is_empty(), "empty draft eviction queue")?;
            let id = clock.queue[0];
            let Entry::Hot(line, used) = &mut self.entries[id] else {
                unreachable!("duplicate eviction")
            };
            if std::mem::take(used) {
                clock.queue.pop_front();
                clock.queue.push_back(id);
            } else {
                let block = line.store(&clock.file)?;
                self.bytes -= line.charge();
                self.entries[id] = Entry::Cold(block);
                clock.queue.pop_front();
            }
        }
        crate::storage::hit("draft.nodes");
        Ok(())
    }
}
