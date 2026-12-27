//! Explicit CLR-compatible direct storage operations. The native interface
//! checks pointer widths and requires a decision before further writes.
use super::{Backend, Configuration, DateTime, Path, Storage, StorageLayer, TrieSettings};
use crate::{
    Result, invalid,
    utils::{BytesProcessing, FieldError},
};
use std::sync::{Arc, RwLock};

/// A fixed-size caller-owned buffer. Clones refer to the same bytes.
/// Direct storage writes copy the supplied bytes before returning. Other
/// APIs such as RandomKeySorter can explicitly retain the shared buffer.
#[derive(Clone, Debug)]
pub struct StorageBuffer(Arc<RwLock<Box<[u8]>>>);

impl StorageBuffer {
    pub fn new(data: impl Into<Box<[u8]>>) -> Self {
        Self(Arc::new(RwLock::new(data.into())))
    }

    /// Replace a subrange without changing the array's length.
    pub fn overwrite(&self, offset: usize, bytes: &[u8]) -> Result<()> {
        let mut data = self
            .0
            .write()
            .map_err(|_| invalid("storage buffer lock poisoned"))?;
        let end = offset
            .checked_add(bytes.len())
            .ok_or(FieldError::ArgumentOutOfRange)?;
        data.get_mut(offset..end)
            .ok_or(FieldError::ArgumentOutOfRange)?
            .copy_from_slice(bytes);
        Ok(())
    }
    /// Take a copy before invoking any callback or writing to remote storage.
    pub(crate) fn snapshot_bytes(&self) -> Result<Vec<u8>> {
        self.with(<[u8]>::to_vec)
    }
    fn with<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Result<T> {
        let data = self
            .0
            .read()
            .map_err(|_| invalid("storage buffer lock poisoned"))?;
        Ok(read(&data))
    }
}

enum Source<'a> {
    Bytes(&'a [u8]),
    Shared(&'a StorageBuffer),
}

impl Source<'_> {
    fn len(&self) -> Result<usize> {
        match self {
            Self::Bytes(b) => Ok(b.len()),
            Self::Shared(buffer) => buffer.with(<[u8]>::len),
        }
    }
    fn copy_to(self, destination: &mut [u8]) -> Result<()> {
        match self {
            Self::Bytes(b) => destination.copy_from_slice(b),
            Self::Shared(buffer) => buffer.with(|b| destination.copy_from_slice(b))?,
        }
        Ok(())
    }
}

/// The signed and byte array overloads of Table_Read and Table_WriteByOffset.
/// Arrays longer than eight bytes deliberately reproduce CLR shift masking.
#[derive(Clone, Copy)]
pub enum Net8StorageOffset<'a> {
    Position(i64),
    Bytes(Option<&'a [u8]>),
}
impl From<i64> for Net8StorageOffset<'_> {
    fn from(value: i64) -> Self {
        Self::Position(value)
    }
}
impl<'a> From<&'a [u8]> for Net8StorageOffset<'a> {
    fn from(value: &'a [u8]) -> Self {
        Self::Bytes(Some(value))
    }
}
impl<'a, const N: usize> From<&'a [u8; N]> for Net8StorageOffset<'a> {
    fn from(value: &'a [u8; N]) -> Self {
        Self::Bytes(Some(value))
    }
}
impl Net8StorageOffset<'_> {
    fn signed(self) -> Result<i64> {
        match self {
            Self::Position(x) => Ok(x),
            Self::Bytes(b) => Ok(BytesProcessing::dynamic_u64_from_array(b)? as i64),
        }
    }
}

/// Direct .NET storage semantics for clients that depend on the precise
/// ordering of the two commit protocols. Use [StorageLayer] for ordinary
/// byte storage. Writes snapshot caller-owned bytes, including shared buffers.
pub struct Net8StorageLayer {
    inner: StorageLayer,
    settings: TrieSettings,
    // These public properties can be changed without replacing the open
    // storage. Allocate a separate configuration only on the first edit.
    visible_config: Option<Box<Configuration>>,
    null_name: bool,
}

// Only an active IBP recorder requires an ID. The direct storage API
// uses the stem even for a noncanonical name. Archive restoration uses
// the numeric ID or system name and therefore cannot retain an extension.
pub(super) fn validate_disk_name(file: &Path) -> Result<u64> {
    let name = file
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(FieldError::Format)?;
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    if let Some(index) = crate::backup::INTERNAL.iter().position(|&n| n == stem) {
        return Ok(u64::MAX - 1 - index as u64);
    }
    // Convert.ToUInt64(string) accepts leading/trailing ASCII whitespace,
    // a sign and decimal digits. Validate syntax before reporting overflow.
    let number = stem.trim_matches(|c| matches!(c, ' ' | '\t'..='\r'));
    let digits = number.strip_prefix(['+', '-']).unwrap_or(number);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(FieldError::Format.into());
    }
    let id = digits.parse::<u64>().map_err(|_| FieldError::Overflow)?;
    if number.starts_with('-') && id != 0 {
        return Err(FieldError::Overflow.into());
    }
    Ok(id)
}

