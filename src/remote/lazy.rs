use crate::{
    Configuration, DBreezeEngine, EngineStatus, LockMode, Net8Configuration, Result, Scheme,
    Transaction,
};
use std::{
    io,
    sync::{Arc, OnceLock, RwLock},
};

enum Pending {
    Native(Box<Configuration>),
    Net8(Arc<RwLock<Net8Configuration>>),
}

/// Lazily construct the engine on first access. Concurrent callers share
/// the result, including a failure. Create a new instance to retry.
pub struct DBreezeRemoteEngine {
    config: Pending,
    result: OnceLock<std::result::Result<DBreezeEngine, Arc<io::Error>>>,
    status: EngineStatus,
}
impl DBreezeRemoteEngine {
    pub fn new(mut config: Configuration) -> Self {
        if config.remote.is_some() && config.folder.is_none() {
            config.folder = Some(Default::default());
        }
        Self {
            config: Pending::Native(Box::new(config)),
            result: OnceLock::new(),
            status: EngineStatus::pending(),
        }
    }
    /// Retain the supplied configuration until the first operation initializes
    /// the engine. The transport is bound then. A replacement blocks new
    /// transactions until the original is restored. Release the configuration
    /// write guard before calling the engine.
    pub fn new_net8(config: Option<Arc<RwLock<Net8Configuration>>>) -> Result<Self> {
        Ok(Self {
            config: Pending::Net8(config.ok_or(crate::utils::FieldError::ArgumentNull)?),
            result: OnceLock::new(),
            status: EngineStatus::pending(),
        })
    }

    /// Observing status never opens a table or contacts the server.
    pub fn status(&self) -> EngineStatus {
        self.status.clone()
    }
    pub fn is_operable(&self) -> bool {
        self.status.is_operable()
    }
    pub fn db_is_operable_reason(&self) -> &'static str {
        self.status.db_is_operable_reason()
    }
    pub(crate) fn connected(&self) -> Result<&DBreezeEngine> {
        self.result
            .get()
            .ok_or(crate::utils::FieldError::ArgumentNull)?
            .as_ref()
            .map_err(|e| io::Error::new(e.kind(), e.clone()))
    }
    pub fn engine(&self) -> Result<&DBreezeEngine> {
        if self.result.get().is_none() {
            // A writer holding the shared config is a transient conflict,
            // not an engine failure. Drop the guard before transport callbacks.
            let cache_error = |e| {
                self.status.initialization_failed();
                Arc::new(e)
            };
            match &self.config {
                Pending::Native(config) => {
                    let _ = self.result.get_or_init(|| {
                        DBreezeEngine::initialize(
                            config.as_ref().clone(),
                            Default::default(),
                            &self.status,
                        )
                        .map_err(cache_error)
                    });
                }
                Pending::Net8(config) => {
                    let snapshot = Net8Configuration::read_shared(config)?.clone();
                    let _ = self.result.get_or_init(|| {
                        snapshot
                            .initialize(true, &self.status, Some(config.clone()))
                            .map_err(cache_error)
                    });
                }
            }
        }
        self.connected()
    }
    pub fn scheme(&self) -> Result<Scheme<'_>> {
        Ok(self.engine()?.scheme())
    }
    pub fn get_transaction(&self) -> Result<Transaction<'_>> {
        self.engine()?.get_transaction()
    }
    pub fn get_transaction_with_lock_net8(
        &self,
        mode: i32,
        names: Option<&[Option<&str>]>,
    ) -> Result<Transaction<'_>> {
        self.engine()?.get_transaction_with_lock_net8(mode, names)
    }
    pub fn get_transaction_with_lock(
        &self,
        mode: LockMode,
        names: &[&str],
    ) -> Result<Transaction<'_>> {
        self.engine()?.get_transaction_with_lock(mode, names)
    }
}
impl Drop for DBreezeRemoteEngine {
    fn drop(&mut self) {
        self.status.begin_disposal();
    }
}
