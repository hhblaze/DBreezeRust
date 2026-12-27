//! Direct IStorage interface. This layer treats the first 64 bytes as raw data.
//! Higher layers own the trie root and the multi-table commit decision.
mod net8;
mod ranges;
use super::{Disk, Handle, hit, pointer};
use crate::{
    CacheOptions, Configuration, Result, cache::Cache, check, data_types::DateTime, invalid,
};
pub use net8::{Net8StorageLayer, Net8StorageOffset, StorageBuffer};
use ranges::Ranges;
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrieSettings {
    pub pointer_length: u16,
}
impl Default for TrieSettings {
    fn default() -> Self {
        Self { pointer_length: 5 }
    }
}

/// Accepted byte and numeric offsets for low-level reads and overwrites.
pub trait StorageOffset {
    fn offset(self) -> Result<u64>;
}
macro_rules! offsets {
    ($($t:ty),*) => { $(impl StorageOffset for $t{
        fn offset(self)->Result<u64>{
            u64::try_from(self).ok().filter(|&v|v<=i64::MAX as u64).ok_or_else(||invalid("invalid storage offset"))
        }
    })* };
}
offsets!(i32, i64, u32, u64, usize);
impl StorageOffset for &[u8] {
    fn offset(self) -> Result<u64> {
        check(self.len() <= 8, "oversized pointer")?;
        pointer(self).offset()
    }
}
impl StorageOffset for &Vec<u8> {
    fn offset(self) -> Result<u64> {
        self.as_slice().offset()
    }
}
impl<const N: usize> StorageOffset for &[u8; N] {
    fn offset(self) -> Result<u64> {
        self.as_slice().offset()
    }
}

/// Direct byte-level storage primitives. A committed read uses the old view
/// during a two-phase commit. Drop releases handles without committing changes.
pub trait Storage {
    /// Use the adapter's node layout and low-level storage call order.
    /// LTrie itself freezes all writes after prepare on either backend.
    const NET8_COMMIT_ORDER: bool = false;