impl Net8StorageLayer {
    pub fn new(
        file_name: impl AsRef<Path>,
        settings: Option<TrieSettings>,
        config: Option<Configuration>,
    ) -> Result<Self> {
        Self::new_net8(Some(file_name.as_ref()), settings, config, None)
    }

    /// The optional numeric storage mode models a raw eStorage field.
    /// Normally leave it unset to use the mode selected by Configuration.
    pub fn new_net8(
        file_name: Option<&Path>,
        settings: Option<TrieSettings>,
        config: Option<Configuration>,
        mode: Option<i32>,
    ) -> Result<Self> {
        use crate::{
            StorageMode,
            exceptions::{DBreezeErrorCode, DBreezeException},
        };
        let settings = settings.ok_or(FieldError::ArgumentNull)?;
        let mut config = config.ok_or(FieldError::ArgumentNull)?;
        if !(1..=8).contains(&settings.pointer_length) {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        let mode = match mode {
            None => config.storage(),
            Some(0) => StorageMode::Disk,
            Some(1) => StorageMode::Memory,
            Some(2) => StorageMode::RemoteInstance,
            Some(_) => return Err(FieldError::ArgumentOutOfRange.into()),
        };
        if mode != StorageMode::Memory {
            if mode == StorageMode::Disk && file_name.is_none() {
                return Err(FieldError::NullReference.into());
            }
            if file_name.is_some_and(|p| p.as_os_str().is_empty()) {
                return Err(DBreezeException::throw(
                    DBreezeErrorCode::DatabaseUnavailable,
                    "Storage path is empty.",
                    None,
                )?
                .into());
            }
            if mode == StorageMode::RemoteInstance
                && (file_name.is_none() || config.remote.is_none())
            {
                let detail = format!(
                    "RISR INIT FAILED: {}",
                    file_name.unwrap_or(Path::new("")).display()
                );
                return Err(DBreezeException::throw(
                    DBreezeErrorCode::DatabaseUnavailable,
                    &detail,
                    None,
                )?
                .into());
            }
        }
        if mode != config.storage() {
            if mode == StorageMode::Disk && config.database_folder().as_os_str().is_empty() {
                config.set_database_folder(
                    file_name
                        .and_then(Path::parent)
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(Path::new(".")),
                );
            }
            config.set_storage(mode)?;
        }
        Ok(Self {
            inner: StorageLayer::new(file_name.unwrap_or(Path::new("")), settings, config)?,
            settings,
            visible_config: None,
            null_name: file_name.is_none(),
        })
    }

    pub fn trie_settings(&self) -> &TrieSettings {
        &self.settings
    }
    /// The public settings object remains writable. Both reference backends
    /// retain the original width for pointers and undo records until reopen.
    pub fn trie_settings_mut(&mut self) -> &mut TrieSettings {
        &mut self.settings
    }
    pub fn dbreeze_configuration(&self) -> &Configuration {
        self.visible_config.as_deref().unwrap_or(&self.inner.config)
    }
    /// Changes to this public view leave the existing backend, backup
    /// association and remote session attached to their original settings.
    pub fn dbreeze_configuration_mut(&mut self) -> &mut Configuration {
        self.visible_config
            .get_or_insert_with(|| Box::new(self.inner.config.clone()))
    }
    pub fn table_file_name_net8(&self) -> Option<&Path> {
        (!self.null_name).then_some(self.table_file_name())
    }
    pub fn table_file_name(&self) -> &Path {
        self.inner.table_file_name()
    }
    pub fn storage_fix_time(&self) -> DateTime {
        self.inner.storage_fix_time()
    }
    pub fn length(&self) -> u64 {
        self.inner.length()
    }
    pub fn table_dispose(self) {
        drop(self)
    }

    /// Release the files while retaining the CLR metadata for inspection.
    /// Repeated calls are harmless. Dropping the object has the same effect
    /// on the underlying file handles.
    pub fn table_dispose_net8(&mut self) {
        let _ = self.try_table_dispose_net8();
    }

    /// Like `table_dispose_net8`, reporting a failed RemoteInstance Close.
    /// The local handle is consumed even if the acknowledgement is lost.
    pub fn try_table_dispose_net8(&mut self) -> Result<()> {
        let backend = std::mem::replace(&mut self.inner.backend, Backend::Closed);
        self.inner.reset_changes();
        self.inner.pending = Default::default();
        self.inner.undo = Default::default();
        self.inner.sequential = Vec::new();
        if self.inner.config.storage() == crate::StorageMode::Disk {
            self.inner.committed = 0;
        }
        if let Backend::File(disk) = backend
            && disk.is_remote()
        {
            disk.close_remote()?;
        }
        Ok(())
    }

    fn check_read(&self, cache: bool, offset: u64, quantity: usize) -> Result<bool> {
        use crate::StorageMode;
        if !matches!(self.inner.backend, Backend::Closed) {
            return Ok(true);
        }
        // A committed read can return an empty result without using any
        // released buffers. A draft read always inspects the backend first.
        if cache && (quantity == 0 || offset >= self.inner.committed) {
            return Ok(false);
        }
        Err(match self.inner.config.storage() {
            StorageMode::Memory => FieldError::NullReference,
            StorageMode::RemoteInstance if cache => FieldError::InvalidOperation,
            _ => FieldError::ObjectDisposed,
        }
        .into())
    }

    pub fn table_read<'a>(
        &self,
        use_cache: bool,
        offset: impl Into<Net8StorageOffset<'a>>,
        quantity: i32,
    ) -> Result<Vec<u8>> {
        let p = offset.into().signed()?;
        if p < 0 || quantity < 0 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        if !self.check_read(use_cache, p as u64, quantity as usize)? {
            return Ok(Vec::new());
        }
        self.inner.table_read(use_cache, p, quantity as usize)
    }

