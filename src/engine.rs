use crate::{Decode, Result, check, invalid, liana_trie::Table, storage::hit};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::ThreadId,
};

mod net8;
pub use net8::{Net8Configuration, Net8Engine};
mod idle;
mod indexer;
mod journal;
pub use indexer::BackgroundNotifier;
pub use journal::{Net8TransactionsJournal, TransactionsJournal};
mod locks;
mod pinned;
mod placement;
pub use placement::VerifiedDiskPlacement;
mod publication;
mod views;
pub(crate) use views::{ChangedTable, PointView, ReadVersion, TableReads};
mod scheme;
pub use scheme::Scheme;
mod resources;
use crate::user_tables::{patterns_intersect, user_table_name_is_ok};
use locks::Reservations;
pub use resources::{ResourcePrefix, ResourceSettings, Resources, ResourcesDisposed};
const LAST: &[u8] = b"@@@@LastFileNumber";
fn require_remote_folder(folder: &Path) -> Result<()> {
    // Both clients use '/' on the wire, including for '\' on Linux.
    // Check Windows roots and parent components before sending a name.
    check(
        folder
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
            && folder.to_str().is_some_and(|s| {
                !s.starts_with('\\')
                    && !s.contains([':', '\0'])
                    && !s.split(['/', '\\']).any(|part| part == "..")
            }),
        "remote storage requires a relative folder",
    )
}
fn schema_key(name: &str) -> Vec<u8> {
    format!("@ut{name}").into_bytes()
}
pub(crate) fn valid(name: &str) -> Result<()> {
    user_table_name_is_ok(name)?;
    // Journal participants must be representable in XML 1.0.
    check(
        !name.chars().any(|c| !journal::xml_char(c)),
        "invalid XML character in table name",
    )
}
#[derive(Debug, Clone)]
pub struct Configuration {
    /// Reject unreserved write-set extensions by default, as in DBreeze .NET.
    /// When false the coordinator waits for the extra tables and detects cycles.
    pub notify_ahead_when_write_table_possible_deadlock: bool,
    /// Continuous IBP for this engine and its on-disk system tables.
    pub backup: Option<crate::backup::Backup>,
    pub remote: Option<crate::remote::Remote>,
    pub text_encryptor: Option<Arc<crate::text_search::WabiStreamCrypto>>,
    pub encrypt_new_text_tables: bool,
    /// Match the .NET CurrentCulture used by WABI and DataAsTree.
    pub text_casing: crate::TextCasing,
    pub text_search_config: crate::text_search::TextSearchConfiguration,
    pub vector_layer_config: VectorLayerConfiguration,
    pub folder: Option<PathBuf>,
    /// Path reported by Scheme for the default memory storage route.
    /// It is metadata only. Memory tables never create or delete files there.
    pub memory_folder_hint: Option<PathBuf>,
    /// Ordered table patterns. None selects memory.
    pub alternative_locations: Vec<(String, Option<PathBuf>)>,
}
impl Default for Configuration {
    fn default() -> Self {
        Self {
            notify_ahead_when_write_table_possible_deadlock: true,
            remote: None,
            backup: None,
            text_encryptor: None,
            encrypt_new_text_tables: false,
            text_casing: Default::default(),
            text_search_config: Default::default(),
            vector_layer_config: Default::default(),
            folder: None,
            memory_folder_hint: None,
            alternative_locations: Vec::new(),
        }
    }
}
/// Backing store selected by the folder and remote transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum StorageMode {
    Disk = 0,
    Memory = 1,
    RemoteInstance = 2,
}
/// Legacy vector-layer setting exposed by DBreeze.Net8. Its HNSW API
/// configures bucket size independently through VectorTableParameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VectorLayerConfiguration {
    pub dense: i32,
}
impl Default for VectorLayerConfiguration {
    fn default() -> Self {
        Self { dense: 1000 }
    }
}
/// Per-engine BM25 settings layered over an existing configuration.
/// Keeping the settings separate preserves both public configuration struct literals.
#[derive(Clone, Debug)]
#[must_use]
pub struct WithBM25<C> {
    config: C,
    sort_buffer_size: usize,
}

impl WithBM25<Configuration> {
    /// Open with the configured BM25 threshold and default read caches.
    pub fn open(self) -> Result<DBreezeEngine> {
        self.open_with_cache(Default::default())
    }

    /// The BM25 threshold is independent of page and node cache capacity.
    pub fn open_with_cache(self, options: crate::CacheOptions) -> Result<DBreezeEngine> {
        DBreezeEngine::initialize_bound(
            self.config,
            options,
            &EngineStatus::pending(),
            None,
            &[],
            pinned::Open::Normal,
            self.sort_buffer_size,
        )
    }
}

impl Configuration {
    /// Set a positive byte threshold for each local BM25 sorting buffer.
    /// Call `.open()?` on the result. The default is 40 MiB.
    pub fn with_bm25_sort_buffer_size(self, bytes: usize) -> WithBM25<Self> {
        WithBM25 {
            config: self,
            sort_buffer_size: bytes,
        }
    }

