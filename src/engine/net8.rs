//! Explicit DBreezeConfiguration values before the engine selects a storage route.
use super::{Configuration, DBreezeEngine, EngineStatus, StorageMode, VectorLayerConfiguration};
use crate::{
    Result,
    backup::Backup,
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
    remote::Remote,
    text_search::Net8TextSearchConfiguration,
    utils::FieldError,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, RwLock},
};

/// Configuration with the nullable CLR fields and the signed storage discriminator.
/// Alternative locations are in dictionary enumeration order. An empty path
/// means MEMORY. Null entries and whitespace-only paths fail startup.
/// with_config_net8 takes a snapshot. with_shared_config_net8 and
/// DBreezeRemoteEngine::new_net8 keep the initial storage, folder and transport.
/// Changing the remote transport blocks new transactions until it is restored.
#[derive(Clone, Debug)]
pub struct Net8Configuration {
    pub dbreeze_data_folder_name: Option<PathBuf>,
    pub storage: i32,
    pub alternative_tables_locations: Option<Vec<(String, Option<PathBuf>)>>,
    pub ri_communicator: Option<Remote>,
    pub text_search_config: Option<Net8TextSearchConfiguration>,
    pub vector_layer_config: Option<VectorLayerConfiguration>,
    pub notify_ahead_when_write_table_possible_deadlock: bool,
    pub backup: Backup,
}
impl Default for Net8Configuration {
    fn default() -> Self {
        Self {
            dbreeze_data_folder_name: Some(PathBuf::new()),
            storage: StorageMode::Disk as i32,
            alternative_tables_locations: Some(Vec::new()),
            ri_communicator: None,
            text_search_config: Some(Default::default()),
            vector_layer_config: Some(Default::default()),
            notify_ahead_when_write_table_possible_deadlock: true,
            backup: Default::default(),
        }
    }
}

impl Net8Configuration {
    pub(crate) fn read_shared(
        config: &RwLock<Self>,
    ) -> Result<std::sync::RwLockReadGuard<'_, Self>> {
        config.try_read().map_err(|e| match e {
            std::sync::TryLockError::WouldBlock => std::io::ErrorKind::WouldBlock.into(),
            std::sync::TryLockError::Poisoned(_) => crate::invalid("configuration poisoned"),
        })
    }
}
// Net8Configuration is publicly constructible with struct literals. Keep
// lifetime bookkeeping outside it, keyed by the shared object's identity.
// The Arc stays alive through removal, so its address cannot be recycled.
struct Owners {
    count: usize,
    storage: i32,
    folder: Option<PathBuf>,
    active_backup: bool,
}
static OWNERS: LazyLock<Mutex<HashMap<usize, Owners>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct Binding {
    shared: Arc<RwLock<Net8Configuration>>,
    backup: Backup,
}

impl Binding {
    fn attach(
        shared: Arc<RwLock<Net8Configuration>>,
        snapshot: &Net8Configuration,
    ) -> Result<Self> {
        let id = Arc::as_ptr(&shared) as usize;
        let active_backup = snapshot.backup.enabled()?;
        let mut owners = OWNERS.lock().unwrap_or_else(|e| e.into_inner());
        match owners.entry(id) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(Owners {
                    count: 1,
                    storage: snapshot.storage,
                    folder: snapshot.dbreeze_data_folder_name.clone(),
                    active_backup,
                });
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                let entry = slot.get_mut();
                if entry.count == 0
                    || entry.active_backup
                    || active_backup
                    || entry.storage != snapshot.storage
                    || entry.folder.as_ref().map(|p| p.as_os_str())
                        != snapshot
                            .dbreeze_data_folder_name
                            .as_ref()
                            .map(|p| p.as_os_str())
                {
                    return Err(FieldError::InvalidOperation.into());
                }
                entry.count += 1;
            }
        }
        Ok(Self {
            shared,
            backup: snapshot.backup.clone(),
        })
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        let id = Arc::as_ptr(&self.shared) as usize;
        {
            let mut owners = OWNERS.lock().unwrap_or_else(|e| e.into_inner());
            let entry = owners.get_mut(&id).expect("attached configuration");
            entry.count -= 1;
            if entry.count != 0 {
                return;
            }
        }
        // Zero marks a closing owner. Never hold the registry lock across IO.
        let _ = self.backup.dispose();
        OWNERS.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }
}