    pub fn table_read_into<'a>(
        &self,
        use_cache: bool,
        offset: impl Into<Net8StorageOffset<'a>>,
        destination: &mut [u8],
    ) -> Result<usize> {
        let p = offset.into().signed()?;
        if p < 0 || destination.len() > i32::MAX as usize {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        if !self.check_read(use_cache, p as u64, destination.len())? {
            return Ok(0);
        }
        self.inner.table_read_into(use_cache, p, destination)
    }

    pub fn table_write_to_the_end(&mut self, data: Option<&[u8]>) -> Result<Vec<u8>> {
        let data = data.ok_or(FieldError::ArgumentNull)?;
        self.inner.active()?;
        let pos = self.inner.physical + self.inner.sequential.len() as u64;
        let width = self.inner.width();
        if width < 8 && pos >= (1u64 << (width * 8)) {
            return Err(FieldError::InvalidOperation.into());
        }
        self.inner.append(data)
    }

    pub fn table_write_by_offset<'a>(
        &mut self,
        offset: impl Into<Net8StorageOffset<'a>>,
        data: Option<&[u8]>,
    ) -> Result<()> {
        let pos = offset.into().signed()?;
        self.write(pos, Source::Bytes(data.unwrap_or_default()))
    }

    /// Take a snapshot before returning, even when the patch is buffered.
    pub fn table_write_shared<'a>(
        &mut self,
        offset: impl Into<Net8StorageOffset<'a>>,
        data: &StorageBuffer,
    ) -> Result<()> {
        let pos = offset.into().signed()?;
        self.write(pos, Source::Shared(data))
    }

    fn write(&mut self, offset: i64, source: Source<'_>) -> Result<()> {
        self.inner.active()?;
        let len = source.len()?;
        let memory = matches!(self.inner.backend, Backend::Memory(_));
        if len == 0 {
            if memory {
                return Ok(());
            }
            return Err(invalid(if self.inner.config.remote.is_some() {
                "RISR.WriteByOffset: data == null || data.Length == 0"
            } else {
                "FSR.WriteByOffset: data == null || data.Length == 0"
            }));
        }
        let limit = if memory {
            i32::MAX as u64
        } else {
            i64::MAX as u64
        };
        if offset < 0 || len as u64 > limit.saturating_sub(offset as u64) {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        let p = offset as u64;
        let end = p + len as u64;
        let physical = self.inner.physical;
        if !memory && p >= physical {
            if end > physical + self.inner.sequential.len() as u64 {
                return Err(FieldError::ArgumentOutOfRange.into());
            }
            let start = (p - physical) as usize;
            return source.copy_to(&mut self.inner.sequential[start..start + len]);
        }
        if end > physical {
            return Err(invalid(if self.inner.config.remote.is_some() {
                "RISR.WriteByOffset: offset < _fsData.Length && offset + data.Length > _fsData.Length"
            } else if !memory {
                "FSR.WriteByOffset: offset < _fsData.Length && offset + data.Length > _fsData.Length"
            } else if p < physical {
                "FSR.WriteByOffset: offset < _fsData.EOF && offset + data.Length > _fsData.EOF"
            } else {
                "FSR.WriteByOffset: offset + data.Length > _fsData.EOF"
            }));
        }
        match source {
            Source::Bytes(b) => self.inner.queue_copy(p, b),
            Source::Shared(data) => {
                // Release the read lock before count_patch can flush to a
                // transport or Backup supplied by the caller.
                if let Some(old) = self.inner.pending.get_mut(&p)
                    && old.len() == len
                {
                    data.with(|bytes| old.copy_from_slice(bytes))?;
                    self.inner.count_patch(len)
                } else {
                    self.inner.queue_patch(p, data.snapshot_bytes()?)
                }
            }
        }
    }

    pub fn transactional_commit(&mut self) -> Result<()> {
        self.inner.active()?;
        self.inner.prepare()
    }

    /// Finalize only the writes flushed by the last prepare.
    pub fn transactional_commit_is_finished(&mut self) -> Result<()> {
        self.inner.finish_commit()
    }

    pub fn transactional_rollback(&mut self) -> Result<()> {
        self.inner.transactional_rollback()
    }

    pub fn commit(&mut self) -> Result<()> {
        self.transactional_commit()?;
        self.transactional_commit_is_finished()
    }

    pub fn rollback(&mut self) -> Result<()> {
        self.transactional_rollback()
    }

    pub fn recreate_files(&mut self) -> Result<()> {
        self.inner.active()?;
        self.inner.prepared = false;
        self.inner.recreate_files()
    }

    /// Replacement retains the native checks for a closed local table,
    /// separate paths, a complete header and a validated rollback log.
    pub fn restore_table_from_the_other_table(&mut self, source: &Path) -> Result<()> {
        self.restore_table_from_the_other_table_net8(Some(source))
    }

    /// Move a complete donor table into this local storage. The donor
    /// must be closed. Rejected calls do not discard pending changes.
    pub fn restore_table_from_the_other_table_net8(&mut self, source: Option<&Path>) -> Result<()> {
        use std::io::{Error, ErrorKind};
        self.inner.config.storage().require_restore_disk()?;
        let source = source
            .filter(|s| !s.as_os_str().is_empty())
            .ok_or(FieldError::ArgumentNull)?;
        self.inner.active()?;
        if !source.is_file() {
            return Err(Error::new(
                ErrorKind::NotFound,
                "Source table does not exist.",
            ));
        }
        if source.canonicalize()? == self.inner.name.canonicalize()? {
            return Err(FieldError::Argument.into());
        }
        self.inner.restore_table_from_the_other_table(source)
    }
}

