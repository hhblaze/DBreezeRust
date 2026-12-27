//! Engine-wide limits apply to cache entries, not to rows held by callers,
//! snapshots of overwritten bytes, transaction drafts or the OS file cache.
use crate::{
    Result, check,
    disk_trie::Nodes,
    invalid,
    storage::{PAGE, Page},
};
use std::sync::{
    OnceLock, RwLock,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

/// Maximum resident entries shared by all files of a single engine.
/// Use zero to disable either cache. Each limit may be at most 2^24.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheOptions {
    /// Each page holds up to 4096 bytes.
    pub page_slots: usize,
    /// Each decoded trie node has at most 256 edges.
    pub node_slots: usize,
}
impl Default for CacheOptions {
    fn default() -> Self {
        Self {
            page_slots: 8192,
            node_slots: 8192,
        }
    }
}

/// Approximate under concurrent access. Byte counts exclude allocator and directory overhead.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CacheUsage {
    pub pages: usize,
    pub page_bytes: usize,
    pub nodes: usize,
    /// Allocated edge arrays in resident decoded nodes.
    pub edge_bytes: usize,
}

const WAYS: usize = 4;
const GROUP: usize = 64;
struct Entry {
    file: u64,
    start: u64,
    bytes: Page,
}
#[derive(Default)]
struct Set {
    entries: Vec<Entry>,
    next: usize,
}
type Group = Box<[RwLock<Set>]>;
pub(crate) struct Cache {
    #[cfg(all(windows, target_pointer_width = "64"))]
    pub(crate) mapped: AtomicU64,
    serial: AtomicU64,
    files: AtomicU64,
    pages: Box<[OnceLock<Group>]>,
    slots: usize,
    pub nodes: Nodes,
    pub draft_limit: AtomicUsize,
    pub draft_reserved: AtomicUsize,
    // Shared across all local tables and old generations, independently
    // of the ordinary read cache and the writer's draft budget.
    pub(crate) history_pages: AtomicUsize,
}
impl Cache {
    #[cfg(all(windows, target_pointer_width = "64"))]
    pub(crate) fn pages_enabled(&self) -> bool {
        self.slots != 0
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    pub(crate) fn prefer_preview(&self, len: u64) -> bool {
        self.slots != 0 && len > self.slots as u64 * PAGE
    }

    pub fn new(options: CacheOptions) -> Result<Self> {
        let slots = options.page_slots;
        check(
            slots <= 1 << 24 && options.node_slots <= 1 << 24,
            "cache limit exceeds 2^24 slots",
        )?;
        Ok(Self {
            #[cfg(all(windows, target_pointer_width = "64"))]
            mapped: AtomicU64::new(0),
            serial: AtomicU64::new(1),
            files: AtomicU64::new(1),
            pages: (0..slots.div_ceil(WAYS * GROUP))
                .map(|_| OnceLock::new())
                .collect(),
            slots,
            nodes: Nodes::new(options.node_slots),
            draft_limit: AtomicUsize::new(16 << 20),
            draft_reserved: AtomicUsize::new(0),
            history_pages: AtomicUsize::new(0),
        })
    }

    // Identities outlive open handles in the eviction queues. Neither paths
    // nor offsets alone are unique after replacement, recovery or a rename.
    pub fn identity(&self) -> Result<u64> {
        Self::next(&self.serial)
    }

    // Only file opens and replacements should affect the layout of page
    // sets. Trie generations and publication epochs have their own namespace.
    pub fn file_identity(&self) -> Result<u64> {
        Self::next(&self.files)
    }

    #[allow(deprecated, reason = "Rust 1.89 predates Atomic::try_update")]
    fn next(counter: &AtomicU64) -> Result<u64> {
        counter
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| invalid("cache identity exhausted"))
    }

    fn set(&self, file: u64, start: u64) -> (usize, usize) {
        let sets = self.slots.div_ceil(WAYS);
        // Fibonacci hashing spreads nearby file numbers over the entire
        // directory, including non-power-of-two cache sizes. Consecutive
        // pages within a file still visit consecutive sets.
        let hash = file.wrapping_mul(0x9e3779b97f4a7c15);
        let salt = ((hash as u128 * sets as u128) >> 64) as usize;
        let i = (salt.wrapping_add((start / PAGE) as usize)) % sets;
        (i, WAYS.min(self.slots - i * WAYS))
    }