    /// DBreezeConfiguration() defaults to disk, an empty path and an
    /// inactive backup. Supply a directory before opening a disk engine.
    /// Configuration::default() remains the in-memory Rust default.
    pub fn net8() -> Self {
        Self {
            folder: Some(PathBuf::new()),
            backup: Some(Default::default()),
            ..Self::default()
        }
    }
    /// The reference property retains its path when storage is switched.
    pub fn database_folder(&self) -> &Path {
        self.folder
            .as_deref()
            .or(self.memory_folder_hint.as_deref())
            .unwrap_or(Path::new(""))
    }
    pub fn set_database_folder(&mut self, path: impl Into<PathBuf>) {
        if self.storage() == StorageMode::Memory {
            self.memory_folder_hint = Some(path.into());
        } else {
            self.folder = Some(path.into());
        }
    }
    /// Assigning null to DBreezeConfiguration.Backup creates a fresh instance.
    pub fn set_backup(&mut self, backup: Option<crate::backup::Backup>) {
        self.backup = Some(backup.unwrap_or_default());
    }
    pub fn storage(&self) -> StorageMode {
        if self.remote.is_some() {
            StorageMode::RemoteInstance
        } else if self.folder.is_some() {
            StorageMode::Disk
        } else {
            StorageMode::Memory
        }
    }
    /// Select a mode without retaining an incompatible remote transport.
    /// Set the folder and transport first for RemoteInstance.
    pub fn set_storage(&mut self, mode: StorageMode) -> Result<()> {
        match mode {
            StorageMode::Memory => {
                if self.storage() != StorageMode::Memory
                    && self
                        .alternative_locations
                        .iter()
                        .any(|(_, dir)| dir.as_ref().is_some_and(|d| !d.as_os_str().is_empty()))
                    && !self
                        .backup
                        .as_ref()
                        .map(crate::backup::Backup::enabled)
                        .transpose()?
                        .unwrap_or(false)
                {
                    return Err(crate::utils::FieldError::InvalidOperation.into());
                }
                if self.folder.is_some() {
                    self.memory_folder_hint = self.folder.take();
                }
                self.remote = None;
            }
            StorageMode::Disk => {
                check(
                    !self.database_folder().as_os_str().is_empty(),
                    "disk folder is required",
                )?;
                if self.folder.is_none() {
                    self.folder = self.memory_folder_hint.take();
                }
                self.remote = None;
            }
            StorageMode::RemoteInstance => {
                check(
                    self.remote.is_some() && self.folder.is_some(),
                    "remote folder and transport are required",
                )?;
            }
        }
        Ok(())
    }
}

// The engine mutex can cover a synchronous call into user-supplied storage.
// Observing status must never lock that mutex, even on the calling thread.
#[derive(Default)]
struct Health {
    state: OnceLock<std::sync::Weak<Mutex<State>>>,
    disposed: AtomicBool,
    resources_disposed: AtomicBool,
    failure: OnceLock<&'static str>,
    changed: Condvar,
}
impl Health {
    fn reason(&self, poisoned: impl FnOnce() -> bool) -> &'static str {
        if self.disposed.load(Ordering::Acquire) {
            "DBreezeEngine.Dispose"
        } else if let Some(reason) = self.failure.get() {
            reason
        } else if poisoned() {
            "engine poisoned"
        } else {
            ""
        }
    }
}

