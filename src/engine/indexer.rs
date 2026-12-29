//! Persistent WABI work queue. Stage work in the same journal group as
//! the document and expose it to workers after finalizing the document.
use super::*;
use crate::{
    Encode,
    utils::biser::{Compression, SetMap, decode_sets, encode_sets},
};
use std::{
    collections::VecDeque,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

/// Names retain the spelling used by DBreeze.Net8. Callbacks run without
/// the database mutex. Native callbacks run on the worker, while the
/// CLR-compatible setter dispatches each event independently.
pub type BackgroundNotifier = Arc<dyn Fn(&str, Option<&io::Error>) + Send + Sync>;
pub(super) const BM25_NAME: &str = "_DBreezeBM25Indexer";
mod bm25;
pub(super) const NAME: &str = "_DBreezeTextIndexer";
#[derive(Default)]
pub(super) struct Indexer {
    table: Table,
    bm25: bm25::Queue,
    sequence: i64,
    recovered_through: i64,
    // Count durable rows per name, including batches being processed.
    pending: HashMap<String, usize>,
    unreadable: bool,
    requested: bool,
    running: bool,
    stopping: bool,
    last_error: Option<String>,
    notifier: Option<BackgroundNotifier>,
    dispatch_separately: bool,
    worker_id: Option<ThreadId>,
    #[cfg(test)]
    after_read: Option<std::sync::mpsc::Sender<std::sync::mpsc::Sender<()>>>,
}

struct Batch {
    keys: Vec<Vec<u8>>,
    tables: SetMap,
    vector: bool,
    recovered: bool,
    rows: BTreeMap<String, usize>,
}
impl State {
    pub(crate) fn require_index_idle(&self, name: &str) -> Result<()> {
        if self.indexer.unreadable
            || self.indexer.pending.contains_key(name)
            || self.indexer.bm25.contains(name)
        {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        Ok(())
    }
}

fn decode_row(bytes: Option<Vec<u8>>) -> Result<SetMap> {
    let bytes = bytes.ok_or_else(|| invalid("missing deferred index payload"))?;
    let payload = decode_sets(&bytes, Compression::NoCompression, bytes.len())?;
    check(!payload.is_empty(), "empty deferred index payload")?;
    Ok(payload)
}

impl Indexer {
    fn count(&self) -> u64 {
        self.table.count() + self.bm25.count()
    }
    pub(super) fn track(&mut self, tasks: &SetMap) {
        for name in tasks.keys() {
            if let Some(count) = self.pending.get_mut(name) {
                *count += 1;
            } else {
                self.pending.insert(name.clone(), 1);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn replace_sequence(&mut self, sequence: i64) -> i64 {
        std::mem::replace(&mut self.sequence, sequence)
    }

    pub(super) fn open(
        config: &Configuration,
        mut open: impl FnMut(&str) -> Result<Table>,
    ) -> Result<Self> {
        let mut table = open(NAME)?;
        if let Some(folder) = &config.folder
            && table.count() == 0
            && table.end() > 100_000
        {
            use crate::storage::{Storage, StorageLayer, TrieSettings};
            drop(table);
            let mut raw =
                StorageLayer::new(folder.join(NAME), TrieSettings::default(), config.clone())?;
            raw.recreate_files()?;
            drop(raw);
            table = open(NAME)?;
        }
        let ticks = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos()
            / 100
            + 621355968000000000;
        let mut sequence = i64::try_from(ticks).map_err(|_| invalid("UTC tick overflow"))?;
        let mut pending = HashMap::new();
        let mut unreadable = false;
        for (key, record) in table.index.iter() {
            let bytes = match key.as_slice() {
                [0, 0, seq @ ..] if seq.len() == 8 => seq,
                seq if seq.len() == 8 => seq,
                _ => continue,
            };
            sequence = sequence.max(i64::decode(bytes)?);
            if key.len() != 10 && !unreadable {
                match table.value(*record).and_then(decode_row) {
                    Ok(tasks) => {
                        for name in tasks.into_keys() {
                            *pending.entry(name).or_insert(0) += 1;
                        }
                    }
                    Err(_) => unreadable = true,
                }
            }
        }
        Ok(Self {
            table,
            bm25: bm25::Queue::default(),
            sequence,
            recovered_through: sequence,
            pending,
            unreadable,
            requested: false,
            running: false,
            stopping: false,
            last_error: None,
            notifier: None,
            dispatch_separately: false,
            worker_id: None,
            #[cfg(test)]
            after_read: None,
        })
    }
    pub(super) fn stage(&mut self, ids: &SetMap) -> Result<Table> {
        let value = encode_sets(ids, Compression::NoCompression)?
            .ok_or_else(|| invalid("empty indexing task"))?;
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| invalid("deferred indexing sequence exhausted"))?;
        let mut table = self.table.clone();
        let key = self.sequence.encode()?;
        table.put(key, Some(&value))?;
        Ok(table)
    }
    pub(super) fn finish(&mut self, table: Table) -> Result<()> {
        table.finish()?;
        self.table = table;
        hit("index.queued");
        Ok(())
    }
    pub(super) fn abort_prepare(&mut self, prepared: bool) -> Result<()> {
        if let Some(current) = self.table.abort_prepare(prepared)? {
            self.table = current;
        }
        Ok(())
    }
    fn batch(&self, parked: Option<&Vec<u8>>, isolate: bool) -> Result<Option<Batch>> {
        use std::ops::Bound::{Excluded, Unbounded};
        let start = parked.map_or(Unbounded, Excluded);
        let mut entries = self
            .table
            .index
            .range::<Vec<u8>, _>((start, Unbounded))
            .peekable();
        let Some(&(first, _)) = entries.peek() else {
            return Ok(None);
        };
        let vector = first.first() == Some(&0);
        let mut batch = Batch {
            keys: Vec::new(),
            tables: SetMap::new(),
            vector,
            recovered: !vector
                && first.len() >= 8
                && i64::decode(&first[..8])? <= self.recovered_through,
            rows: BTreeMap::new(),
        };
        let mut vectors = 0;
        for (key, record) in entries {
            if vector {
                if key.first() != Some(&0) {
                    break;
                }
                check(
                    key.len() == 10 && key[1] == 0,
                    "invalid deferred vector key",
                )?;
            } else {
                check(key.len() == 8, "invalid deferred text key")?;
            }
            let payload = decode_row(self.table.value(*record)?)?;
            vectors += payload.len();
            for (name, items) in payload {
                valid(&name)?;
                if !vector {
                    *batch.rows.entry(name.clone()).or_default() += 1;
                }
                batch.tables.entry(name).or_default().extend(items);
            }
            batch.keys.push(key.clone());
            if (!vector && (isolate || batch.keys.len() == 10)) || (vector && vectors > 500) {
                break;
            }
        }
        Ok(Some(batch))
    }
    fn acknowledge(&mut self, keys: Vec<Vec<u8>>, rows: BTreeMap<String, usize>) -> Result<()> {
        let mut table = self.table.clone();
        for key in keys {
            check(table.remove(&key)?, "missing deferred index task")?;
        }
        table.save()?;
        self.table = table;
        for (name, count) in rows {
            let Some(pending) = self.pending.get_mut(&name) else {
                check(self.unreadable, "untracked deferred task")?;
                continue;
            };
            *pending = pending.saturating_sub(count);
            if *pending == 0 {
                self.pending.remove(&name);
            }
        }
        Ok(())
    }
}

impl DBreezeEngine {
    /// Replace the observer for subsequent background operations.
    pub fn set_background_tasks_external_notifier(
        &self,
        notifier: Option<BackgroundNotifier>,
    ) -> Result<()> {
        self.set_observer(notifier, false)
    }

    /// Each event captures the current callback before dispatching it
    /// independently. Completion and delivery can occur in either order.
    pub fn set_background_tasks_external_notifier_net8(
        &self,
        notifier: Option<BackgroundNotifier>,
    ) -> Result<()> {
        self.set_observer(notifier, true)
    }

    pub fn background_tasks_external_notifier(&self) -> Result<Option<BackgroundNotifier>> {
        Ok(self.lock()?.indexer.notifier.clone())
    }

    fn set_observer(&self, notifier: Option<BackgroundNotifier>, separate: bool) -> Result<()> {
        let old = {
            let mut s = self.lock()?;
            s.indexer.dispatch_separately = separate;
            std::mem::replace(&mut s.indexer.notifier, notifier)
        };
        // Captured values may themselves perform database operations.
        drop(old);
        Ok(())
    }

    fn notify_index(&self, name: &'static str, error: Option<io::Error>) {
        let (callback, separate) = {
            let Ok(s) = self.state.lock() else { return };
            let Some(callback) = s.indexer.notifier.clone() else {
                return;
            };
            if s.indexer.dispatch_separately && error.is_some() && s.indexer.stopping {
                return;
            }
            (callback, s.indexer.dispatch_separately)
        };
        let send = move || {
            let _ = catch_unwind(AssertUnwindSafe(|| callback(name, error.as_ref())));
        };
        if separate {
            let _ = thread::Builder::new()
                .name("dbreeze-notify".into())
                .spawn(send);
        } else {
            send();
        }
    }
    pub fn pending_index_tasks(&self) -> Result<u64> {
        Ok(self.lock()?.indexer.count())
    }
    /// Wait until dispatched indexing has finished. Drop the writing transaction
    /// first. Its reservations are retained across repeated commit cycles.
    pub fn wait_for_text_indexing(&self) -> Result<()> {
        let mut s = self.lock()?;
        let this = thread::current().id();
        check(
            !s.active.contains_key(&this) && s.indexer.worker_id != Some(this),
            "cannot wait for indexing inside a transaction or callback",
        )?;
        while s.indexer.requested || s.indexer.running {
            s = self
                .health
                .changed
                .wait(s)
                .map_err(|_| invalid("engine poisoned"))?;
            s.ensure_operable()?;
        }
        if let Some(message) = &s.indexer.last_error {
            return Err(io::Error::other(message.clone()));
        }
        Ok(())
    }
    /// Recover WABI changes left by an older writer between the document
    /// commit and enqueue. Call outside a transaction for a known text table
    /// using the same index settings and encryption as the original writer.
    /// This scans the table once. Normal opens never need to scan user data.
    /// Returns the number of pending documents applied atomically.
    pub fn recover_pending_text(&self, table: &str) -> Result<usize> {
        self.wait_for_text_indexing()?;
        let mut tx = self.get_transaction()?;
        tx.synchronize_tables(&[table])?;
        // Never consume a pending marker while the reference engine could
        // still see a live task for it and replay it as a deletion.
        check(
            self.pending_index_tasks()? == 0,
            "indexing restarted during recovery",
        )?;
        let ids = tx.pending_text_ids(table)?;
        if !ids.is_empty() {
            tx.index_pending(table, &ids)?;
            tx.commit()?;
        }
        Ok(ids.len())
    }

    /// Retry a retained queue after fixing a transient error.
    pub fn resume_text_indexing(&self) -> Result<()> {
        let mut state = self.lock()?;
        self.schedule(&mut state)
    }
    pub(crate) fn enqueue_index_tasks(&self, state: &mut State, ids: &SetMap) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        hit("index.before-enqueue");
        state
            .indexer
            .stage(ids)
            .and_then(|mut queue| {
                queue.prepare(crate::storage::Readers::All)?;
                state.indexer.finish(queue)
            })
            .inspect_err(|_| state.fail("TextDeferredIndexer.Enqueue"))?;
        state.indexer.track(ids);
        self.schedule(state)
    }
    pub(super) fn schedule(&self, s: &mut State) -> Result<()> {
        if s.indexer.count() == 0 {
            return Ok(());
        }
        let mut handle = self
            .worker
            .as_ref()
            .ok_or_else(|| invalid("recursive indexing"))?
            .lock()
            .map_err(|_| invalid("index worker poisoned"))?;
        if handle.is_none() {
            let engine = Self {
                drafts: self.drafts.clone(),
                state: self.state.clone(),
                health: self.health.clone(),
                worker: None,
            };
            *handle = Some(
                thread::Builder::new()
                    .name("dbreeze-index".into())
                    .spawn(move || engine.worker_loop())?,
            );
        }
        s.indexer.requested = true;
        self.health.changed.notify_all();
        Ok(())
    }
    fn worker_loop(&self) {
        loop {
            let Ok(mut s) = self.state.lock() else { return };
            s.indexer.worker_id = Some(thread::current().id());
            while !s.indexer.requested && !s.indexer.stopping && !s.failed() {
                s = match self.health.changed.wait(s) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if s.indexer.stopping || s.failed() {
                return;
            }
            s.indexer.requested = false;
            s.indexer.running = true;
            drop(s);
            self.notify_index("TextDefferedIndexingHasStarted", None);
            let result = catch_unwind(AssertUnwindSafe(|| self.drain_index()))
                .unwrap_or_else(|_| Err(io::Error::other("indexer panicked")));
            let failure = match result {
                Ok(parked) => parked,
                Err(error) => {
                    let message = error.to_string();
                    self.notify_index("TextDefferedIndexingHasFailed", Some(error));
                    Some(message)
                }
            };
            self.notify_index("TextDefferedIndexingHasFinished", None);
            let Ok(mut s) = self.state.lock() else {
                self.health.changed.notify_all();
                return;
            };
            s.indexer.last_error = failure;
            s.indexer.running = false;
            if s.indexer.count() == 0 {
                s.indexer.requested = false;
            }
            self.health.changed.notify_all();
        }
    }
    fn drain_index(&self) -> Result<Option<String>> {
        // Park failures for this pass only. Give each queue one bounded
        // batch per round, rotating BM25 tables between chunks.
        let mut parked = None;
        let mut failed_names = HashSet::new();
        let mut failure = None;
        let mut isolate = false;
        let mut text_failed = false;
        let invalid_rows = self.lock()?.indexer.bm25.invalid_rows;
        if invalid_rows != 0 {
            let message = format!("{invalid_rows} invalid BM25 queue records");
            self.notify_index(
                "TextDefferedIndexingHasFailed",
                Some(io::Error::other(message.clone())),
            );
            failure = Some(message);
        }
        loop {
            let mut work = false;
            if !text_failed {
                match self.text_step(&mut parked, &mut isolate, &mut failure) {
                    Ok(processed) => work = processed,
                    Err(error) => {
                        text_failed = true;
                        failure = Some(error.to_string());
                        self.notify_index("TextDefferedIndexingHasFailed", Some(error));
                    }
                }
            }
            let name = {
                let mut s = self.lock()?;
                if s.indexer.stopping {
                    return Ok(failure);
                }
                s.indexer.bm25.next(&failed_names)
            };
            if let Some(name) = name {
                work = true;
                if let Err(error) = self.bm25_step(&name) {
                    failed_names.insert(name);
                    failure = Some(error.to_string());
                    self.notify_index("TextDefferedIndexingHasFailed", Some(error));
                }
            }
            if !work {
                return Ok(failure);
            }
        }
    }

    fn text_step(
        &self,
        parked: &mut Option<Vec<u8>>,
        isolate: &mut bool,
        failure: &mut Option<String>,
    ) -> Result<bool> {
        let mut batch = {
            let s = self.lock()?;
            if s.indexer.stopping || s.indexer.table.count() == 0 {
                return Ok(false);
            }
            let Some(batch) = s.indexer.batch(parked.as_ref(), *isolate)? else {
                return Ok(false);
            };
            batch
        };
        #[cfg(test)]
        {
            let hook = self.lock()?.indexer.after_read.clone();
            if let Some(hook) = hook {
                let (resume, wait) = std::sync::mpsc::channel();
                hook.send(resume).unwrap();
                wait.recv_timeout(std::time::Duration::from_secs(15))
                    .unwrap();
            }
        }
        if !batch.tables.is_empty() {
            let mut tx = self.get_transaction()?;
            tx.synchronize_tables(&batch.tables.keys().map(String::as_str).collect::<Vec<_>>())?;
            // Transaction.Vector.cs defines the legacy hook as a no-op.
            // New HNSW graphs are maintained by normal write transactions.
            if batch.recovered
                && let Some(name) = tx.check_recovered_tasks(&mut batch.tables)?
            {
                drop(tx);
                *isolate = batch.keys.len() > 1;
                if !*isolate {
                    *parked = batch.keys.pop();
                    let reason = format!("unbound deferred WABI task for {name}");
                    self.notify_index(
                        "TextDefferedIndexingHasFailed",
                        Some(io::Error::other(reason.clone())),
                    );
                    *failure = Some(reason);
                }
                return Ok(true);
            }
            if !batch.vector {
                tx.index_pending_batch(&batch.tables)?;
            }
            tx.commit()?;
        }
        hit("index.committed");
        let mut s = self.lock()?;
        if s.indexer.stopping {
            return Ok(false);
        }
        if let Err(e) = s.indexer.acknowledge(batch.keys, batch.rows) {
            s.fail("TextDeferredIndexer.RemoveProcessedRows");
            return Err(e);
        }
        Ok(true)
    }
}

impl Drop for DBreezeEngine {
    fn drop(&mut self) {
        let Some(worker) = &mut self.worker else {
            return;
        };
        // Only the owning engine starts disposal. Report it before
        // waiting for an active worker or closing any table files.
        // A failed constructor has no published engine to dispose.
        if self.health.state.get().is_some() {
            self.health.disposed.store(true, Ordering::Release);
        }
        if let Some(handle) = worker.get_mut().unwrap_or_else(|e| e.into_inner()).take() {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .indexer
                .stopping = true;
            self.health.changed.notify_all();
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
        self.stop_remote_idle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_name_survives_batch_read_and_a_second_commit() -> Result<()> {
        let db = DBreezeEngine::memory()?;
        let (ready, batches) = std::sync::mpsc::channel();
        db.lock()?.indexer.after_read = Some(ready);
        let add = |id, word| -> Result<()> {
            let mut tx = db.get_transaction()?;
            tx.text_insert_deferred("s", &[id], "", word)?;
            tx.commit()
        };
        let next = || {
            batches
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
        };
        add(1, "green")?;
        let first = next();
        assert!(db.scheme().rename_table("s", "moved").is_err());
        add(2, "blue")?;
        assert_eq!(db.pending_index_tasks()?, 2);
        first.send(()).unwrap();
        let second = next();
        assert_eq!(db.pending_index_tasks()?, 1);
        assert!(db.scheme().delete_table("s").is_err());
        db.lock()?.indexer.after_read = None;
        second.send(()).unwrap();
        db.wait_for_text_indexing()?;
        assert_eq!(db.pending_index_tasks()?, 0);
        {
            let tx = db.get_transaction()?;
            for (id, word) in [(1, "green"), (2, "blue")] {
                assert!(
                    tx.text_search("s", "", word, true)?
                        .document_ids()
                        .eq([vec![id]])
                );
            }
        }
        db.scheme().delete_table("s")?;
        assert!(!db.scheme().if_user_table_exists("s")?);
        Ok(())
    }
}