// LTrie uses validated non-null slices and checked offsets. Delegate the
// commit protocol and write buffers to the same adapter used directly.
impl Storage for Net8StorageLayer {
    const NET8_COMMIT_ORDER: bool = true;

    fn trie_settings(&self) -> &TrieSettings {
        self.trie_settings()
    }
    fn dbreeze_configuration(&self) -> &Configuration {
        self.dbreeze_configuration()
    }
    fn table_file_name(&self) -> &Path {
        self.table_file_name()
    }
    fn length(&self) -> u64 {
        self.length()
    }
    fn storage_fix_time(&self) -> DateTime {
        self.storage_fix_time()
    }
    fn table_read(
        &self,
        use_cache: bool,
        offset: impl super::StorageOffset,
        quantity: usize,
    ) -> Result<Vec<u8>> {
        let offset = offset.offset()?;
        if !self.check_read(use_cache, offset, quantity)? {
            return Ok(Vec::new());
        }
        self.inner.table_read(use_cache, offset, quantity)
    }
    fn table_read_into(
        &self,
        use_cache: bool,
        offset: impl super::StorageOffset,
        destination: &mut [u8],
    ) -> Result<usize> {
        let offset = offset.offset()?;
        if !self.check_read(use_cache, offset, destination.len())? {
            return Ok(0);
        }
        self.inner.table_read_into(use_cache, offset, destination)
    }
    fn table_write_by_offset(
        &mut self,
        offset: impl super::StorageOffset,
        data: &[u8],
    ) -> Result<()> {
        let at = i64::try_from(offset.offset()?).map_err(|_| FieldError::ArgumentOutOfRange)?;
        self.table_write_by_offset(at, Some(data))
    }
    fn table_write_to_the_end(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        self.table_write_to_the_end(Some(data))
    }
    fn commit(&mut self) -> Result<()> {
        self.commit()
    }
    fn rollback(&mut self) -> Result<()> {
        self.rollback()
    }
    fn transactional_commit(&mut self) -> Result<()> {
        self.transactional_commit()
    }
    fn transactional_commit_is_finished(&mut self) -> Result<()> {
        self.transactional_commit_is_finished()
    }
    fn transactional_rollback(&mut self) -> Result<()> {
        self.transactional_rollback()
    }
    fn recreate_files(&mut self) -> Result<()> {
        self.recreate_files()
    }
    fn restore_table_from_the_other_table(&mut self, source: &Path) -> Result<()> {
        self.restore_table_from_the_other_table(source)
    }
}
