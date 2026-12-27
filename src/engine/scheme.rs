//! Public schema metadata and maintenance of user tables.
use super::{DBreezeEngine, State, schema_key, valid};
use crate::{
    Result, check,
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
    invalid,
    utils::FieldError,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, MutexGuard},
    thread,
};

/// A borrowed view from `engine.scheme()` or an independently opened
/// schema from [Scheme::new_net8]. Disposing a view only releases that view.
pub struct Scheme<'a>(Target<'a>);

enum Target<'a> {
    Shared(&'a DBreezeEngine),
    Independent(Box<DBreezeEngine>),
    Disposed,
}

impl State {
    // Resolve both unbound names against one version of the rules.
    // After waiting for a source, recheck both placements and both users.
    fn rename_route(&self, old: &str, new: &str) -> Result<super::TableRoute> {
        let settings = self.net8_settings()?;
        let resolve = |name: &str| match self.routes.get(name) {
            Some(route) => Ok(route.clone()),
            None => self.placement(name, settings.as_deref()),
        };
        let source = resolve(old)?;
        let target = resolve(new)?;
        check(
            source.remote.is_some() == target.remote.is_some()
                && same_location(source.folder.as_deref(), target.folder.as_deref())?,
            "different storage locations",
        )?;
        Ok(target)
    }

    // A numeric path may designate this database's own table even after
    // an idle close. Using it as an external file bypasses the reservation,
    // donor detachment and consumed-number rules. Do not open user tables.
    pub(super) fn require_external_source(&self, source: &Path) -> Result<()> {
        let Some(file) = source.file_name().and_then(|s| s.to_str()) else {
            return Ok(());
        };
        let stem = match file.rsplit_once('.') {
            Some((stem, ext))
                if ext.eq_ignore_ascii_case("rol") || ext.eq_ignore_ascii_case("rhp") =>
            {
                stem
            }
            _ => file,
        };
        let Ok(number) = stem.parse::<u64>() else {
            return Ok(());
        };
        if !stem.as_bytes()[0].is_ascii_digit() || stem.starts_with('0') {
            return Ok(());
        }
        let parent = source
            .parent()
            .ok_or_else(|| invalid("missing source directory"))?;
        let prefix = b"@ut";
        for (key, &record) in self.schema.index.range(prefix.to_vec()..) {
            if !key.starts_with(prefix) {
                break;
            }
            let bytes = self
                .schema
                .value(record)?
                .ok_or_else(|| invalid("missing schema entry"))?;
            check(bytes.len() == 10 && bytes[..2] == [0, 1], "schema version")?;
            if crate::storage::pointer(&bytes[2..]) != number {
                continue;
            }
            let name = std::str::from_utf8(&key[3..]).map_err(|_| invalid("invalid table name"))?;
            let route = self.route(name)?;
            if route.remote.is_none()
                && let Some(folder) = route.folder
                && crate::storage::same_folder(parent, &folder)?
            {
                return Err(FieldError::Argument.into());
            }
            break;
        }
        Ok(())
    }

    // Reservations protect writers, whereas maintenance must also respect
    // readers. A transaction keeps this usage through commit and rollback.
    pub(crate) fn register_use(&mut self, name: &str, write: bool) {
        self.idle.cancel(name);
        if let Some(session) = self.active.get_mut(&thread::current().id()) {
            if let Some(entry) = session.tables.get_mut(name) {
                entry.write_opened |= write;
            } else {
                session.tables.insert(
                    name.to_owned(),
                    super::ActiveTable {
                        write_opened: write,
                    },
                );
            }
        }
    }