/// A non-owning observer. Keeping it alive does not keep database files open.
#[derive(Clone)]
pub struct EngineStatus {
    health: Arc<Health>,
}
impl EngineStatus {
    pub(crate) fn pending() -> Self {
        Self {
            health: Arc::default(),
        }
    }
    pub(crate) fn initialization_failed(&self) {
        let _ = self.health.failure.set("InitDb");
    }
    pub(super) fn begin_disposal(&self) {
        self.health.disposed.store(true, Ordering::Release);
    }
    pub fn disposed(&self) -> bool {
        self.health.disposed.load(Ordering::Acquire)
    }
    pub fn is_operable(&self) -> bool {
        self.db_is_operable_reason().is_empty()
    }
    pub fn db_is_operable_reason(&self) -> &'static str {
        self.health.reason(|| {
            self.health
                .state
                .get()
                .and_then(std::sync::Weak::upgrade)
                .is_some_and(|s| s.is_poisoned())
        })
    }
}
impl DBreezeEngine {
    pub fn status(&self) -> EngineStatus {
        EngineStatus {
            health: self.health.clone(),
        }
    }
    pub fn db_is_operable_reason(&self) -> &'static str {
        self.health.reason(|| self.state.is_poisoned())
    }
}
impl StorageMode {
    pub(crate) fn require_restore_disk(self) -> Result<()> {
        use std::io::{Error, ErrorKind};
        match self {
            Self::Memory => Err(Error::new(
                ErrorKind::Unsupported,
                "RestoreTableFromTheOtherTable is not available for memory storage.",
            )),
            Self::RemoteInstance => Err(Error::other(
                "RestoreTableFromTheOtherTable currently not available in RISR mode",
            )),
            Self::Disk => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockMode {
    Shared = 1,
    Exclusive = 0,
}
pub(crate) struct ActiveSession {
    pub managed_id: i32,
    pub tables: HashMap<String, ActiveTable>,
}

// Registration survives Commit and Rollback until the session closes.
pub(crate) struct ActiveTable {
    write_opened: bool,
}

// Retain the first binding through maintenance, recovery and idle close.
#[derive(Clone)]
struct TableRoute {
    folder: Option<PathBuf>,
    remote: Option<crate::remote::Remote>,
    memory_override: bool,
}
impl TableRoute {
    fn mode(&self) -> StorageMode {
        if self.folder.is_none() {
            StorageMode::Memory
        } else if self.remote.is_some() {
            StorageMode::RemoteInstance
        } else {
            StorageMode::Disk
        }
    }
    fn path(&self, id: u64) -> Option<PathBuf> {
        self.folder.as_ref().map(|dir| dir.join(id.to_string()))
    }
}
pub(crate) struct State {
    pub config: Configuration,
    pub(crate) bm25_sort_buffer_size: usize,
    working_directory: PathBuf,
    memory_only: bool,
    // A disk path could be reinterpreted as a server name by 1.143.
    // Its pre-resolution spelling is only for explicit historical probes.
    replay_folder: Option<PathBuf>,
    cache: Arc<crate::cache::Cache>,
    schema: Table,
    registered: bool,
    require_registered: bool,
    pins: Option<Box<pinned::Pins>>,
    // An internal restore moves its files but leaves the name registered.
    // These numbers are only known to be consumed in this engine lifetime.
    consumed_sources: HashSet<u64>,
    journal: Table,
    journal_number: u64,
    journal_leases: Vec<journal::JournalLease>,
    resources: Table,
    indexer: indexer::Indexer,
    pub(crate) text_queue_replay: HashSet<String>,
    resource_cache: resources::ResourceCache,
    tables: HashMap<String, Arc<Table>>,
    routes: HashMap<String, TableRoute>,
    idle: idle::RemoteIdle,
    preparing: HashSet<String>,
    read_version: ReadVersion,
    pub active: HashMap<ThreadId, ActiveSession>,
    writers: Reservations,
    sessions: Reservations,
    health: Arc<Health>,
    // Drop after the table handles so the last owner flushes backup last.
    shared_net8: Option<net8::Binding>,
}
pub(crate) enum ReplacementRoot {
    Current,
    Previous,
    ReloadOnRollback,
}

impl State {
    pub(crate) fn fail(&mut self, reason: &'static str) {
        self.read_version.invalidate();
        if self.health.failure.set(reason).is_ok() {
            // Includes waiters blocked on other tables and the index worker.
            self.health.changed.notify_all();
        }
    }
    fn failed(&self) -> bool {
        self.health.failure.get().is_some()
    }
    fn ensure_operable(&self) -> Result<()> {
        if let Some(reason) = self.health.failure.get() {
            use crate::exceptions::{DBreezeErrorCode, DBreezeException};
            let cause = std::io::Error::other("Exception of type 'System.Exception' was thrown.");
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                DBreezeException::throw(
                    DBreezeErrorCode::DatabaseUnavailable,
                    reason,
                    Some(Box::new(cause)),
                )?,
            ));
        }
        Ok(())
    }
    pub(crate) fn replace_physical(
        &mut self,
        name: &str,
        source: crate::TableSource<'_>,
        mode: ReplacementRoot,
        release_writes: impl FnOnce(),
    ) -> Result<()> {
        use std::fs;
        // Both internal names are write-reserved by the caller. Readers
        // retain their table registrations until they release the session.
        // Inspect them under State, which also guards opening either file.
        match source {
            crate::TableSource::Table(other) => {
                let owner = std::thread::current().id();
                if self.active.iter().any(|(id, session)| {
                    *id != owner
                        && (session.tables.contains_key(name) || session.tables.contains_key(other))
                }) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "another transaction is using the replacement source or destination",
                    ));
                }
            }
            // An arbitrary path may alias a table known under another name.
            crate::TableSource::File(_) => check(
                self.active.len() == 1,
                "replacement from a file requires one local transaction",
            )?,
        }
        valid(name)?;
        let mut donor_number = None;
        let src = match source {
            crate::TableSource::File(path) => std::path::absolute(path)?,
            crate::TableSource::Table(other) => {
                valid(other)?;
                let route = self.route(other)?;
                route.mode().require_restore_disk()?;
                donor_number = self.file_number(other)?;
                donor_number
                    .filter(|id| !self.consumed_sources.contains(id))
                    .and_then(|id| route.path(id))
                    .ok_or_else(|| {
                        std::io::Error::new(std::io::ErrorKind::NotFound, "no source disk table")
                    })?
            }
        };
        let target = self.route(name)?;
        let donor_ids = donor_number
            .map(|id| self.user_ids(id))
            .transpose()?
            .unwrap_or_default();
        target.mode().require_restore_disk()?;
        let number = match self.file_number(name)? {
            Some(number) => number,
            None => self.next_table_number()?,
        };
        let dst = target
            .path(number)
            .ok_or_else(|| invalid("destination is not on disk"))?;
        crate::storage::check_restore_paths(&src, &dst)?;
        // A missing file and a zero-byte file are both absent donors.
        // Never allow ordinary OpenOrCreate to manufacture a valid root here.
        let source_file = fs::metadata(&src)?;
        if !source_file.is_file() || source_file.len() == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Source table is missing or empty.",
            ));
        }
        check(source_file.len() >= 64, "invalid table source")?;
        let current = matches!(mode, ReplacementRoot::Current);
        let hold = if current {
            let open = match source {
                crate::TableSource::Table(other) => {
                    self.tables.get(other).and_then(|t| t.disk.as_ref())
                }
                crate::TableSource::File(_) => {
                    self.require_external_source(&src)?;
                    None
                }
            };
            if let Some(disk) = open {
                disk.validate_restore()?;
                None
            } else {
                let guard = crate::storage::RestoreSource::open(
                    &src,
                    donor_number.is_some() && self.require_registered,
                    donor_ids,
                )?;
                Some(guard.prepare(
                    donor_number.map(|_| src.as_path()),
                    self.config.backup.as_ref(),
                    &self.cache,
                )?)
            }
        } else {
            None
        };
        // State protects allocation of the predicted number. Reuse the
        // checked route even if another thread changes the shared settings.
        self.read_version.invalidate();
        drop(self.table_at(name, true, Some(target))?);
        drop(hold);
        let write_root = matches!(mode, ReplacementRoot::Previous)
            .then(|| crate::disk_trie::Tree::capture_write_root(&self.tables[name]))
            .transpose()?;
        // A live draft may hold the last exclusive file handle. Keep it
        // intact until source, destination and reservations are validated.
        release_writes();
        if let crate::TableSource::Table(other) = source {
            self.tables.remove(other);
        }
        let incarnation = self.cache.identity()?;
        let destination = &self.tables[name];
        // The writer's restriction belongs to the destination, not the incoming file.
        let append_only = current && destination.overwrite_disabled(&[]);
        if Arc::strong_count(destination) != 1
            || destination
                .disk
                .as_ref()
                .is_none_or(|d| Arc::strong_count(d) != 1)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "destination has live references",
            ));
        }
        let disk = Arc::try_unwrap(self.tables.remove(name).unwrap())
            .ok()
            .and_then(|t| t.disk)
            .and_then(|d| Arc::try_unwrap(d).ok())
            .ok_or_else(|| invalid("destination still in use"))?;
        let replacement = disk
            .replace_data(
                &src,
                donor_number,
                5,
                donor_number
                    .map(|id| self.user_ids(id))
                    .transpose()?
                    .unwrap_or_default(),
            )
            .inspect_err(|_| self.fail("RestoreTableFromTheOtherTable"))?;
        if current
            && replacement.published
            && let Some(number) = donor_number
        {
            self.consumed_sources.insert(number);
        }
        let mut t = Table::from_disk(replacement.disk, &self.cache)
            .inspect_err(|_| self.fail("RestoreTableFromTheOtherTable"))?;
        t.incarnation = incarnation;
        if append_only {
            t.disallow_overwrite(&[]);
        }
        if !replacement.published {
            self.tables.insert(name.to_owned(), Arc::new(t));
            return replacement.result;
        }
        if let Some(pins) = &mut self.pins {
            let ids = pins
                .users
                .get_mut(&number)
                .ok_or_else(|| invalid("missing replacement pin"))?;
            t.disk
                .as_ref()
                .ok_or_else(|| invalid("missing replacement disk"))?
                .capture_ids(ids)
                .inspect_err(|_| self.fail("RestoreTableFromTheOtherTable"))?;
        }
        // A dirty CLR destination reloads the donor root on rollback.
        // The modified nodes are kept in a separate transaction draft.
        let write_root = if matches!(mode, ReplacementRoot::ReloadOnRollback) {
            Some(crate::disk_trie::Tree::capture_write_root(&t)?)
        } else {
            write_root
        };
        if let Some(root) = write_root {
            t.tree
                .as_mut()
                .expect("replacement disk tree")
                .retain_write_root(root);
        }
        self.tables.insert(name.to_owned(), Arc::new(t));
        replacement.result
    }
    fn file_number(&self, name: &str) -> Result<Option<u64>> {
        Self::schema_number(&self.schema, name)
    }
    fn schema_number(schema: &Table, name: &str) -> Result<Option<u64>> {
        let Some(bytes) = schema.get(&schema_key(name))? else {
            return Ok(None);
        };
        Self::decode_number(&bytes).map(Some)
    }
    fn decode_number(bytes: &[u8]) -> Result<u64> {
        check(bytes.len() == 10 && bytes[..2] == [0, 1], "schema version")?;
        u64::decode(&bytes[2..])
    }
    // None means no matching mask. An empty path denotes a MEMORY override.
    fn alternative(
        &self,
        name: &str,
        settings: Option<&Net8Configuration>,
    ) -> Result<Option<PathBuf>> {
        use crate::utils::FieldError;
        if let Some(settings) = settings.filter(|_| !self.registered) {
            let locations = settings
                .alternative_tables_locations
                .as_ref()
                .ok_or(FieldError::ArgumentNull)?;
            for (mask, folder) in locations {
                placement::validate_pattern(mask)?;
                if !patterns_intersect(mask, name) {
                    continue;
                }
                if self.memory_only && !folder.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
                    return Err(FieldError::InvalidOperation.into());
                }
                let path = folder.as_ref().ok_or(FieldError::ArgumentNull)?;
                placement::validate_folder(path)?;
                return Ok(Some(placement::resolve(&self.working_directory, path)?));
            }
            return Ok(None);
        }
        Ok(self
            .config
            .alternative_locations
            .iter()
            .find(|(p, _)| patterns_intersect(p, name))
            .map(|(_, dir)| dir.clone().unwrap_or_default()))
    }
    fn placement(&self, name: &str, settings: Option<&Net8Configuration>) -> Result<TableRoute> {
        if let Some(dir) = self.alternative(name, settings)? {
            let memory_override = dir.as_os_str().is_empty();
            Ok(TableRoute {
                folder: (!memory_override).then_some(dir),
                remote: None,
                memory_override,
            })
        } else {
            // 1.144 binds the primary storage and transport before opening
            // the schema. Public Rust fields cannot intercept raw assignments.
            Ok(TableRoute {
                folder: self.config.folder.clone(),
                remote: self.config.remote.clone(),
                memory_override: false,
            })
        }
    }
    pub(crate) fn bm25_folder(&self, name: &str) -> Result<Option<PathBuf>> {
        let route = self.route(name)?;
        Ok(if route.mode() == StorageMode::Disk {
            route.folder
        } else {
            None
        })
    }
    pub(crate) fn table_mode(&self, name: &str) -> Result<StorageMode> {
        Ok(self.route(name)?.mode())
    }
    fn route(&self, name: &str) -> Result<TableRoute> {
        if let Some(route) = self.routes.get(name) {
            return Ok(route.clone());
        }
        self.new_route(name)
    }
    fn new_route(&self, name: &str) -> Result<TableRoute> {
        let settings = self.net8_settings()?;
        let error = |cause: std::io::Error| {
            use crate::exceptions::{DBreezeErrorCode, DBreezeException};
            DBreezeException::throw(
                DBreezeErrorCode::SchemeGetTableWrite,
                &format!("@ut{name}"),
                Some(Box::new(cause)),
            )
            .map_or_else(|e| e, Into::into)
        };
        self.placement(name, settings.as_deref()).map_err(error)
    }
    // Explicit, isolated recovery of an unmarked legacy journal only.
    // Never consult a replacement transport in the engine's own recovery.
    fn route_with(&self, name: &str, settings: &Net8Configuration) -> Result<TableRoute> {
        if self.registered {
            return self.new_route(name);
        }
        if let Some(dir) = self.alternative(name, Some(settings))? {
            return Ok(TableRoute {
                memory_override: dir.as_os_str().is_empty(),
                folder: (!dir.as_os_str().is_empty()).then_some(dir),
                remote: None,
            });
        }
        let folder = self
            .replay_folder
            .as_deref()
            .unwrap_or_else(|| self.config.database_folder());
        let remote = match settings.storage {
            0 => {
                check(!folder.as_os_str().is_empty(), "disk folder is required")?;
                None
            }
            2 => {
                require_remote_folder(folder)?;
                Some(
                    settings
                        .ri_communicator
                        .clone()
                        .ok_or(crate::utils::FieldError::InvalidOperation)?,
                )
            }
            _ => return Err(crate::utils::FieldError::ArgumentOutOfRange.into()),
        };
        Ok(TableRoute {
            folder: Some(folder.to_owned()),
            remote,
            memory_override: false,
        })
    }
    fn path(&self, name: &str) -> Result<Option<PathBuf>> {
        let Some(id) = self.file_number(name)? else {
            return Ok(None);
        };
        Ok(self.route(name)?.path(id))
    }
    fn recover(&mut self, auxiliary: &placement::Auxiliary) -> Result<()> {
        let bindings = Self::finalize_participants(
            &self.journal,
            &self.schema,
            // The startup snapshot also covers changes during remote callbacks.
            |name| self.placement(name, None),
            Some(self),
            auxiliary,
            self.config.backup.as_ref(),
            &self.cache,
        )?;
        if self.shared_net8.is_some() {
            self.routes.extend(bindings);
        }
        self.clear_journal()
    }
    fn clear_journal(&mut self) -> Result<()> {
        let had_decision = !self.journal.index.is_empty();
        let Some(disk) = &self.journal.disk else {
            return Ok(());
        };
        let links = if self.registered || disk.is_remote() {
            [false; 3]
        } else {
            disk.journal_links()?
        };
        let linked = links.contains(&true);
        if !had_decision {
            if self.registered {
                return self.compact_journal();
            }
            // Normal opening recycles an empty journal left after Commit.
            // Avoid a reset and backup event for an already clean file set.
            if !linked && self.journal.end() == 64 && disk.empty_journal_logs()? {
                return Ok(());
            }
        }
        // Every participant (including the indexing queue) has been checked
        // and finalized. Reset only the private journal, keeping its locked
        // handles until the old decision can no longer be replayed.
        if linked || disk.is_remote() {
            let disk = self
                .journal
                .disk
                .take()
                .and_then(Arc::into_inner)
                .ok_or_else(|| invalid("shared recovery journal"))?;
            let fresh = if let Some(remote) = &self.config.remote {
                let path = self.config.database_folder().join("_DBreezeTranJrnl");
                disk.recreate_remote_journal_net8(&path, remote, self.config.backup.as_ref())?
            } else {
                disk.reset_linked_journal(links)?
            };
            self.journal = Table::from_internal_disk(fresh, &self.cache)?;
            check(
                self.journal.index.is_empty(),
                "recreated journal contains decisions",
            )?;
        } else {
            self.journal.reset_local_journal()?;
        }
        if had_decision {
            hit("journal.removed");
        }
        Ok(())
    }
    fn save_table_definition(
        &mut self,
        number: u64,
        key: Option<Vec<u8>>,
        save_number: bool,
    ) -> Result<()> {
        let mut draft = self.schema.clone();
        if save_number {
            draft.put(LAST.to_vec(), Some(&number.to_be_bytes()))?;
        }
        if let Some(key) = key {
            let mut value = [0; 10];
            value[1] = 1;
            value[2..].copy_from_slice(&number.to_be_bytes());
            draft.put(key, Some(&value))?;
        }
        if let Err(e) = draft.save() {
            self.fail("GetPhysicalPathToTheUserTable");
            return Err(e);
        }
        self.schema = draft;
        Ok(())
    }

    fn next_table_number(&self) -> Result<u64> {
        self.schema
            .get(LAST)?
            .map(|v| u64::decode(&v))
            .transpose()?
            .unwrap_or(10000000)
            .checked_add(1)
            .ok_or_else(|| invalid("table number overflow"))
    }

    fn create_user_table(&mut self, key: Vec<u8>, route: &TableRoute) -> Result<Table> {
        let number = self.next_table_number()?;
        let path = route.path(number);
        if let Some(path) = path.as_deref()
            && route.remote.is_none()
            && (path.try_exists()?
                || path.with_extension("rol").try_exists()?
                || path.with_extension("rhp").try_exists()?)
        {
            // 1.144 consumes a conflicting number without assigning a name.
            // Do not open a single existing file or create its missing peers.
            self.save_table_definition(number, None, true)?;
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "table file collision",
            ));
        }
        // A remote open can have succeeded even if its reply was lost.
        // Archive resets also identify the file solely by its number.
        let reserve = route.remote.is_some()
            || (path.is_some()
                && self
                    .config
                    .backup
                    .as_ref()
                    .map(crate::backup::Backup::enabled)
                    .transpose()?
                    .unwrap_or(false));
        if reserve {
            self.save_table_definition(number, None, true)?;
        }
        let backup = self.config.backup.as_ref();
        let mut pin = Box::<[u8]>::default();
        let table = match (path.as_deref(), route.remote.as_ref()) {
            (None, _) => Table::memory(),
            (Some(path), Some(remote)) => {
                if let Some(b) = backup {
                    b.deleted(path)?;
                }
                Table::open(path, Some(remote), backup, &self.cache)?
            }
            (Some(path), None) => {
                std::fs::create_dir_all(
                    path.parent()
                        .ok_or_else(|| invalid("missing table folder"))?,
                )?;
                hit("scheme.create.before-new-files");
                pin = self.new_pin();
                let disk = crate::storage::Disk::create_local(path, backup, &self.cache, &mut pin)?;
                Table::from_disk(disk, &self.cache)?
            }
        };
        // Publish the name only after the actual root has been read.
        self.save_table_definition(number, Some(key), !reserve)?;
        if !pin.is_empty()
            && let Some(pins) = &mut self.pins
        {
            pins.users.insert(number, pin);
        }
        Ok(table)
    }

    pub fn table(&mut self, name: &str, create: bool) -> Result<Arc<Table>> {
        self.table_at(name, create, None)
    }

    fn table_at(
        &mut self,
        name: &str,
        create: bool,
        target: Option<TableRoute>,
    ) -> Result<Arc<Table>> {
        check(!self.preparing.contains(name), "table is being published")?;
        valid(name)?;
        if let Some(t) = self.tables.get(name) {
            let table = t.clone();
            self.register_use(name, create);
            return Ok(table);
        }
        let key = schema_key(name);
        let exists = self.schema.index.contains_key(&key);
        if !exists {
            if !create {
                return Ok(Arc::new(Table::absent()));
            }
            self.require_index_idle(name)?;
        }
        let route = match target {
            Some(route) => route,
            None => self.route(name)?,
        };
        self.register_use(name, create);
        let mut table = if exists {
            let number = self
                .file_number(name)?
                .ok_or_else(|| invalid("missing table number"))?;
            let consumed = self.consumed_sources.contains(&number);
            if consumed && !create {
                return Ok(Arc::new(Table::absent()));
            }
            match route.path(number) {
                Some(path) if consumed => {
                    // Someone else may already own this number in a shared
                    // folder. Check all three before creating even the first.
                    if path.try_exists()?
                        || path.with_extension("rol").try_exists()?
                        || path.with_extension("rhp").try_exists()?
                    {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::AlreadyExists,
                            "files already exist for a consumed restore source",
                        ));
                    }
                    let mut pin = self.new_pin();
                    let disk = crate::storage::Disk::create_local(
                        &path,
                        self.config.backup.as_ref(),
                        &self.cache,
                        &mut pin,
                    )?;
                    let table = Table::from_disk(disk, &self.cache)?;
                    if let Some(pins) = &mut self.pins {
                        pins.users.insert(number, pin);
                    }
                    self.consumed_sources.remove(&number);
                    table
                }
                Some(path) if self.require_registered => Table::from_disk(
                    crate::storage::Disk::open_registered(
                        &path,
                        self.config.backup.as_ref(),
                        &self.cache,
                        self.user_ids(number)?,
                    )?,
                    &self.cache,
                )?,
                Some(path) => Table::open(
                    &path,
                    route.remote.as_ref(),
                    self.config.backup.as_ref(),
                    &self.cache,
                )?,
                None => Table::memory(),
            }
        } else {
            self.create_user_table(key, &route)?
        };
        if exists
            && self.registered
            && let Some(disk) = &table.disk
        {
            disk.recycle_registered_undo()?;
        }
        table.incarnation = self.cache.identity()?;
        let t = Arc::new(table);
        if self.shared_net8.is_some() {
            self.routes.insert(name.to_owned(), route);
        }
        self.tables.insert(name.to_owned(), t.clone());
        Ok(t)
    }
    fn finish_commit(
        &mut self,
        tables: publication::Tables,
        engine: &DBreezeEngine,
        queue: Option<Table>,
    ) -> Result<()> {
        let number = if tables.len() > 1 || queue.is_some() {
            Some(self.next_journal_number())
        } else {
            None
        };
        let durable = number.filter(|_| {
            self.journal.disk.is_some()
                && (queue.is_some() || tables.values().any(|t| t.table.disk.is_some()))
        });
        if let Some(id) = durable {
            let text = self.decision_payload(&tables, queue.is_some())?;
            hit("journal.before-commit-marker");
            self.write_marker(id, &text)
                .inspect_err(|_| journal::fail(self))?;
        }
        for draft in tables.values().filter(|draft| draft.modified) {
            draft.table.finish().inspect_err(|_| {
                if durable.is_some() {
                    journal::fail(self);
                }
            })?;
            hit("finalized");
        }
        if let Some(queue) = queue {
            self.indexer.finish(queue)?;
            hit("journal.text-queue-finalized");
        }
        if let Some(id) = durable {
            self.remove_marker(id)
                .inspect_err(|_| journal::fail(self))?;
            hit("journal.removed");
        }
        self.install_commit(tables, engine);
        Ok(())
    }

    fn install_commit(&mut self, tables: publication::Tables, engine: &DBreezeEngine) {
        // Only readers of the old version can observe the marker. Install
        // all markers before letting any reader acquire State again.
        for (name, mut draft) in tables {
            if draft.modified {
                Table::publish_slot_moves(&mut draft.table);
            } else {
                let Some(next) = self.tables.get(&name).and_then(|current| {
                    crate::disk_trie::Tree::after_skipped_write(current, &draft.table)
                }) else {
                    continue;
                };
                self.read_version.invalidate();
                draft.table = next;
            }
            if let Some(old) = self.tables.get(&name)
                && Arc::strong_count(old) > 1
            {
                old.successor
                    .get_or_init(|| Box::new(ChangedTable::new(engine, &name)));
            }
            self.tables.insert(name, draft.table);
        }
    }
}
type DraftRegistry = HashMap<String, std::sync::Weak<crate::transactions::Draft>>;

