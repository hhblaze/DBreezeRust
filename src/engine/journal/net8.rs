//! The .NET public constructor creates a separate journal with its own
//! sequence. The engine's coordinated journal has a different lifetime.
use super::{DecisionKey, Groups, Participant, State, payload};
use crate::{
    DBreezeEngine, DBreezeRemoteEngine, Result, StorageMode, check,
    exceptions::{DBreezeErrorCode, DBreezeException},
    invalid,
    liana_trie::Table,
    utils::FieldError,
};
use std::{
    io,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) fn lock_error<T>(e: std::sync::TryLockError<T>) -> io::Error {
    match e {
        std::sync::TryLockError::WouldBlock => io::ErrorKind::WouldBlock.into(),
        std::sync::TryLockError::Poisoned(_) => invalid("journal participant poisoned"),
    }
}

enum Action<'a> {
    Table(Participant<'a>),
    Callback(Box<dyn Fn() -> Result<()> + Send + Sync + 'a>),
}

// A standalone journal must keep its original transport and folder even
// if the shared configuration changes during a participant callback.
struct JournalLocation {
    path: std::path::PathBuf,
    remote: Option<crate::remote::Remote>,
    backup: Option<crate::backup::Backup>,
    cache: Arc<crate::cache::Cache>,
}

impl JournalLocation {
    fn open(&self) -> Result<Table> {
        Table::open_internal(
            &self.path,
            self.remote.as_ref(),
            self.backup.as_ref(),
            &self.cache,
        )
    }

    fn recreate_remote_net8(
        &self,
        disk: crate::storage::Disk,
        remote: &crate::remote::Remote,
    ) -> Result<Table> {
        let disk = disk.recreate_remote_journal_net8(&self.path, remote, self.backup.as_ref())?;
        let mut empty = Table::from_disk(disk, &self.cache)?;
        check(empty.count() == 0, "new remote journal contains decisions")?;
        empty.tree = None;
        Ok(empty)
    }

    fn recover(
        &self,
        mut table: Table,
        engine: &DBreezeEngine,
        schema: &Table,
        settings: &crate::Net8Configuration,
        mode: OpenMode,
    ) -> Result<Table> {
        // The CLR uses the engine's existing schema but a new StorageLayer
        // per participant. A cached MEMORY route must not hide a disk file.
        let route_for = |name: &str| engine.lock()?.route_with(name, settings);
        if mode == OpenMode::RecoverInOrder {
            // IterateForward follows key order. Deserialize an entire row
            // before acting on its names, including repeated participants.
            // An error in a later row leaves earlier .rhp resets in place.
            for &record in table.index.values() {
                let data = table
                    .value(record)?
                    .ok_or_else(|| invalid("null journal"))?;
                let decision = super::participants(&String::from_utf8_lossy(&data))?;
                check(
                    decision.stores.is_none() && decision.files.is_none() && !decision.queue,
                    "marked decision requires recovery by its owning database",
                )?;
                for name in decision.names {
                    let Some(number) = State::schema_number(schema, &name)? else {
                        continue;
                    };
                    let route = route_for(&name)?;
                    if let Some(path) = route.path(number) {
                        crate::storage::Disk::finalize_in_order_net8(
                            &path,
                            route.remote.as_ref(),
                            self.backup.as_ref(),
                            &self.cache,
                        )?;
                    }
                }
            }
        } else {
            State::finalize_participants(
                &table,
                schema,
                route_for,
                None,
                &Default::default(),
                self.backup.as_ref(),
                &self.cache,
            )?;
        }
        // Only the in-memory view changes before the physical reset. A
        // failed participant must leave the published decision untouched.
        table.index = Arc::default();
        if let Some(remote) = &self.remote {
            return self.recreate_remote_net8(Self::take_disk(table)?, remote);
        }
        self.reset(table)
    }

    fn take_disk(mut table: Table) -> Result<crate::storage::Disk> {
        table
            .disk
            .take()
            .and_then(Arc::into_inner)
            .ok_or_else(|| invalid("standalone journal storage is shared"))
    }

    fn reset(&self, table: Table) -> Result<Table> {
        check(table.index.is_empty(), "journal still has commit decisions")?;
        if let Some(remote) = &self.remote {
            drop(table);
            remote.delete(&self.path)?;
            if let Some(backup) = &self.backup {
                backup.deleted(&self.path)?;
            }
            return self.open();
        }
        // Keep the exclusive file lock through the entire local reset.
        let mut disk = Self::take_disk(table)?;
        disk.recreate_local()?;
        let mut empty = Table::from_disk(disk, &self.cache)?;
        empty.tree = None;
        Ok(empty)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenMode {
    Normal,
    StandaloneReplay,
    RecreateRemote,
    RecoverStandalone,
    RecoverInOrder,
}

enum JournalFile<'a> {
    Standalone {
        // Keep the reservation until the table has closed its remote files.
        table: Box<Table>,
        location: Option<Box<JournalLocation>>,
        _lease: Option<Arc<()>>,
    },
    // Only the explicit 1.143 probe opens additional file handles.
    // The engine owns the physical journal and allocates decision numbers.
    Remote {
        engine: &'a DBreezeEngine,
        _files: Option<Box<[crate::remote::RemoteFile; 3]>>,
    },
}

impl JournalFile<'_> {
    fn record(&mut self, id: u64, group: &[(String, Action<'_>)]) -> Result<DecisionKey> {
        match self {
            Self::Standalone { table, .. } => {
                let text = payload(group.iter().map(|(name, _)| name.as_str()))?;
                table.put(id.to_be_bytes().to_vec(), Some(text.as_bytes()))?;
                table.save()?;
                Ok(DecisionKey::Stored(id))
            }
            Self::Remote { engine, .. } => engine.lock()?.public_decision(None, group),
        }
    }

    fn complete(&mut self, id: u64) -> Result<()> {
        match self {
            Self::Standalone { table, .. } => {
                table.remove(&id.to_be_bytes())?;
                table.save()
            }
            Self::Remote { engine, .. } => engine.lock()?.complete_public(id),
        }
    }

    fn needs_compaction(&self) -> bool {
        matches!(self, Self::Standalone { table, .. } if table.index.is_empty() && table.end() > 10 * 1024 * 1024)
    }

    fn compact(mut self) -> Result<Self> {
        if let Self::Standalone {
            table, location, ..
        } = &mut self
        {
            **table = match location {
                Some(location) => location.reset(std::mem::take(table.as_mut()))?,
                None => Table::default(),
            };
        }
        Ok(self)
    }
}

/// Standalone .NET journal. For normal engine writes use a transaction. For
/// externally prepared local tables use [crate::TransactionsJournal].
///
/// A retry resumes at the first participant that did not return successfully.
/// Each group is closed to registration once its decision has been made.
pub struct Net8TransactionsJournal<'a> {
    number: AtomicU64,
    registry: Groups<Action<'a>>,
    file: Mutex<Option<JournalFile<'a>>>,
}

impl<'a> Net8TransactionsJournal<'a> {
    pub fn new(engine: &'a DBreezeEngine) -> Result<Self> {
        Self::new_net8(Some(engine))
    }

    pub fn new_net8(engine: Option<&'a DBreezeEngine>) -> Result<Self> {
        let engine = engine.ok_or(FieldError::NullReference)?;
        Self::open(engine, OpenMode::Normal)
    }

    /// Exercise the pre-1.144 standalone storage selection on an isolated copy.
    ///
    /// **Disposable databases only.** This uses the current storage setting
    /// with the original folder. It can open or create another journal.
    /// The live remote journal is never reset by this operation.
    pub fn open_standalone_replay_net8(engine: &'a DBreezeEngine) -> Result<Self> {
        Self::open(engine, OpenMode::StandaloneReplay)
    }

    /// Reproduce the .NET 1.143 public constructor's remote journal reset.
    ///
    /// **Disposable, exclusively owned databases only.** Recreating the
    /// empty journal on the original server invalidates the engine's open
    /// table ID. A later multi-table commit can fail and disable the engine.
    /// Use [Self::from_remote] to keep the live journal usable.
    ///
    /// Once the reset starts, a failed delete, reopen, root write or root
    /// reload disables the engine and reports CleanRollbackFiles.
    ///
    /// Does not initialize a lazy engine or erase pending commit decisions.
    pub fn from_remote_replay_net8(engine: &'a mut DBreezeRemoteEngine) -> Result<Self> {
        let db = engine.connected()?;
        db.wait_for_text_indexing()?;
        Self::open(db, OpenMode::RecreateRemote)
    }

    /// Replay .NET constructor recovery after switching a shared configuration
    /// to a separate disk or RemoteInstance database.
    ///
    /// **Only for disposable, exclusively owned copies.** Table numbers come
    /// from the live engine's schema. Unregistered and MEMORY-masked names
    /// are skipped, then the entire decision is erased. A mismatch can lose
    /// committed data. For real recovery open the owning database directly.
    /// A recovery failure disables the engine and preserves the cause.
    pub fn recover_standalone_net8(engine: &'a mut DBreezeEngine) -> Result<Self> {
        engine.wait_for_text_indexing()?;
        Self::open(engine, OpenMode::RecoverStandalone)
    }

    /// Reproduce the CLR constructor's sequential participant recovery after
    /// redirecting a shared configuration to a separate database.
    ///
    /// **Disposable, exclusively owned copies only.** A missing participant
    /// can be replaced by an empty table and the journal erased. An error
    /// in a later decision leaves earlier rollback markers cleared. Use
    /// [Self::recover_standalone_net8] to check all participant roots first.
    /// For production recovery open the database through its own engine.
    pub fn recover_in_order_net8(engine: &'a mut DBreezeEngine) -> Result<Self> {
        engine.wait_for_text_indexing()?;
        Self::open(engine, OpenMode::RecoverInOrder)
    }

    /// Apply [Self::recover_in_order_net8] to a connected remote engine
    /// after switching to a separate server or a local disk directory.
    ///
    /// **Disposable, exclusively owned copies only.** The active transport
    /// cannot be the recovery target. No lazy connection is started.
    pub fn recover_remote_in_order_net8(engine: &'a mut DBreezeRemoteEngine) -> Result<Self> {
        let db = engine.connected()?;
        db.wait_for_text_indexing()?;
        Self::open(db, OpenMode::RecoverInOrder)
    }

    fn open(engine: &'a DBreezeEngine, mode: OpenMode) -> Result<Self> {
        let mut state = engine.lock()?;
        let settings = state.net8_settings()?;
        let original = state.config.storage();
        if mode == OpenMode::Normal
            && settings
                .as_deref()
                .is_some_and(|s| s.storage != original as i32)
        {
            // The CLR rejects this assignment at its Storage setter.
            // The public Rust field can only be checked when it is used.
            return Err(FieldError::InvalidOperation.into());
        }
        let storage = match settings.as_deref().map(|s| s.storage) {
            None => original,
            Some(0) => StorageMode::Disk,
            Some(1) => StorageMode::Memory,
            Some(2) => StorageMode::RemoteInstance,
            _ => return Err(FieldError::ArgumentOutOfRange.into()),
        };
        // Validate identity before resolving paths or contacting any server.
        if mode == OpenMode::Normal && storage == StorageMode::RemoteInstance {
            let selected = match settings.as_deref() {
                Some(config) => config.ri_communicator.as_ref(),
                None => state.config.remote.as_ref(),
            };
            let same = state
                .config
                .remote
                .as_ref()
                .zip(selected)
                .is_some_and(|(active, selected)| Arc::ptr_eq(&active.0, &selected.0));
            if !same {
                return Err(FieldError::InvalidOperation.into());
            }
            return Ok(Self::with_file(JournalFile::Remote {
                engine,
                _files: None,
            }));
        }
        let recovery = if matches!(mode, OpenMode::RecoverStandalone | OpenMode::RecoverInOrder) {
            let config = settings
                .as_deref()
                .filter(|_| storage != StorageMode::Memory)
                .ok_or_else(|| invalid("recovery requires a redirected journal"))?;
            check(
                state.journal.index.is_empty()
                    && state.active.is_empty()
                    && state.preparing.is_empty()
                    && state.tables.values().all(|t| t.disk.is_none()),
                "recovery requires an idle engine without open persistent tables",
            )?;
            // Snapshot before the first transport callback. No engine or
            // configuration lock may span a journal or participant request.
            Some((state.schema.clone(), config.clone()))
        } else {
            None
        };
        let folder = if mode == OpenMode::Normal {
            state.config.database_folder()
        } else {
            state
                .replay_folder
                .as_deref()
                .unwrap_or_else(|| state.config.database_folder())
        };
        let path = folder.join("_DBreezeTranJrnl");
        let backend = if storage == StorageMode::RemoteInstance {
            "RISR"
        } else {
            "FSR"
        };
        let unavailable = |e: io::Error| {
            DBreezeException::throw(
                DBreezeErrorCode::DatabaseUnavailable,
                &format!("{backend} INIT FAILED: {}", path.display()),
                Some(Box::new(e)),
            )
            .map_or_else(|e| e, io::Error::from)
        };
        let file = match storage {
            StorageMode::Memory => JournalFile::Standalone {
                table: Box::default(),
                location: None,
                _lease: None,
            },
            StorageMode::Disk if original == StorageMode::Disk => {
                return Err(unavailable(io::ErrorKind::WouldBlock.into()));
            }
            StorageMode::Disk | StorageMode::RemoteInstance => {
                let remote = if storage == StorageMode::RemoteInstance {
                    let transport = match settings.as_deref() {
                        None => state.config.remote.as_ref(),
                        Some(c) => c.ri_communicator.as_ref(),
                    }
                    .ok_or_else(|| {
                        io::Error::other(concat!(
                            "DBreeze.Storage.RemoteInstance.RemoteInstanceCommander ",
                            "supplied IRemoteInstanceCommunicator is null"
                        ))
                    })?;
                    super::super::require_remote_folder(folder).map_err(unavailable)?;
                    Some(transport.clone())
                } else {
                    // A missing hint must not select the local working directory.
                    if folder.as_os_str().is_empty() {
                        return Err(unavailable(io::ErrorKind::InvalidInput.into()));
                    }
                    None
                };
                drop(settings);
                let original_remote = state
                    .config
                    .remote
                    .as_ref()
                    .zip(remote.as_ref())
                    .is_some_and(|(active, selected)| Arc::ptr_eq(&active.0, &selected.0));
                if original_remote && mode != OpenMode::RecreateRemote {
                    check(recovery.is_none(), "recovery requires a redirected journal")?;
                    // Opening may fail even when the primary ID is valid.
                    // Transport callbacks may inspect this same engine.
                    // Reject recursion during Open, then allow another
                    // independent handle to share the primary writer.
                    let selected = remote.as_ref().expect("original remote");
                    let opening = state.reserve_journal(selected).map_err(unavailable)?;
                    drop(state);
                    let files = selected.files(&path).map_err(unavailable)?;
                    drop(opening);
                    JournalFile::Remote {
                        engine,
                        _files: Some(Box::new(files)),
                    }
                } else {
                    if original_remote {
                        check(
                            state.journal.index.is_empty(),
                            "remote journal still has commit decisions",
                        )?;
                    }
                    let lease = remote
                        .as_ref()
                        .map(|r| state.reserve_journal(r))
                        .transpose()
                        .map_err(unavailable)?;
                    let location = Box::new(JournalLocation {
                        path: path.clone(),
                        remote,
                        cache: state.cache.clone(),
                        backup: state.config.backup.clone(),
                    });
                    // A transport callback may itself inspect the engine or config.
                    drop(state);
                    let recovery_error = |e| {
                        if let Ok(mut state) = engine.lock() {
                            state.fail("TransactionsCoordinator.RestoreNotFinishedTransaction");
                        }
                        DBreezeErrorCode::CleanRollbackFiles.wrap(e)
                    };
                    let replay_remote = location
                        .remote
                        .as_ref()
                        .filter(|_| original_remote || recovery.is_some());
                    let table = if let Some(remote) = replay_remote {
                        let (disk, _) = crate::storage::Disk::open(
                            &path,
                            false,
                            Some(remote),
                            location.backup.as_ref(),
                            &location.cache,
                        )
                        .map_err(unavailable)?;
                        let (root, count) = disk
                            .read_uncached_root()
                            .and_then(|bytes| {
                                crate::disk_trie::Tree::from_root(
                                    &bytes,
                                    disk.len()?,
                                    &location.cache,
                                )
                                .map(|tree| (bytes, tree.count))
                            })
                            .map_err(|e| io::Error::other(format!("LTrie init failed: {e}")))?;
                        if let Some((schema, config)) = recovery {
                            Table::from_internal_root(disk, &root)
                                .and_then(|table| {
                                    location.recover(table, engine, &schema, &config, mode)
                                })
                                .map_err(recovery_error)?
                        } else {
                            check(count == 0, "remote journal still has commit decisions")?;
                            location
                                .recreate_remote_net8(disk, remote)
                                .map_err(recovery_error)?
                        }
                    } else {
                        let table = location.open().map_err(unavailable)?;
                        if let Some((schema, config)) = recovery {
                            location
                                .recover(table, engine, &schema, &config, mode)
                                .map_err(recovery_error)?
                        } else {
                            check(
                                table.index.is_empty(),
                                "standalone journal needs recovery by its owning database",
                            )?;
                            table
                        }
                    };
                    JournalFile::Standalone {
                        table: Box::new(table),
                        location: Some(location),
                        _lease: lease,
                    }
                }
            }
        };
        Ok(Self::with_file(file))
    }

    fn with_file(file: JournalFile<'a>) -> Self {
        Self {
            number: AtomicU64::new(0),
            registry: Groups::default(),
            file: Mutex::new(Some(file)),
        }
    }

    /// Shares the active journal without opening additional server files.
    /// Rejects a replacement transport. Does not trigger lazy initialization.
    pub fn from_remote(engine: &'a DBreezeRemoteEngine) -> Result<Self> {
        Self::new(engine.connected()?)
    }

    fn file(&self) -> Result<MutexGuard<'_, Option<JournalFile<'a>>>> {
        self.file
            .lock()
            .map_err(|_| invalid("journal storage poisoned"))
    }

    pub fn get_transaction_number(&self) -> u64 {
        self.number.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    /// Capture the current name. Release any participant lock before calling.
    pub fn add_table_for_transaction(&self, id: u64, table: Option<Participant<'a>>) -> Result<()> {
        let table = table.ok_or(FieldError::NullReference)?;
        let name = table
            .try_lock()
            .map_err(lock_error)?
            .table_name_net8()
            .ok_or(FieldError::ArgumentNull)?
            .to_owned();
        self.registry.add(id, name, Action::Table(table))
    }

    /// Register a thread-safe callback without an exclusive participant lock.
    pub fn add_callback(
        &self,
        id: u64,
        name: String,
        finish: impl Fn() -> Result<()> + Send + Sync + 'a,
    ) -> Result<()> {
        self.registry
            .add(id, name, Action::Callback(Box::new(finish)))
    }

    pub fn remove_transaction_from_dictionary(&self, id: u64) -> Result<()> {
        self.registry.cancel(id)
    }

    pub fn finish_transaction(&self, id: u64) -> Result<()> {
        let mut large = false;
        self.registry.finish(
            id,
            |group| {
                for (_, action) in group {
                    if let Action::Table(table) = action {
                        table
                            .try_lock()
                            .map_err(lock_error)?
                            .validate_commit_finish()?;
                    }
                }
                self.file()?
                    .as_mut()
                    .ok_or(FieldError::NullReference)?
                    .record(id, group)
            },
            |action| match action {
                Action::Table(table) => table.try_lock().map_err(lock_error)?.itr_commit_finished(),
                Action::Callback(finish) => finish(),
            },
            |key| {
                let mut slot = self.file()?;
                let file = slot.as_mut().ok_or(FieldError::NullReference)?;
                file.complete(key)?;
                large = file.needs_compaction();
                Ok(())
            },
        )?;
        if large {
            let mut slot = self.file()?;
            // Only physical markers prevent compaction. A registered
            // callback without a decision owns no journal bytes yet.
            if slot.as_ref().is_some_and(JournalFile::needs_compaction) {
                let file = slot.take().expect("open standalone journal");
                *slot = Some(file.compact()?);
            }
        }
        Ok(())
    }

    /// Repeated calls are allowed. The counter remains accessible.
    /// Registration after disposal returns ObjectDisposedException.
    pub fn dispose(&self) -> Result<()> {
        self.registry.dispose()?;
        let file = self.file()?.take();
        drop(file);
        Ok(())
    }
}