    // Called with the table reserved and the owner's draft released.
    // Keep the file lock during ordinary local recreation. A registered
    // Windows database needs fresh file IDs to invalidate prior approvals.
    pub(crate) fn recreate_table(&mut self, name: &str) -> Result<Arc<super::Table>> {
        let route = self.route(name)?;
        let number = self.file_number(name)?;
        let path = number.and_then(|id| route.path(id));
        self.read_version.invalidate();
        let incarnation = self.cache.identity()?;
        let append_only = self
            .tables
            .get(name)
            .is_some_and(|t| t.overwrite_disabled(&[]));
        let mut next = if let Some(path) = path {
            let current = self
                .tables
                .get(name)
                .ok_or_else(|| invalid("table not open"))?;
            let disk = current
                .disk
                .as_ref()
                .ok_or_else(|| invalid("missing disk"))?;
            if Arc::strong_count(current) != 1 || Arc::strong_count(disk) != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "table has live readers",
                ));
            }
            (|| -> Result<super::Table> {
                let table = Arc::try_unwrap(self.tables.remove(name).unwrap())
                    .map_err(|_| invalid("table in use"))?;
                let mut disk =
                    Arc::try_unwrap(table.disk.unwrap()).map_err(|_| invalid("disk in use"))?;
                if let Some(remote) = &route.remote {
                    drop(disk);
                    remote.delete(&path)?;
                    if let Some(backup) = &self.config.backup {
                        backup.deleted(&path)?;
                    }
                    super::Table::open(
                        &path,
                        Some(remote),
                        self.config.backup.as_ref(),
                        &self.cache,
                    )
                } else if cfg!(windows) && self.registered {
                    let id = number.ok_or_else(|| invalid("missing table number"))?;
                    self.check_pinned(id, &route)?;
                    let mut pin = self.new_pin();
                    // This is the explicitly destructive RemoveAllKeys(true)
                    // operation. A late conflicting file must never be adopted.
                    drop(disk);
                    for member in [
                        path.clone(),
                        path.with_extension("rol"),
                        path.with_extension("rhp"),
                    ] {
                        std::fs::remove_file(member)?;
                    }
                    let disk = crate::storage::Disk::create_local(
                        &path,
                        self.config.backup.as_ref(),
                        &self.cache,
                        &mut pin,
                    )?;
                    if let Some(pins) = &mut self.pins {
                        pins.users.insert(id, pin);
                    }
                    super::Table::from_disk(disk, &self.cache)
                } else {
                    disk.recreate_local()?;
                    super::Table::from_disk(disk, &self.cache)
                }
            })()
            .inspect_err(|_| self.fail("RemoveAllKeys with file recreation"))?
        } else {
            super::Table::memory()
        };
        next.incarnation = incarnation;
        if append_only {
            next.disallow_overwrite(&[]);
        }
        let next = Arc::new(next);
        self.tables.insert(name.to_owned(), next.clone());
        Ok(next)
    }

    fn close_remote_for_schema_change(&mut self, name: &str) -> Result<()> {
        if self
            .tables
            .get(name)
            .and_then(|t| t.disk.as_ref())
            .is_some_and(|d| d.is_remote())
        {
            let disk = self.take_remote_for_close(name)?;
            self.idle.cancel(name);
            // A failed Close evicts the stale handle but leaves the schema
            // unchanged. The next operation must obtain a fresh opening.
            disk.close_remote()?;
        }
        Ok(())
    }

    fn retire_table(&mut self, route: &super::TableRoute, number: u64) -> Result<()> {
        if let Some(pins) = &mut self.pins {
            pins.users.remove(&number);
        }
        let consumed = self.consumed_sources.remove(&number);
        // Only a physical route can reach this function. Do not interpret
        // MEMORY or the numeric display path of a memory table as a file.
        let Some(p) = route.path(number) else {
            return Ok(());
        };
        // RemoteInstance v1 retains the server files. Command 3 would
        // invalidate other clients' openings. Backup still retires this ID.
        if !consumed && route.remote.is_none() {
            for file in [p.with_extension("rol"), p.with_extension("rhp"), p.clone()] {
                match std::fs::remove_file(file) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    result => result?,
                }
            }
        }
        if let Some(backup) = &self.config.backup {
            backup.deleted(&p)?;
        }
        Ok(())
    }
}

fn same_location(left: Option<&Path>, right: Option<&Path>) -> Result<bool> {
    if left == right {
        return Ok(true);
    }
    let (Some(a), Some(b)) = (left, right) else {
        return Ok(false);
    };
    let a = std::path::absolute(a)?;
    let b = std::path::absolute(b)?;
    #[cfg(windows)]
    if let (Some(a), Some(b)) = (a.to_str(), b.to_str()) {
        return Ok(crate::casing::ordinal_ignore_case(a, b));
    }
    Ok(a == b)
}

fn schema_name(units: Option<&[u16]>) -> Result<String> {
    String::from_utf16(units.unwrap_or_default())
        .map_err(|_| crate::user_tables::TableNameEncodingError.into())
}

