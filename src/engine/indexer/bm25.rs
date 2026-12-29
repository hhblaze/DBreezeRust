//! A durable set of BM25 wake-ups. Only the index itself owns document
//! changes. Persist a wake-up first so even old journal recovery is safe.
//! A crash before commit can leave a harmless wake-up with no pending rows.
use super::*;

// RemoteInstance has no exists-only request. Register once, including
// for local writers whose database may later be served over that protocol.
const SCHEMA_KEY: &[u8] = b"@@@@BM25Indexer";

#[derive(Default)]
pub(super) struct Queue {
    table: Option<Table>,
    pending: HashSet<String>,
    ready: VecDeque<String>,
    // Park malformed logical records without hiding otherwise usable work.
    invalid_names: HashSet<String>,
    pub(super) invalid_rows: u64,
}

impl Queue {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.pending.contains(name) || self.invalid_names.contains(name)
    }

    pub(super) fn count(&self) -> u64 {
        self.pending.len() as u64 + self.invalid_rows
    }

    fn track(&mut self, name: String) {
        self.pending.insert(name.clone());
        self.ready.push_back(name);
    }

    fn load(&mut self, mut table: Table, cache: &Arc<crate::cache::Cache>) -> Result<()> {
        for (key, &row) in table.index.iter() {
            let value = table.value(row)?;
            let Ok(name) = std::str::from_utf8(key) else {
                self.invalid_rows += 1;
                continue;
            };
            if valid(name).is_err() {
                self.invalid_rows += 1;
                continue;
            }
            match value.as_deref() {
                Some([0]) => {}
                Some([1]) => self.track(name.to_owned()),
                _ => {
                    self.invalid_names.insert(name.to_owned());
                    self.invalid_rows += 1;
                }
            }
        }
        // The small system-table index is convenient for recovery, but
        // serializing it on every flip appends a fresh set of trie nodes.
        // Switch to the normal incremental disk writer after the one scan.
        if table.disk.is_some() {
            let root = table.read(0, 64)?;
            table.tree = Some(crate::disk_trie::Tree::from_root(&root, table.base, cache)?);
            table.index = Arc::default();
        }
        self.table = Some(table);
        Ok(())
    }

    // Only the worker moves the head. Writers can only append to the tail.
    pub(super) fn next(&mut self, parked: &HashSet<String>) -> Option<String> {
        for _ in 0..self.ready.len() {
            if !parked.contains(self.ready.front()?) {
                return self.ready.front().cloned();
            }
            self.ready.rotate_left(1);
        }
        None
    }

    // Queue handles never escape the engine lock, so unlike user tables
    // they have no outstanding read views or resource leases.
    fn persist(table: &mut Table) -> Result<()> {
        table.prepare(crate::storage::Readers::None)?;
        table.finish()
    }

    fn acknowledge(&mut self, name: &str) -> Result<()> {
        // Overwrite a single byte in place. Repeated activate/drain cycles
        // should not append a new trie record for every commit.
        let table = self.table.as_mut().expect("active BM25 queue");
        table.put(name.as_bytes().to_vec(), Some(&[0]))?;
        Self::persist(table)?;
        self.pending.remove(name);
        self.ready.pop_front();
        Ok(())
    }
}

impl State {
    pub(in crate::engine) fn open_bm25_queue(&mut self, mode: placement::Mode) -> Result<()> {
        let exists = if self.config.remote.is_some() {
            self.schema.index.contains_key(SCHEMA_KEY)
        } else {
            match (mode, &self.config.folder) {
                (placement::Mode::Existing, _) => true,
                (placement::Mode::Normal, Some(dir)) => dir.join(BM25_NAME).try_exists()?,
                _ => false,
            }
        };
        if exists {
            let table = mode.open(&self.config, BM25_NAME, &self.cache, self.pins.as_deref())?;
            self.indexer.bm25.load(table, &self.cache)?;
        }
        Ok(())
    }

    pub(in crate::engine) fn arm_bm25(&mut self, mut names: Vec<String>) -> Result<()> {
        let q = &mut self.indexer.bm25;
        check(
            !names.iter().any(|name| q.invalid_names.contains(name)),
            "invalid BM25 queue record",
        )?;
        names.retain(|name| !q.pending.contains(name));
        if names.is_empty() {
            return Ok(());
        }
        if q.table.is_none() {
            if self.schema.disk.is_some() && !self.schema.index.contains_key(SCHEMA_KEY) {
                let mut schema = self.schema.clone();
                schema.put(SCHEMA_KEY.to_vec(), Some(&[1]))?;
                if let Err(error) = schema.save() {
                    self.fail("BM25Indexer.Register");
                    return Err(error);
                }
                self.schema = schema;
            }
            let mode = if self.require_registered {
                placement::Mode::New
            } else {
                placement::Mode::Normal
            };
            q.load(
                mode.open(&self.config, BM25_NAME, &self.cache, None)?,
                &self.cache,
            )?;
        }
        let table = q.table.as_mut().expect("opened BM25 queue");
        for name in &names {
            table.put(name.as_bytes().to_vec(), Some(&[1]))?;
        }
        if let Err(error) = Queue::persist(table) {
            self.fail("BM25Indexer.Enqueue");
            return Err(error);
        }
        hit("bm25.queue-prepared");
        for name in names {
            q.track(name);
        }
        Ok(())
    }
}

impl DBreezeEngine {
    pub(super) fn bm25_step(&self, name: &str) -> Result<()> {
        let mut tx = self.get_transaction()?;
        tx.synchronize_tables(&[name])?;
        check(
            self.scheme().if_user_table_exists(name)?,
            "unbound deferred BM25 table",
        )?;
        // A newly created index can still be empty after pre-decision rollback.
        let more = if tx.count(name)? == 0 {
            false
        } else {
            let more = tx.apply_bm25_queue(name)?;
            tx.commit()?;
            hit("bm25.indexed");
            more
        };
        // Keep the table reservation through acknowledgement. Otherwise a
        // writer could reuse our marker just before we clear it.
        let mut s = self.lock()?;
        if more {
            s.indexer.bm25.ready.rotate_left(1);
        } else if let Err(error) = s.indexer.bm25.acknowledge(name) {
            s.fail("BM25Indexer.Acknowledge");
            return Err(error);
        }
        Ok(())
    }
}