impl super::State {
    pub(crate) fn net8_settings(
        &self,
    ) -> Result<Option<std::sync::RwLockReadGuard<'_, Net8Configuration>>> {
        self.shared_net8
            .as_ref()
            .map(|binding| Net8Configuration::read_shared(&binding.shared))
            .transpose()
    }
}

fn init_error(cause: std::io::Error) -> std::io::Error {
    if DBreezeException::from_io(&cause).is_some() {
        return cause;
    }
    DBreezeException::throw(Code::DatabaseNotOperable, "InitDb", Some(Box::new(cause)))
        .map_or_else(|e| e, Into::into)
}

impl Net8Configuration {
    pub fn set_backup(&mut self, backup: Option<Backup>) {
        self.backup = backup.unwrap_or_default();
    }

    fn snapshot(&self, lazy: bool) -> Result<Configuration> {
        let mut settings = Configuration {
            notify_ahead_when_write_table_possible_deadlock: self
                .notify_ahead_when_write_table_possible_deadlock,
            backup: Some(self.backup.clone()),
            text_search_config: self.text_search_config.clone().unwrap_or_default().into(),
            vector_layer_config: self.vector_layer_config.unwrap_or_default(),
            ..Default::default()
        };
        let locations = self
            .alternative_tables_locations
            .as_ref()
            .ok_or(FieldError::ArgumentNull)?;
        let memory_only = self.storage == StorageMode::Memory as i32 && !self.backup.enabled()?;
        for (mask, folder) in locations {
            super::placement::validate_pattern(mask)?;
            let path = folder.as_ref().ok_or(FieldError::ArgumentNull)?;
            super::placement::validate_folder(path)?;
            if memory_only && !path.as_os_str().is_empty() {
                return Err(FieldError::InvalidOperation.into());
            }
            settings.alternative_locations.push((
                mask.clone(),
                (!path.as_os_str().is_empty()).then(|| path.clone()),
            ));
        }
        let path = self.dbreeze_data_folder_name.clone();
        match self.storage {
            0 => {
                let bad = |error: FieldError| Code::CreateDatabaseFolder.wrap(error.into());
                let path = path.ok_or_else(|| bad(FieldError::ArgumentNull))?;
                if path
                    .to_str()
                    .is_some_and(|s| s.trim_matches(' ').is_empty())
                {
                    return Err(bad(FieldError::Argument));
                }
                settings.folder = Some(path);
            }
            1 => {
                settings.memory_folder_hint =
                    Some(path.ok_or_else(|| init_error(FieldError::ArgumentNull.into()))?)
            }
            2 if !lazy => return Err(FieldError::InvalidOperation.into()),
            2 => {
                settings.folder =
                    Some(path.ok_or_else(|| init_error(FieldError::ArgumentNull.into()))?);
                settings.remote = Some(
                    self.ri_communicator
                        .clone()
                        .ok_or_else(|| init_error(FieldError::NullReference.into()))?,
                );
            }
            _ => return Err(init_error(FieldError::Argument.into())),
        }
        Ok(settings)
    }

    /// Open a snapshot with a custom BM25 sort threshold in bytes.
    pub fn with_bm25_sort_buffer_size(self, bytes: usize) -> super::WithBM25<Self> {
        super::WithBM25 {
            config: self,
            sort_buffer_size: bytes,
        }
    }

    pub(crate) fn initialize(
        &self,
        lazy: bool,
        status: &EngineStatus,
        shared: Option<Arc<RwLock<Self>>>,
    ) -> Result<DBreezeEngine> {
        self.initialize_with_bm25(
            lazy,
            status,
            shared,
            crate::text_bm25::DEFAULT_SORT_BUFFER_SIZE,
        )
    }
    fn initialize_with_bm25(
        &self,
        lazy: bool,
        status: &EngineStatus,
        shared: Option<Arc<RwLock<Self>>>,
        bm25_sort_buffer_size: usize,
    ) -> Result<DBreezeEngine> {
        let mut settings = self.snapshot(lazy)?;
        // Keep a null reference distinct from the ordinary text defaults.
        // A shared binding must not pin a previously selected encryptor.
        let binding = shared
            .or_else(|| {
                self.text_search_config
                    .is_none()
                    .then(|| Arc::new(RwLock::new(self.clone())))
            })
            .map(|shared| Binding::attach(shared, self))
            .transpose()?;
        if binding.is_some() {
            settings.text_search_config = Default::default();
        }
        let engine = DBreezeEngine::initialize_bound(
            settings,
            Default::default(),
            status,
            binding,
            &[],
            super::pinned::Open::Normal,
            bm25_sort_buffer_size,
        )
        .map_err(init_error)?;
        engine.resources_net8()?;
        Ok(engine)
    }
}