fn maintenance_error(code: Code, name: &str, cause: io::Error) -> io::Error {
    let kind = cause.kind();
    match DBreezeException::throw(code, name, Some(Box::new(cause))) {
        Ok(error) => io::Error::new(kind, error),
        Err(error) => error,
    }
}

impl<'a> Scheme<'a> {
    pub fn new(engine: &'a DBreezeEngine) -> Self {
        Self(Target::Shared(engine))
    }
    /// The public CLR constructor opens another schema. Its memory tables
    /// start empty, and a live local schema already holds an exclusive lock.
    /// Use [DBreezeEngine::scheme] to access the original engine's tables.
    pub fn new_net8(engine: Option<&DBreezeEngine>) -> Result<Self> {
        let config = engine
            .ok_or(FieldError::NullReference)?
            .lock()?
            .config
            .clone();
        let independent = Box::new(DBreezeEngine::memory()?);
        {
            // Only the schema is opened. Reopening the entire engine here
            // would touch the journal, resources and background workers.
            let mut state = independent.lock()?;
            if let Some(folder) = &config.folder {
                let path = folder.join("_DBreezeSchema");
                state.schema = super::Table::open_internal(
                    &path,
                    config.remote.as_ref(),
                    config.backup.as_ref(),
                    &state.cache,
                )
                .map_err(|cause| {
                    maintenance_error(
                        Code::DatabaseUnavailable,
                        &format!("FSR INIT FAILED: {}", path.display()),
                        cause,
                    )
                })?;
            }
            state.config = config;
        }
        Ok(Self(Target::Independent(independent)))
    }
    /// Release an independently opened schema, or detach this borrowed
    /// handle. Access through other handles is unaffected.
    pub fn dispose(&mut self) {
        self.0 = Target::Disposed;
    }
    fn engine(&self) -> Result<&DBreezeEngine> {
        match &self.0 {
            Target::Shared(engine) => Ok(engine),
            Target::Independent(engine) => Ok(engine),
            Target::Disposed => Err(FieldError::NullReference.into()),
        }
    }

    /// CLR null has the same schema key as an empty name. Reject unpaired
    /// surrogates before accessing a potentially unrelated U+FFFD key.
    pub fn if_user_table_exists_net8(&self, name: Option<&[u16]>) -> Result<bool> {
        self.if_user_table_exists(&schema_name(name)?)
    }
    pub fn get_user_table_names_starting_with_net8(
        &self,
        prefix: Option<&[u16]>,
    ) -> Result<Vec<String>> {
        self.get_user_table_names_starting_with(&schema_name(prefix)?)
    }
    /// A missing table returns an empty path, matching String.Empty.
    pub fn get_table_path_from_table_name_net8(&self, name: Option<&[u16]>) -> Result<PathBuf> {
        Ok(self
            .get_table_path_from_table_name(&schema_name(name)?)?
            .unwrap_or_default())
    }
    pub fn delete_table_net8(&self, name: Option<&[u16]>) -> Result<()> {
        if matches!(self.0, Target::Disposed) {
            return Ok(());
        }
        // In 1.146 the WABI reservation lookup rejects a null key before
        // deletion. A non-null empty name still follows the normal lookup.
        if name.is_none() {
            return Err(maintenance_error(
                Code::SchemeDeleteTable,
                "",
                FieldError::ArgumentNull.into(),
            ));
        }
        let name = schema_name(name).map_err(|cause| {
            let kind = cause.kind();
            match DBreezeException::throw_net8(Code::SchemeDeleteTable, name, Some(Box::new(cause)))
            {
                Ok(error) => io::Error::new(kind, error),
                Err(error) => error,
            }
        })?;
        self.delete_table(&name)
    }
    /// Apply CLR validation in ordinal UTF-16 order. This also permits
    /// names that cannot participate in XML transaction journal entries.
    pub fn rename_table_net8(&self, old: Option<&[u16]>, new: Option<&[u16]>) -> Result<()> {
        if old == new {
            return Ok(());
        }
        crate::user_tables::user_table_name_is_ok_net8(old)?;
        crate::user_tables::user_table_name_is_ok_net8(new)?;
        let old = schema_name(old)?;
        let new = schema_name(new)?;
        self.rename_validated(&old, &new, true)
    }
    pub fn if_user_table_exists(&self, name: &str) -> Result<bool> {
        Ok(self
            .engine()?
            .lock()?
            .schema
            .index
            .contains_key(&schema_key(name)))
    }
    pub fn get_user_table_names_starting_with(&self, prefix: &str) -> Result<Vec<String>> {
        let s = self.engine()?.lock()?;
        let key = schema_key(prefix);
        s.schema
            .index
            .range(key.clone()..)
            .take_while(|(k, _)| k.starts_with(&key))
            .map(|(k, _)| crate::data_types::strict_string(&k[3..]))
            .collect()
    }
    /// Schema number without opening a table or resolving its storage.
    /// Only an unregistered name returns None. A number does not prove that
    /// files exist, including for MEMORY and consumed restore sources.
    pub fn try_get_table_number(&self, name: &str) -> Result<Option<u64>> {
        crate::user_tables::user_table_name_is_ok(name)?;
        Code::KeyTooLong.require(name.len() <= u16::MAX as usize - b"@ut".len())?;
        self.engine()?.lock()?.file_number(name)
    }

