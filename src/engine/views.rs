//! Transaction-local names for committed tables. Cache only weak handles.
//! A writer invalidates the handles *before* deciding whether old pages
//! may be reused. No read-side guard crosses a storage operation.
use super::{DBreezeEngine, Table};
use crate::{Result, invalid};
use std::{
    cell::RefCell,
    sync::{
        Arc, OnceLock, RwLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

const LIMIT: usize = 8;
const NAME_LIMIT: usize = 256;

#[derive(Default, Clone)]
pub(crate) struct ReadVersion(Arc<Publication>);

#[derive(Default)]
struct Publication {
    // Taking ownership of a table still requires a shared guard. Only
    // already copied bytes may be consumed with an epoch check alone.
    barrier: RwLock<()>,
    epoch: AtomicU64,
}

impl ReadVersion {
    // Called with State locked. The write guard waits only for readers
    // pinning a table, never for a reader that is waiting to lock State.
    pub(super) fn invalidate(&self) {
        let _guard = self.0.barrier.write().unwrap_or_else(|e| e.into_inner());
        let v = self.0.epoch.load(Ordering::Relaxed);
        self.0.epoch.store(v.saturating_add(1), Ordering::Release);
    }

    fn epoch(&self) -> u64 {
        self.0.epoch.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct Entries {
    version: u64,
    tables: Vec<Entry>,
    next: usize,
    misses: usize,
}
struct Entry {
    name: String,
    table: Weak<Table>,
    point: OnceLock<Arc<PointView>>,
}

// Shared by the committed point rows of one cached name and publication.
// Neither the original table nor the engine is kept alive by this handle.
pub(crate) struct PointView {
    original: Weak<Table>,
    base: u64,
    incarnation: u64,
    epoch: u64,
    version: ReadVersion,
    current: ChangedTable,
}

impl PointView {
    // A hit can linearize at this load. The caller must only inspect its
    // immutable preview or page, never the underlying table or mapped file.
    pub(crate) fn current(&self) -> bool {
        self.epoch != u64::MAX && self.epoch == self.version.epoch()
    }

    pub(crate) fn recent(
        &self,
        reads: &crate::disk_trie::PointReads,
        record: crate::liana_trie::Record,
    ) -> Option<crate::liana_trie::Payload> {
        reads.value(self.original.as_ptr(), self.base, record)
    }

    pub(crate) fn resolve(&self) -> Result<(Arc<Table>, bool)> {
        {
            // Same barrier as TableReads::cached. Never upgrade an old Weak
            // after the writer has counted readers and chosen page reuse.
            let _guard = self
                .version
                .0
                .barrier
                .read()
                .map_err(|_| invalid("read version poisoned"))?;
            if self.current()
                && let Some(table) = self.original.upgrade()
            {
                return Ok((table, false));
            }
        }
        // Release the version guard before locking State. An unrelated table
        // may also have invalidated the transaction's name cache.
        let table = self.current.latest(self.incarnation)?;
        let changed = self.original.as_ptr() != Arc::as_ptr(&table);
        Ok((table, changed))
    }
}
pub(crate) struct TableReads {
    version: ReadVersion,
    entries: RefCell<Entries>,
    pub(crate) point: crate::disk_trie::PointReads,
}
impl TableReads {
    pub(crate) fn new(version: ReadVersion) -> Self {
        Self {
            version,
            entries: RefCell::default(),
            point: Default::default(),
        }
    }

    fn cached(&self, engine: &DBreezeEngine, name: &str) -> Result<Option<Arc<Table>>> {
        let entries = self.entries.borrow();
        let Some(entry) = entries.tables.iter().find(|e| e.name == name) else {
            return Ok(None);
        };
        let guard = self
            .version
            .0
            .barrier
            .read()
            .map_err(|_| invalid("read version poisoned"))?;
        if entries.version != self.version.epoch() || engine.state.is_poisoned() {
            return Ok(None);
        }
        // If still current, make the reader visible to the publishing
        // writer's Arc::strong_count under the lock protecting the version.
        let table = entry.table.upgrade();
        drop(guard);
        Ok(table)
    }

    pub(crate) fn read(&self, engine: &DBreezeEngine, name: &str) -> Result<Arc<Table>> {
        if let Some(table) = self.cached(engine, name)? {
            return Ok(table);
        }
        let mut state = engine.readable(name)?;
        let table = state.table(name, false)?;
        // A missing table uses an empty temporary view, without registering
        // table usage. Never retain it across creation by another thread.
        if name.len() > NAME_LIMIT || !state.tables.contains_key(name) {
            return Ok(table);
        }
        // State is still locked, so no writer can invalidate this version.
        let version = self.version.epoch();
        if version == u64::MAX {
            return Ok(table);
        }
        let entries = &mut *self.entries.borrow_mut();
        if entries.version != version {
            entries.tables.clear();
            entries.next = 0;
            entries.misses = 0;
            entries.version = version;
        }
        if entries.tables.len() < LIMIT {
            entries.tables.push(Entry {
                name: name.to_owned(),
                table: Arc::downgrade(&table),
                point: OnceLock::new(),
            });
        } else {
            // A cycle over LIMIT+1 names defeats a plain FIFO. Throttle
            // replacement after saturation and reuse the string buffers.
            entries.misses += 1;
            if entries.misses == LIMIT {
                entries.misses = 0;
                let entry = &mut entries.tables[entries.next];
                entry.name.clear();
                entry.name.push_str(name);
                entry.table = Arc::downgrade(&table);
                entry.point.take();
                entries.next = (entries.next + 1) % LIMIT;
            }
        }
        Ok(table)
    }

    pub(crate) fn point_view(
        &self,
        engine: &DBreezeEngine,
        name: &str,
        table: &Arc<Table>,
    ) -> Arc<PointView> {
        let create = |epoch| {
            Arc::new(PointView {
                original: Arc::downgrade(table),
                base: table.base,
                incarnation: table.incarnation,
                epoch,
                version: self.version.clone(),
                current: ChangedTable::new(engine, name),
            })
        };
        let entries = self.entries.borrow();
        if let Some(entry) = entries
            .tables
            .iter()
            .find(|e| e.table.as_ptr() == Arc::as_ptr(table) && e.name == name)
        {
            return entry.point.get_or_init(|| create(entries.version)).clone();
        }
        // Uncached names have no epoch recorded under State. Always resolve
        // those via the normal publication barrier.
        create(u64::MAX)
    }
}

// Published only on an obsolete committed version that is still in use.
// Jump directly to the current incarnation through a weak engine handle.
// No chain of old versions keeps rows, disk pages or the engine alive.
#[derive(Clone)]
pub(crate) struct ChangedTable {
    state: Weak<std::sync::Mutex<super::State>>,
    health: Arc<super::Health>,
    name: Box<str>,
}
impl ChangedTable {
    pub(super) fn new(db: &DBreezeEngine, name: &str) -> Self {
        Self {
            state: Arc::downgrade(&db.state),
            health: db.health.clone(),
            name: name.into(),
        }
    }
    pub(crate) fn latest(&self, incarnation: u64) -> Result<Arc<Table>> {
        let state = self
            .state
            .upgrade()
            .ok_or_else(|| invalid("engine closed"))?;
        let guard = state.lock().map_err(|_| invalid("engine poisoned"))?;
        let state = super::publication::wait_readable(guard, &self.health.changed, &self.name)?;
        state
            .tables
            .get(&*self.name)
            .filter(|t| t.incarnation == incarnation)
            .cloned()
            .ok_or_else(|| invalid("stale table address"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hot_names_are_bounded_and_do_not_pin_old_tables() -> Result<()> {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["r*"])?;
        let names = (0..=LIMIT).map(|id| format!("r{id}")).collect::<Vec<_>>();
        let long = "r".repeat(NAME_LIMIT + 1);
        for n in names.iter().chain([&long]) {
            tx.insert(n, 1, 1)?;
        }
        tx.commit()?;
        let reads = TableReads::new(db.lock()?.read_version.clone());
        assert_eq!(reads.read(&db, &long)?.count(), 1);
        assert_eq!(reads.read(&db, "absent")?.count(), 0);
        assert!(reads.entries.borrow().tables.is_empty());
        for n in &names {
            reads.read(&db, n)?;
        }
        let first = reads.cached(&db, &names[0])?.unwrap();
        let weak = Arc::downgrade(&first);
        drop(first);
        let mut hits = 0;
        for _ in 0..50 {
            for n in &names {
                hits += usize::from(reads.cached(&db, n)?.is_some());
                reads.read(&db, n)?;
            }
        }
        assert!(hits > 50 * LIMIT / 2);
        assert_eq!(reads.entries.borrow().tables.len(), LIMIT);
        tx.insert(&names[0], 2, 2)?;
        tx.commit()?;
        assert!(weak.upgrade().is_none());
        for n in &names {
            assert!(reads.cached(&db, n)?.is_none());
        }
        assert_eq!(reads.read(&db, &names[0])?.count(), 2);
        Ok(())
    }
}