impl super::WithBM25<Net8Configuration> {
    /// Open using the CLR configuration snapshot and the selected threshold.
    pub fn open(self) -> Result<DBreezeEngine> {
        self.config.initialize_with_bm25(
            false,
            &EngineStatus::pending(),
            None,
            self.sort_buffer_size,
        )
    }
}

impl DBreezeEngine {
    /// String constructor, including the CLR null and whitespace checks.
    pub fn open_net8(path: Option<&Path>) -> Result<Self> {
        let path = path.ok_or(FieldError::Argument)?;
        if path.to_str().is_some_and(|s| s.trim().is_empty()) {
            return Err(FieldError::Argument.into());
        }
        Self::with_config_net8(Some(&Net8Configuration {
            dbreeze_data_folder_name: Some(path.to_owned()),
            ..Default::default()
        }))
    }
    /// RemoteInstance must be initialized via DBreezeRemoteEngine::new_net8.
    pub fn with_config_net8(config: Option<&Net8Configuration>) -> Result<Self> {
        config
            .ok_or(FieldError::ArgumentNull)?
            .initialize(false, &EngineStatus::pending(), None)
    }
    /// Keep a shared CLR configuration for placement and text operations. Release the
    /// configuration write guard before accessing the engine. A conflicting
    /// writer yields WouldBlock instead of waiting while storage is locked.
    pub fn with_shared_config_net8(config: Option<Arc<RwLock<Net8Configuration>>>) -> Result<Self> {
        let config = config.ok_or(FieldError::ArgumentNull)?;
        let snapshot = Net8Configuration::read_shared(&config)?.clone();
        snapshot.initialize(false, &EngineStatus::pending(), Some(config))
    }
}

/// An owning engine with a replaceable DBreezeResources field. A replacement
/// borrows its owner so it cannot outlive the source database. Assignment
/// never closes the previous table. Drop closes the current binding.
pub struct Net8Engine<'a> {
    engine: DBreezeEngine,
    binding: ResourceBinding<'a>,
}
enum ResourceBinding<'a> {
    Original,
    Assigned(Option<super::Resources<'a>>),
}

impl DBreezeEngine {
    /// Move into the CLR field interface and enable CLR resource caching.
    pub fn into_net8_engine<'a>(self) -> Result<Net8Engine<'a>> {
        self.resources_net8()?;
        Ok(Net8Engine {
            engine: self,
            binding: ResourceBinding::Original,
        })
    }
}
impl<'a> Net8Engine<'a> {
    /// Access the engine's own table even when the field is null or redirected.
    pub fn original_resources(&self) -> super::Resources<'_> {
        self.engine.resources()
    }
    pub fn resources(&self) -> Option<super::Resources<'_>> {
        match &self.binding {
            ResourceBinding::Original => Some(self.original_resources()),
            ResourceBinding::Assigned(resources) => {
                resources.as_ref().map(|r| super::Resources(r.0))
            }
        }
    }
    pub fn set_resources(&mut self, resources: Option<super::Resources<'a>>) {
        self.binding = ResourceBinding::Assigned(resources);
    }
    pub fn restore_resources(&mut self) {
        self.binding = ResourceBinding::Original;
    }
    fn close_binding(&mut self) -> Result<()> {
        if let ResourceBinding::Assigned(Some(resources)) =
            std::mem::replace(&mut self.binding, ResourceBinding::Original)
        {
            resources.dispose()?;
        }
        Ok(())
    }
    /// Close an assigned table, propagating errors, then release the engine.
    pub fn dispose(mut self) -> Result<()> {
        self.close_binding()
    }
}
impl std::ops::Deref for Net8Engine<'_> {
    type Target = DBreezeEngine;
    fn deref(&self) -> &Self::Target {
        &self.engine
    }
}
impl Drop for Net8Engine<'_> {
    fn drop(&mut self) {
        let _ = self.close_binding();
    }
}