    /// Reference-compatible metadata. The default memory route reports
    /// a numeric path even though there is no corresponding file.
    pub fn get_table_path_from_table_name(&self, name: &str) -> Result<Option<PathBuf>> {
        let s = self.engine()?.lock()?;
        let Some(number) = s.file_number(name)? else {
            return Ok(None);
        };
        let route = s.route(name)?;
        if route.memory_override {
            return Ok(Some("MEMORY".into()));
        }
        let base = route
            .folder
            .as_deref()
            .unwrap_or_else(|| s.config.database_folder());
        Ok(Some(base.join(number.to_string())))
    }
    /// Physical route only. Missing and memory-backed tables return None.
    /// On RemoteInstance the returned path is relative to the remote store.
    pub fn get_physical_table_path(&self, name: &str) -> Result<Option<PathBuf>> {
        self.engine()?.lock()?.path(name)
    }

    // Only a rename outside a transaction may wait for a source. A busy
    // destination must fail before either participant can be closed.
    fn maintenance(
        &self,
        name: &str,
        dest: Option<&str>,
    ) -> Result<Option<(MutexGuard<'_, State>, super::TableRoute)>> {
        let engine = self.engine()?;
        let mut state = engine.lock()?;
        let source_key = schema_key(name);
        let busy = |table: &str| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("Table is in use: {table}"),
            )
        };
        while state.schema.index.contains_key(&source_key) {
            let closing = state.idle.closing(name)?
                || dest
                    .map(|new| state.idle.closing(new))
                    .transpose()?
                    .unwrap_or(false);
            if !closing {
                let in_use = |table: &str| {
                    state
                        .active
                        .values()
                        .any(|session| session.tables.contains_key(table))
                };
                if let Some(new) = dest {
                    let target = state.rename_route(name, new)?;
                    state.require_index_idle(name)?;
                    state.require_index_idle(new)?;
                    if in_use(new) {
                        return Err(busy(new));
                    }
                    if !in_use(name) {
                        return Ok(Some((state, target)));
                    }
                    if state.active.contains_key(&thread::current().id()) {
                        return Err(busy(name));
                    }
                } else {
                    if in_use(name) {
                        return Err(busy(name));
                    }
                    state.require_index_idle(name)?;
                    let route = state.route(name)?;
                    return Ok(Some((state, route)));
                }
            }
            state = engine
                .health
                .changed
                .wait(state)
                .map_err(|_| invalid("engine poisoned"))?;
            state.ensure_operable()?;
        }
        Ok(None)
    }

    /// Replaces an existing destination. RemoteInstance keeps the displaced
    /// server files. Missing sources and equal names are no-ops.
    /// A busy destination returns WouldBlock. An active transaction
    /// on the caller's thread also prevents waiting for a busy source.
    pub fn rename_table(&self, old: &str, new: &str) -> Result<()> {
        self.rename(old, new, true)
    }
    /// Same operation with an atomic destination-exists check.
    pub fn rename_table_if_absent(&self, old: &str, new: &str) -> Result<()> {
        self.rename(old, new, false)
    }
    fn rename(&self, old: &str, new: &str, replace: bool) -> Result<()> {
        if old == new {
            return Ok(());
        }
        valid(old)?;
        valid(new)?;
        self.rename_validated(old, new, replace)
    }
    fn rename_validated(&self, old: &str, new: &str, replace: bool) -> Result<()> {
        if matches!(self.0, Target::Disposed) {
            return Ok(());
        }
        let result = (|| {
            let Some((mut s, target)) = self.maintenance(old, Some(new))? else {
                return Ok(());
            };
            let old_key = schema_key(old);
            let new_key = schema_key(new);
            let value = s
                .schema
                .get(&old_key)?
                .ok_or_else(|| invalid("missing source table"))?;
            let destination = s.file_number(new)?;
            let source = s
                .file_number(old)?
                .ok_or_else(|| invalid("missing source number"))?;
            if let Some(number) = destination {
                if !replace {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "destination exists",
                    ));
                }
                check(source != number, "duplicate schema file number")?;
                s.check_pinned(number, &target)?;
            }
            s.check_pinned(source, &target)?;
            // Hold the source until the schema commit. A consumed number
            // cannot be used to replace a live destination, even if a new
            // table has subsequently occupied the same path.
            let _source_guard = if (destination.is_some() || s.require_registered)
                && target.remote.is_none()
                && let Some(path) = target.path(source)
            {
                if s.consumed_sources.contains(&source) {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "restore source already consumed",
                    ));
                }
                let disk = match s.tables.get(old).and_then(|t| t.disk.as_ref()) {
                    Some(disk) => disk.clone(),
                    None => Arc::new(crate::storage::Disk::hold_for_rename(
                        &path,
                        &s.cache,
                        s.user_ids(source)?,
                    )?),
                };
                disk.check_rename_root(destination.is_some())?;
                Some(disk)
            } else {
                None
            };
            let mut draft = s.schema.clone();
            Arc::make_mut(&mut draft.index).remove(&old_key);
            draft.put(new_key, Some(&value))?;
            s.close_remote_for_schema_change(old)?;
            s.close_remote_for_schema_change(new)?;
            if let Err(e) = draft.save() {
                s.fail("Scheme.RenameTable");
                return Err(e);
            }
            s.read_version.invalidate();
            s.schema = draft;
            s.idle.rename(old, new);
            s.tables.remove(new);
            if let Some(mut t) = s.tables.remove(old)
                && (s.pins.is_none() || t.disk.is_none())
            {
                // A disk rename reopens the table in DBreeze.Net8. Memory
                // tables retain the same open tree and overwrite policy.
                if t.disk.is_some() {
                    Arc::make_mut(&mut t).reset_overwrite_policy();
                }
                s.tables.insert(new.to_owned(), t);
            }
            s.routes.remove(old);
            let retired = destination
                .map(|id| s.retire_table(&target, id))
                .transpose();
            if s.shared_net8.is_some() {
                s.routes.insert(new.to_owned(), target);
            }
            retired?;
            Ok(())
        })();
        result.map_err(|e| maintenance_error(Code::SchemeRenameTable, old, e))
    }

    /// Removes the name and local disk files. On RemoteInstance v1, only
    /// this engine's opening is released. The server files remain intact.
    /// Returns WouldBlock if an active transaction is using the table.
    pub fn delete_table(&self, name: &str) -> Result<()> {
        if matches!(self.0, Target::Disposed) {
            return Ok(());
        }
        let result = (|| {
            let Some((mut s, route)) = self.maintenance(name, None)? else {
                return Ok(());
            };
            let id = s
                .file_number(name)?
                .ok_or_else(|| invalid("missing table number"))?;
            s.check_pinned(id, &route)?;
            let mut draft = s.schema.clone();
            Arc::make_mut(&mut draft.index).remove(&schema_key(name));
            s.close_remote_for_schema_change(name)?;
            if let Err(e) = draft.save() {
                s.fail("Scheme.DeleteTable");
                return Err(e);
            }
            s.read_version.invalidate();
            s.schema = draft;
            s.idle.cancel(name);
            s.tables.remove(name);
            s.routes.remove(name);
            s.retire_table(&route, id)
        })();
        result.map_err(|e| maintenance_error(Code::SchemeDeleteTable, name, e))
    }
}