    // Disk::io prevents a writer invalidating an entry during a load.
    // Never hold a set lock across I/O or acquire two set locks at once.
    pub fn page(
        &self,
        file: u64,
        start: u64,
        n: usize,
        load: impl FnOnce() -> Result<Page>,
    ) -> Result<Page> {
        if self.slots == 0 {
            return load();
        }
        let (i, capacity) = self.set(file, start);
        let group =
            self.pages[i / GROUP].get_or_init(|| (0..GROUP).map(|_| RwLock::default()).collect());
        let set = &group[i % GROUP];
        let matches = |e: &&Entry| e.file == file && e.start == start;
        {
            let guard = set.read().map_err(|_| invalid("page lock poisoned"))?;
            if let Some(entry) = guard.entries.iter().find(matches)
                && entry.bytes.len() >= n
            {
                return Ok(entry.bytes.clone());
            }
        }
        let bytes = load()?;
        let mut guard = set.write().map_err(|_| invalid("page lock poisoned"))?;
        if let Some(entry) = guard
            .entries
            .iter_mut()
            .find(|e| e.file == file && e.start == start)
        {
            // A shorter snapshot must not evict a concurrently loaded longer page.
            if entry.bytes.len() >= n {
                return Ok(entry.bytes.clone());
            }
            entry.bytes = bytes.clone();
        } else {
            let entry = Entry {
                file,
                start,
                bytes: bytes.clone(),
            };
            if guard.entries.len() < capacity {
                guard.entries.push(entry);
            } else {
                let next = guard.next;
                guard.entries[next] = entry;
                guard.next = (next + 1) % capacity;
            }
        }
        Ok(bytes)
    }

    pub fn invalidate(&self, file: u64, start: u64) -> Result<()> {
        if self.slots == 0 {
            return Ok(());
        }
        let (i, _) = self.set(file, start);
        if let Some(group) = self.pages[i / GROUP].get() {
            group[i % GROUP]
                .write()
                .map_err(|_| invalid("page lock poisoned"))?
                .entries
                .retain(|e| e.file != file || e.start != start);
        }
        Ok(())
    }

    pub fn usage(&self) -> Result<CacheUsage> {
        let mut stats = CacheUsage::default();
        for group in self.pages.iter().filter_map(OnceLock::get) {
            for set in group {
                let guard = set.read().map_err(|_| invalid("page lock poisoned"))?;
                stats.pages += guard.entries.len();
                stats.page_bytes += guard.entries.iter().map(|e| e.bytes.len()).sum::<usize>();
            }
        }
        self.nodes.measure(&mut stats)?;
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sets_do_not_depend_on_the_number_of_trie_versions() -> Result<()> {
        for slots in [1, 3, 5, 65, 4095, 8192] {
            let options = CacheOptions {
                page_slots: slots,
                node_slots: 0,
            };
            let a = Cache::new(options)?;
            let b = Cache::new(options)?;
            let mut capacity = 0;
            for step in 0..16 {
                for _ in 0..step {
                    b.identity()?;
                }
                let first = a.file_identity()?;
                let second = b.file_identity()?;
                assert_eq!(first, second);
                let mut seen = std::collections::HashSet::new();
                for page in 0..slots.div_ceil(WAYS) {
                    let start = page as u64 * PAGE;
                    let (set, ways) = a.set(first, start);
                    assert_eq!((set, ways), b.set(second, start));
                    assert!(seen.insert(set));
                    if step == 0 {
                        capacity += ways;
                    }
                }
            }
            assert_eq!(capacity, slots);
        }
        Ok(())
    }

    #[test]
    fn eight_files_do_not_evict_each_others_hot_records() -> Result<()> {
        let options = CacheOptions::default();
        for offset in 0..16 {
            let cache = Cache::new(options)?;
            for _ in 0..offset {
                cache.file_identity()?;
            }
            let mut occupancy = vec![0; options.page_slots.div_ceil(WAYS)];
            for _ in 0..8 {
                let file = cache.file_identity()?;
                // Header and 250k pairs of Int32 keys and values, excluding
                // the trailing trie pages of the cache benchmark.
                for page in 0..(64 + 250_000 * 15u64).div_ceil(PAGE) {
                    let (set, capacity) = cache.set(file, page * PAGE);
                    occupancy[set] += 1;
                    assert!(occupancy[set] <= capacity);
                }
            }
        }
        Ok(())
    }
}