    fn trie_settings(&self) -> &TrieSettings;
    fn dbreeze_configuration(&self) -> &Configuration;
    fn table_file_name(&self) -> &Path;
    fn length(&self) -> u64;
    fn storage_fix_time(&self) -> DateTime;
    fn table_dispose(self)
    where
        Self: Sized,
    {
        drop(self)
    }
    fn table_read(
        &self,
        use_cache: bool,
        offset: impl StorageOffset,
        quantity: usize,
    ) -> Result<Vec<u8>>;
    /// Fill the prefix available in the requested view. Return the number
    /// of bytes read and leave the rest of the destination unchanged.
    fn table_read_into(
        &self,
        use_cache: bool,
        offset: impl StorageOffset,
        destination: &mut [u8],
    ) -> Result<usize> {
        let bytes = self.table_read(use_cache, offset, destination.len())?;
        check(
            bytes.len() <= destination.len(),
            "storage read exceeded requested size",
        )?;
        destination[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
    fn table_write_by_offset(&mut self, offset: impl StorageOffset, data: &[u8]) -> Result<()>;
    fn table_write_to_the_end(&mut self, data: &[u8]) -> Result<Vec<u8>>;
    fn commit(&mut self) -> Result<()>;
    fn rollback(&mut self) -> Result<()>;
    fn transactional_commit(&mut self) -> Result<()>;
    fn transactional_commit_is_finished(&mut self) -> Result<()>;
    fn transactional_rollback(&mut self) -> Result<()>;
    /// Discard all table contents and recreate the empty 64-byte header.
    fn recreate_files(&mut self) -> Result<()>;
    /// Replace this local table with another closed table. Consumes the source files.
    fn restore_table_from_the_other_table(&mut self, source: &Path) -> Result<()>;
}

enum Backend {
    Memory(Vec<u8>),
    File(Box<Disk>),
    Closed,
}
impl Backend {
    fn read_into(&self, pos: u64, buf: &mut [u8]) -> Result<()> {
        match self {
            Self::Memory(data) => {
                buf.copy_from_slice(&data[pos as usize..pos as usize + buf.len()]);
                Ok(())
            }
            Self::File(d) => d.read_at(pos, buf),
            Self::Closed => Err(invalid("closed storage")),
        }
    }
    fn write(&mut self, pos: u64, data: &[u8]) -> Result<()> {
        match self {
            Self::Memory(bytes) => {
                if pos == bytes.len() as u64 {
                    bytes.extend_from_slice(data);
                } else {
                    bytes[pos as usize..pos as usize + data.len()].copy_from_slice(data);
                }
                Ok(())
            }
            Self::File(d) => write_at(&d.data, pos, data),
            Self::Closed => Err(invalid("closed storage")),
        }
    }
}
impl Disk {
    /// Reset the three files under the existing lock. A new cache identity
    /// prevents a read at a reused offset from seeing the previous contents.
    pub(crate) fn recreate_local(&mut self) -> Result<()> {
        self.file = self.cache.file_identity()?;
        self.io = Default::default();
        for h in [&self.undo, &self.marker, &self.data] {
            let f = h.local()?;
            f.set_len(0)?;
            f.sync_all()?;
        }
        if let Handle::Logged(_, backup, id, _) = &self.data {
            backup.deleted_id(*id)?;
        }
        write_at(&self.data, 0, &[0; 64])?;
        self.data.sync_all()
    }
}

fn write_at(mut handle: &Handle, pos: u64, data: &[u8]) -> Result<()> {
    handle.seek(SeekFrom::Start(pos))?;
    handle.write_all(data)
}
fn read_undo(handle: &Handle, mut pos: u64, mut out: &mut [u8]) -> Result<()> {
    while !out.is_empty() {
        let n = handle.at(out, pos)?;
        check(n > 0, "truncated undo data")?;
        out = &mut out[n..];
        pos += n as u64;
    }
    Ok(())
}
fn ticks() -> DateTime {
    DateTime(
        621_355_968_000_000_000
            + (SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                / 100) as u64,
    )
}

enum Undo {
    Memory(Vec<u8>),
    File { offset: u64, len: usize },
}
impl Undo {
    fn len(&self) -> usize {
        match self {
            Self::Memory(b) => b.len(),
            Self::File { len, .. } => *len,
        }
    }
}

// Overlaps replace only the covered range. Do not join adjacent writes, which
// would repeatedly copy a large growing range on sequential updates.
fn stage(patches: &mut Ranges<Vec<u8>>, start: u64, bytes: Vec<u8>) {
    let end = start + bytes.len() as u64;
    let first = patches.previous(start).map(|(&p, _)| p).unwrap_or(start);
    let overlaps: Vec<_> = patches
        .iter_from(first)
        .take_while(|&(&p, _)| p < end)
        .filter_map(|(&p, v)| (p + v.len() as u64 > start).then_some(p))
        .collect();
    for p in overlaps {
        let mut old = patches.remove(&p).unwrap();
        if p + old.len() as u64 > end {
            patches.insert(end, old.split_off((end - p) as usize));
        }
        if p < start {
            old.truncate((start - p) as usize);
            patches.insert(p, old);
        }
    }
    patches.insert(start, bytes);
}
fn intersections<T>(
    entries: &Ranges<T>,
    start: u64,
    out: &mut [u8],
    size: impl Fn(&T) -> usize,
    mut visit: impl FnMut(&T, usize, &mut [u8]) -> Result<()>,
) -> Result<()> {
    let end = start + out.len() as u64;
    let first = entries.previous(start).map_or(start, |(&k, _)| k);
    for (&pos, v) in entries.iter_from(first) {
        if pos >= end {
            break;
        }
        let from = pos.max(start);
        let to = (pos + size(v) as u64).min(end);
        if from < to {
            visit(
                v,
                (from - pos) as usize,
                &mut out[(from - start) as usize..(to - start) as usize],
            )?;
        }
    }
    Ok(())
}

const SEQUENTIAL: usize = 1024 * 1024;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Recovery {
    None,
    Rollback,
    Finish,
    Reopen,
}

/// Low-level storage independent of the engine's schema. Use a dedicated file
/// name and the same pointer width on every open, including after a crash.
pub struct StorageLayer {
    name: PathBuf,
    settings: TrieSettings,
    config: Configuration,
    fixed: DateTime,
    backend: Backend,
    committed: u64,
    physical: u64,
    sequential: Vec<u8>,
    pending: Ranges<Vec<u8>>,
    random_bytes: usize,
    random_ops: usize,
    undo: Ranges<Undo>,
    undo_len: u64,
    prepared: bool,
    recovery: Recovery,
}

impl StorageLayer {
    /// A configuration with neither folder nor remote selects memory storage.
    /// For local files, file_name is the actual path, including any parent directory.
    pub fn new(
        file_name: impl AsRef<Path>,
        settings: TrieSettings,
        config: Configuration,
    ) -> Result<Self> {
        let name = file_name.as_ref().to_owned();
        check(
            (1..=8).contains(&settings.pointer_length),
            "pointer width outside 1..8",
        )?;
        let (backend, len) = if config.folder.is_none() && config.remote.is_none() {
            (Backend::Memory(vec![0; 64]), 64)
        } else {
            // Validate before creating directories or contacting a remote.
            let logging = match &config.backup {
                Some(backup) if backup.enabled()? => {
                    Some((backup, net8::validate_disk_name(&name)?))
                }
                _ => None,
            };
            if config.remote.is_none()
                && let Some(parent) = name.parent()
            {
                fs::create_dir_all(parent)?;
            }
            let cache = Arc::new(Cache::new(CacheOptions {
                page_slots: 0,
                node_slots: 0,
            })?);
            let d = Disk::open_table(
                &name,
                config.remote.as_ref(),
                logging,
                &cache,
                settings.pointer_length.into(),
            )?;
            let len = d.len()?;
            (Backend::File(Box::new(d)), len)
        };
        Ok(Self {
            name,
            settings,
            config,
            fixed: ticks(),
            backend,
            committed: len,
            physical: len,
            sequential: Vec::new(),
            pending: Ranges::default(),
            random_bytes: 0,
            random_ops: 0,
            undo: Ranges::default(),
            undo_len: 0,
            prepared: false,
            recovery: Recovery::None,
        })
    }

    fn read_count(&self, use_cache: bool, pos: u64, quantity: usize) -> usize {
        // DBreeze exposes prepared record continuations only strictly beyond
        // the old EOF. A read starting at EOF still sees the old length.
        let end = if !use_cache {
            self.physical + self.sequential.len() as u64
        } else if self.prepared && pos > self.committed {
            self.physical
        } else {
            self.committed
        };
        quantity.min(end.saturating_sub(pos) as usize)
    }

    fn read_visible(&self, use_cache: bool, pos: u64, out: &mut [u8]) -> Result<()> {
        if out.is_empty() {
            return Ok(());
        }
        let count = out.len();
        let stored = count.min(self.physical.saturating_sub(pos) as usize);
        if stored > 0 {
            self.backend.read_into(pos, &mut out[..stored])?;
        }
        if stored < count {
            let i = (pos + stored as u64 - self.physical) as usize;
            out[stored..].copy_from_slice(&self.sequential[i..i + count - stored]);
        }
        if use_cache {
            intersections(&self.undo, pos, out, Undo::len, |entry, i, b| {
                match (entry, &self.backend) {
                    (Undo::Memory(bytes), _) => {
                        b.copy_from_slice(&bytes[i..i + b.len()]);
                        Ok(())
                    }
                    (Undo::File { offset, .. }, Backend::File(d)) => {
                        read_undo(&d.undo, *offset + i as u64, b)
                    }
                    _ => Err(invalid("unexpected rollback backend")),
                }
            })?;
        } else {
            intersections(&self.pending, pos, out, Vec::len, |bytes, i, b| {
                b.copy_from_slice(&bytes[i..i + b.len()]);
                Ok(())
            })?;
        }
        Ok(())
    }

    fn width(&self) -> usize {
        self.settings.pointer_length.into()
    }
    fn active(&self) -> Result<()> {
        check(
            self.recovery == Recovery::None && !matches!(self.backend, Backend::Closed),
            "storage requires recovery or reopening",
        )
    }
    fn write_failed(&mut self) {
        self.recovery = if self.config.remote.is_some() {
            Recovery::Reopen
        } else {
            Recovery::Rollback
        };
    }
    fn can_write(&self) -> Result<()> {
        self.active()?;
        check(
            !self.prepared,
            "finish or roll back the prepared storage transaction",
        )
    }
    fn encode_pointer(&self, n: u64) -> Result<Vec<u8>> {
        let width = self.width();
        check(
            width == 8 || n < (1u64 << (width * 8)),
            "storage pointer overflow",
        )?;
        Ok(n.to_be_bytes()[8 - width..].to_vec())
    }
    fn flush_sequential(&mut self) -> Result<()> {
        if !self.sequential.is_empty() {
            self.backend.write(self.physical, &self.sequential)?;
            self.physical += self.sequential.len() as u64;
            self.sequential.clear();
        }
        Ok(())
    }

    fn preserve(&mut self, start: u64, end: u64) -> Result<()> {
        let mut p = start;
        while p < end {
            // Each undo byte is captured only on the first write of this transaction.
            if let Some((&previous, entry)) = self.undo.previous(p) {
                let next = previous + entry.len() as u64;
                if next > p {
                    p = next;
                    continue;
                }
            }
            let next = self
                .undo
                .iter_from(p)
                .next()
                .map_or(end, |(&k, _)| k.min(end));
            let n = (next - p) as usize;
            let undo = match &self.backend {
                Backend::Memory(bytes) => Undo::Memory(bytes[p as usize..next as usize].to_vec()),
                Backend::File(d) => {
                    let mut record = Vec::with_capacity(n + 5 + self.width());
                    record.push(1);
                    record.extend_from_slice(&self.encode_pointer(p)?);
                    record.extend_from_slice(
                        &u32::try_from(n)
                            .map_err(|_| invalid("undo record too long"))?
                            .to_be_bytes(),
                    );
                    let header = record.len();
                    record.resize(header + n, 0);
                    d.read_at(p, &mut record[header..])?;
                    write_at(&d.undo, self.undo_len, &record)?;
                    let offset = self.undo_len + header as u64;
                    self.undo_len += record.len() as u64;
                    Undo::File { offset, len: n }
                }
                Backend::Closed => return Err(invalid("closed storage")),
            };
            self.undo.insert(p, undo);
            p = next;
        }
        Ok(())
    }

    fn flush_random(&mut self) -> Result<()> {
        let previous = self.undo_len;
        let mut patches = std::mem::take(&mut self.pending);
        for (&p, bytes) in patches.iter_from(0) {
            self.preserve(p, p + bytes.len() as u64)?;
        }
        if self.undo_len > previous
            && let Backend::File(d) = &self.backend
        {
            d.undo.sync_all()?;
            hit("undo");
            d.mark(self.undo_len)?;
            hit("marker");
        }
        for (p, bytes) in patches.drain() {
            self.backend.write(p, &bytes)?;
            hit("patch");
        }
        self.pending = patches;
        self.random_ops = 0;
        self.random_bytes = 0;
        Ok(())
    }

    fn prepare(&mut self) -> Result<()> {
        self.prepare_data().inspect_err(|_| self.write_failed())
    }
    fn prepare_data(&mut self) -> Result<()> {
        self.flush_sequential()?;
        self.flush_random()?;
        if let Backend::File(d) = &self.backend {
            d.data.sync_all()?;
        }
        hit("data");
        #[cfg(test)]
        super::manual_failure::check("prepared")?;
        self.prepared = true;
        Ok(())
    }
    fn reset_changes(&mut self) {
        self.pending.clear();
        self.undo.clear();
        self.random_ops = 0;
        self.random_bytes = 0;
        self.prepared = false;
        self.undo_len = 0;
    }
    fn append(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        let pos = self.physical + self.sequential.len() as u64;
        let ptr = self.encode_pointer(pos)?;
        let limit = if matches!(self.backend, Backend::Memory(_)) {
            i32::MAX as u64
        } else if self.config.remote.is_some() {
            (1 << 40) - 1
        } else {
            i64::MAX as u64
        };
        check(
            (data.len() as u64) <= limit.saturating_sub(pos),
            "storage length overflow",
        )?;
        if self.sequential.len() + data.len() > SEQUENTIAL {
            self.flush_sequential()
                .inspect_err(|_| self.write_failed())?;
        }
        if matches!(self.backend, Backend::Memory(_)) || data.len() > SEQUENTIAL {
            self.backend
                .write(pos, data)
                .inspect_err(|_| self.write_failed())?;
            self.physical += data.len() as u64;
        } else {
            self.sequential.extend_from_slice(data);
        }
        Ok(ptr)
    }

    fn finish_commit(&mut self) -> Result<()> {
        if self.recovery != Recovery::Finish {
            self.active()?;
        }
        if self.undo_len != 0
            && let Backend::File(d) = &self.backend
        {
            // The marker can have reached disk before an error. Reissue
            // its write and sync on a local retry, never undo the data.
            d.finish().inspect_err(|_| {
                self.recovery = if self.config.remote.is_some() {
                    Recovery::Reopen
                } else {
                    Recovery::Finish
                };
            })?;
        }
        self.recovery = Recovery::None;
        self.committed = self.physical;
        // Any writes queued after prepare in the explicit CLR interface
        // are still pending. Native callers cannot write during this phase.
        self.prepared = false;
        self.undo.clear();
        self.undo_len = 0;
        Ok(())
    }
    fn queue_copy(&mut self, p: u64, bytes: &[u8]) -> Result<()> {
        // A replacement with identical boundaries needs neither another
        // undo range nor another owned buffer. Never mutate a caller's
        // shared array. Count every write even when the map size is stable.
        if let Some(old) = self.pending.get_mut(&p)
            && old.len() == bytes.len()
        {
            old.copy_from_slice(bytes);
            return self.count_patch(bytes.len());
        }
        self.queue_patch(p, bytes.to_vec())
    }

    fn queue_patch(&mut self, p: u64, data: Vec<u8>) -> Result<()> {
        let len = data.len();
        stage(&mut self.pending, p, data);
        self.count_patch(len)
    }
    fn count_patch(&mut self, len: usize) -> Result<()> {
        self.random_bytes += len;
        self.random_ops += 1;
        if self.random_ops > 500 || self.random_bytes >= 3_000_000 {
            self.flush_random().inspect_err(|_| self.write_failed())?;
        }
        Ok(())
    }

    fn undo_changes(&mut self) -> Result<()> {
        match &mut self.backend {
            Backend::Memory(data) => {
                for (&p, entry) in self.undo.iter_from(0) {
                    if let Undo::Memory(bytes) = entry {
                        data[p as usize..p as usize + bytes.len()].copy_from_slice(bytes);
                    }
                }
            }
            Backend::File(d) if self.undo_len > 0 => {
                d.restore(self.undo_len, self.settings.pointer_length.into())?;
                d.finish()?;
            }
            _ => {}
        }
        self.reset_changes();
        Ok(())
    }
}

impl Storage for StorageLayer {
    fn trie_settings(&self) -> &TrieSettings {
        &self.settings
    }
    fn dbreeze_configuration(&self) -> &Configuration {
        &self.config
    }
    fn table_file_name(&self) -> &Path {
        &self.name
    }
    fn length(&self) -> u64 {
        self.committed
    }
    fn storage_fix_time(&self) -> DateTime {
        self.fixed
    }

    fn table_read(
        &self,
        use_cache: bool,
        offset: impl StorageOffset,
        quantity: usize,
    ) -> Result<Vec<u8>> {
        self.active()?;
        let pos = offset.offset()?;
        let mut out = vec![0; self.read_count(use_cache, pos, quantity)];
        self.read_visible(use_cache, pos, &mut out)?;
        Ok(out)
    }

    fn table_read_into(
        &self,
        use_cache: bool,
        offset: impl StorageOffset,
        destination: &mut [u8],
    ) -> Result<usize> {
        self.active()?;
        let pos = offset.offset()?;
        let count = self.read_count(use_cache, pos, destination.len());
        self.read_visible(use_cache, pos, &mut destination[..count])?;
        Ok(count)
    }

    fn table_write_to_the_end(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        self.can_write()?;
        self.append(data)
    }

    fn table_write_by_offset(&mut self, offset: impl StorageOffset, data: &[u8]) -> Result<()> {
        self.can_write()?;
        if data.is_empty() {
            return check(
                matches!(self.backend, Backend::Memory(_)),
                if self.config.remote.is_some() {
                    "RISR.WriteByOffset: data == null || data.Length == 0"
                } else {
                    "FSR.WriteByOffset: data == null || data.Length == 0"
                },
            );
        }
        let p = offset.offset()?;
        let end = p
            .checked_add(data.len() as u64)
            .ok_or_else(|| invalid("storage offset overflow"))?;
        check(
            end <= self.physical + self.sequential.len() as u64,
            "write beyond storage",
        )?;
        if p >= self.physical {
            let start = (p - self.physical) as usize;
            self.sequential[start..start + data.len()].copy_from_slice(data);
            return Ok(());
        }
        check(
            end <= self.physical,
            "write crosses sequential buffer boundary",
        )?;
        self.queue_copy(p, data)
    }

    fn commit(&mut self) -> Result<()> {
        self.transactional_commit()?;
        self.transactional_commit_is_finished()
    }
    fn rollback(&mut self) -> Result<()> {
        self.transactional_rollback()
    }
    fn transactional_commit(&mut self) -> Result<()> {
        self.can_write()?;
        self.prepare()
    }
    fn transactional_commit_is_finished(&mut self) -> Result<()> {
        check(self.prepared, "no prepared transaction")?;
        self.finish_commit()
    }
    fn transactional_rollback(&mut self) -> Result<()> {
        if self.recovery == Recovery::Rollback && !matches!(self.backend, Backend::Closed) {
            // An interrupted sequential write may have copied only a prefix.
            // Discard the unsent part and resume at the actual physical end.
            self.sequential.clear();
            if let Backend::File(d) = &self.backend {
                let len = d.len()?;
                check(len >= self.committed, "storage shrank during prepare")?;
                self.physical = len;
            }
        } else {
            self.active()?;
        }
        // Appended storage remains allocated. The logical rollback of a
        // table depends on restoring its root and overwritten byte ranges.
        self.undo_changes()
            .inspect_err(|_| self.recovery = Recovery::Reopen)?;
        self.recovery = Recovery::None;
        Ok(())
    }

    fn recreate_files(&mut self) -> Result<()> {
        self.can_write()?;
        self.recovery = Recovery::Reopen;
        match &mut self.backend {
            Backend::Memory(bytes) => {
                bytes.truncate(64);
                bytes.fill(0);
            }
            Backend::File(d) if self.config.remote.is_none() => {
                d.recreate_local()?;
            }
            Backend::File(d) => {
                let logging = match &d.data {
                    Handle::Logged(_, b, id, _) => Some((b.clone(), *id)),
                    _ => None,
                };
                let cache = d.cache.clone();
                self.backend = Backend::Closed;
                self.config.remote.as_ref().unwrap().delete(&self.name)?;
                if let Some((b, id)) = &logging {
                    b.deleted_id(*id)?;
                }
                let next = Disk::open_table(
                    &self.name,
                    self.config.remote.as_ref(),
                    logging.as_ref().map(|(b, id)| (b, *id)),
                    &cache,
                    self.width(),
                )?;
                self.backend = Backend::File(Box::new(next));
            }
            Backend::Closed => return Err(invalid("closed storage")),
        }
        self.sequential.clear();
        self.reset_changes();
        self.physical = 64;
        self.committed = 64;
        self.fixed = ticks();
        self.recovery = Recovery::None;
        Ok(())
    }

    fn restore_table_from_the_other_table(&mut self, source: &Path) -> Result<()> {
        self.can_write()?;
        check(
            self.config.remote.is_none() && matches!(self.backend, Backend::File(_)),
            "replacement requires local disk storage",
        )?;
        check(
            source.is_file()
                && source.metadata()?.len() >= 64
                && source.canonicalize()? != self.name.canonicalize()?,
            "invalid source table",
        )?;
        super::check_restore_paths(source, &self.name)?;
        check(
            self.pending.is_empty()
                && self.undo_len == 0
                && self.sequential.is_empty()
                && self.physical == self.committed,
            "finish destination writes before replacement",
        )?;
        let Backend::File(disk) = std::mem::replace(&mut self.backend, Backend::Closed) else {
            unreachable!()
        };
        self.recovery = Recovery::Reopen;
        let replacement = disk.replace_data(source, None, self.width(), &[])?;
        if replacement.published {
            self.physical = replacement.disk.len()?;
            self.committed = self.physical;
            self.fixed = ticks();
            self.reset_changes();
        }
        self.backend = Backend::File(Box::new(replacement.disk));
        self.recovery = Recovery::None;
        replacement.result
    }
}