pub struct DBreezeEngine {
    // State may be held across durable I/O. Only take this second mutex
    // after State, or alone. Release it before reading or editing a draft.
    drafts: Arc<Mutex<DraftRegistry>>,
    pub(crate) state: Arc<Mutex<State>>,
    health: Arc<Health>,
    worker: Option<Mutex<Option<std::thread::JoinHandle<()>>>>,
}
impl DBreezeEngine {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if path.to_str().is_some_and(|s| s.trim().is_empty()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                crate::utils::FieldError::Argument,
            ));
        }
        Self::with_config(Configuration {
            folder: Some(path.to_owned()),
            ..Configuration::default()
        })
    }
    pub fn memory() -> Result<Self> {
        Self::with_config(Configuration::default())
    }
    pub fn with_config(config: Configuration) -> Result<Self> {
        Self::with_cache(config, crate::CacheOptions::default())
    }
    /// Open an existing local database registered by DBreeze.Net8 1.144.
    /// Supply the approved absolute directories and ordered rules. Require
    /// the registration, schema and journal at startup, and each existing
    /// disk table's three files on first use. Never retry with ordinary
    /// open after an error. This does not pin Windows file identities.
    pub fn open_registered(config: Configuration) -> Result<Self> {
        placement::validate_registered(&config)?;
        Self::initialize_bound(
            config,
            Default::default(),
            &EngineStatus::pending(),
            None,
            &[],
            pinned::Open::Registered,
            crate::text_bm25::DEFAULT_SORT_BUFFER_SIZE,
        )
    }
    /// Open with engine-wide limits on disk and remote read caches.
    pub fn with_cache(config: Configuration, options: crate::CacheOptions) -> Result<Self> {
        Self::initialize(config, options, &EngineStatus::pending())
    }
    /// Reproduce the .NET text handler and deferred worker for the exact
    /// table names listed here, including tasks already present at open.
    ///
    /// **Use a disposable database.** Mixing synchronous and deferred
    /// *_net8 edits or processing a task twice can erase indexed words.
    /// Ordinary constructors ignore missing markers and coalesce updates.
    pub fn with_text_queue_replay_net8(config: Configuration, tables: &[&str]) -> Result<Self> {
        check(
            !tables.is_empty() && tables.iter().all(|name| !name.is_empty()),
            "text queue replay requires explicit table names",
        )?;
        Self::initialize_bound(
            config,
            Default::default(),
            &EngineStatus::pending(),
            None,
            tables,
            pinned::Open::Normal,
            crate::text_bm25::DEFAULT_SORT_BUFFER_SIZE,
        )
    }
    pub(crate) fn initialize(
        config: Configuration,
        options: crate::CacheOptions,
        status: &EngineStatus,
    ) -> Result<Self> {
        Self::initialize_bound(
            config,
            options,
            status,
            None,
            &[],
            pinned::Open::Normal,
            crate::text_bm25::DEFAULT_SORT_BUFFER_SIZE,
        )
    }
    fn initialize_bound(
        mut config: Configuration,
        options: crate::CacheOptions,
        status: &EngineStatus,
        shared_net8: Option<net8::Binding>,
        text_queue_replay: &[&str],
        opening: pinned::Open<'_>,
        bm25_sort_buffer_size: usize,
    ) -> Result<Self> {
        if bm25_sort_buffer_size == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "BM25 sort buffer size must be positive",
            ));
        }
        let require_registered = !matches!(opening, pinned::Open::Normal);
        let cache = Arc::new(crate::cache::Cache::new(options)?);
        let replay_folder = config
            .folder
            .as_ref()
            .filter(|path| shared_net8.is_some() && config.remote.is_none() && !path.is_absolute())
            .cloned();
        let memory_only = placement::memory_only(&config)?;
        let working_directory =
            placement::capture(&mut config, shared_net8.is_some(), memory_only)?;
        if config.remote.is_some() {
            let folder = config
                .folder
                .as_ref()
                .ok_or_else(|| invalid("remote folder is required"))?;
            require_remote_folder(folder)?;
        } else if !require_registered && let Some(path) = &config.folder {
            // create_dir_all("") succeeds on Rust, which would silently
            // place the system tables in the current working directory.
            let result = if path.as_os_str().is_empty() {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    crate::utils::FieldError::Argument,
                ))
            } else {
                std::fs::create_dir_all(path)
            };
            result
                .map_err(|e| crate::exceptions::DBreezeErrorCode::CreateDatabaseFolder.wrap(e))?;
        }
        let system = if require_registered {
            placement::Mode::Existing
        } else {
            placement::Mode::Normal
        };
        // A registered schema must reject a different routing configuration
        // before any journal, auxiliary file or user table can be opened.
        let mut pins = match opening {
            pinned::Open::Pinned(bytes) => {
                Some(pinned::Pins::preflight(config.database_folder(), bytes)?)
            }
            _ => None,
        };
        let schema = system.open(&config, "_DBreezeSchema", &cache, pins.as_deref())?;
        let registered = placement::bind(&mut config, &schema)?;
        let auxiliary = if require_registered {
            check(registered, "missing registered disk placement")?;
            if let Some(pins) = &mut pins {
                pins.verify_tables(&config, &schema)?;
            }
            let aux = placement::Auxiliary::inspect(config.database_folder())?;
            if let Some(pins) = pins.as_ref()
                && !pins.system(indexer::NAME).is_empty()
            {
                check(
                    aux.queue == placement::Mode::Existing
                        && aux.resources == placement::Mode::Existing
                        && (aux.bm25 == placement::Mode::Existing
                            || pins.system(indexer::BM25_NAME).is_empty()),
                    "missing pinned auxiliary files",
                )?;
            }
            aux
        } else {
            placement::Auxiliary::default()
        };
        if registered && let Some(disk) = &schema.disk {
            disk.recycle_registered_undo()?;
        }
        let journal = system.open(&config, "_DBreezeTranJrnl", &cache, pins.as_deref())?;
        if registered && let Some(disk) = &journal.disk {
            disk.recycle_registered_undo()?;
        }
        let mut s = State {
            bm25_sort_buffer_size,
            schema,
            working_directory,
            memory_only,
            replay_folder,
            registered,
            require_registered,
            pins,
            consumed_sources: HashSet::new(),
            journal,
            journal_number: 0,
            journal_leases: Vec::new(),
            resources: if require_registered {
                Table::default()
            } else {
                resources::open(system.open(&config, "_DBreezeResources", &cache, None)?)?
            },
            indexer: indexer::Indexer::default(),
            text_queue_replay: text_queue_replay
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            resource_cache: Default::default(),
            cache,
            config,
            shared_net8,
            tables: HashMap::new(),
            routes: HashMap::new(),
            idle: Default::default(),
            preparing: HashSet::new(),
            read_version: ReadVersion::default(),
            active: HashMap::new(),
            writers: Reservations::default(),
            sessions: Reservations::default(),
            health: status.health.clone(),
        };
        s.recover(&auxiliary)?;
        // A prepared task may share the document's commit decision. Opening
        // the queue in rollback mode before recovery would lose that task.
        let mut queue = auxiliary.queue;
        s.indexer = indexer::Indexer::open(&s.config, |name| {
            let table = queue.open(&s.config, name, &s.cache, s.pins.as_deref())?;
            queue = system;
            Ok(table)
        })?;
        s.open_bm25_queue(auxiliary.bm25)?;
        if require_registered {
            s.resources = resources::open(auxiliary.resources.open(
                &s.config,
                "_DBreezeResources",
                &s.cache,
                s.pins.as_deref(),
            )?)?;
        }
        let engine = Self {
            drafts: Arc::default(),
            health: s.health.clone(),
            state: Arc::new(Mutex::new(s)),
            worker: Some(Mutex::new(None)),
        };
        engine.resume_text_indexing()?;
        engine
            .health
            .state
            .set(Arc::downgrade(&engine.state))
            .map_err(|_| invalid("status already bound"))?;
        Ok(engine)
    }
    pub(crate) fn drafts(&self) -> MutexGuard<'_, DraftRegistry> {
        self.drafts.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, State>> {
        let s = self.state.lock().map_err(|_| invalid("engine poisoned"))?;
        s.ensure_operable()?;
        Ok(s)
    }
    pub fn is_operable(&self) -> bool {
        self.db_is_operable_reason().is_empty()
    }
    /// Measure currently resident entries without holding the engine lock during the scan.
    pub fn cache_usage(&self) -> Result<crate::CacheUsage> {
        let cache = self.lock()?.cache.clone();
        cache.usage()
    }
    /// Set the shared soft budget for decoded primary write nodes on local
    /// disk (default 16 MiB, minimum 1 MiB). Larger budgets help random loads.
    /// Writers adjust on subsequent mutations. Each active table can keep a
    /// small working set and one full key path. This excludes the append
    /// buffer, draft IDs, old snapshots, pending overwrites and read caches.
    pub fn set_draft_node_budget(&self, bytes: usize) -> Result<()> {
        if bytes < 1 << 20 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "draft node budget below 1 MiB",
            ));
        }
        self.lock()?
            .cache
            .draft_limit
            .store(bytes, Ordering::Relaxed);
        Ok(())
    }
    pub fn scheme(&self) -> Scheme<'_> {
        Scheme::new(self)
    }
    pub fn resources(&self) -> Resources<'_> {
        Resources(self)
    }
}
