//! Positional reads and DBreeze undo records. Files remain exclusively locked.
mod layer;
#[cfg(test)]
mod manual_failure;
#[cfg(all(windows, target_pointer_width = "64"))]
mod mapped;
mod registered;
#[cfg(windows)]
pub(crate) use registered::closed_id;
pub(crate) use registered::{independent_length, windows_ids};
mod history;
mod restore;
pub(crate) mod spill;
pub(crate) mod stream;
use crate::{
    Result, array,
    backup::{Backup, file_id},
    check, invalid,
};
pub use layer::{
    Net8StorageLayer, Net8StorageOffset, Storage, StorageBuffer, StorageLayer, StorageOffset,
    TrieSettings,
};
pub(crate) use restore::{RestoreSource, check_restore_paths, same_folder};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    path::Path,
    sync::{Arc, RwLock, Weak},
};
pub(crate) type Patches = BTreeMap<u64, Vec<u8>>;
pub(crate) fn pointer(b: &[u8]) -> u64 {
    b.iter().fold(0, |p, &x| (p << 8) | x as u64)
}
pub(crate) fn hit(name: &str) {
    #[cfg(feature = "crash-tests")]
    if let Ok(target) = std::env::var("DBREEZE_CRASH_AT") {
        // A probe process has a single target. An optional occurrence lets
        // the writer populate a backlog before failing a later transaction.
        use std::sync::atomic::{AtomicUsize, Ordering};
        static HITS: AtomicUsize = AtomicUsize::new(0);
        if target == name
            || target.split_once('@').is_some_and(|(point, occurrence)| {
                point == name
                    && occurrence.parse::<usize>() == Ok(HITS.fetch_add(1, Ordering::Relaxed) + 1)
            })
        {
            std::process::exit(86);
        }
    }
    let _ = name;
}
fn open(path: &Path) -> Result<File> {
    open_exclusive(path, OpenOptions::new())
}
fn companion(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
pub(crate) fn open_exclusive(path: &Path, mut o: OpenOptions) -> Result<File> {
    o.read(true).write(true).create(true).truncate(false);
    open_locked(path, o)
}
pub(crate) fn open_locked(path: &Path, o: OpenOptions) -> Result<File> {
    #[cfg(windows)]
    let o = {
        use std::os::windows::fs::OpenOptionsExt;
        let mut o = o;
        o.share_mode(0);
        o
    };
    let f = o.open(path)?;
    #[cfg(unix)]
    f.try_lock().map_err(std::io::Error::from)?;
    Ok(f)
}
enum Handle {
    Local(File),
    Remote(crate::remote::RemoteFile),
    Logged(Box<Handle>, Backup, u64, u8),
}
impl Handle {
    fn remote(&self) -> Option<&crate::remote::RemoteFile> {
        match self {
            Self::Remote(file) => Some(file),
            Self::Logged(file, ..) => file.remote(),
            Self::Local(_) => None,
        }
    }
    fn recycle_undo_net8(&self) -> Result<()> {
        match self {
            Self::Local(file) => {
                // Retain the exclusive lock while resetting the same file.
                file.set_len(0)?;
                file.sync_all()
            }
            Self::Remote(file) => file.recycle_undo_net8(),
            Self::Logged(file, ..) => file.recycle_undo_net8(),
        }
    }

    fn local(&self) -> Result<&File> {
        match self {
            Self::Local(f) => Ok(f),
            Self::Remote(_) => Err(invalid("local file expected")),
            Self::Logged(h, ..) => h.local(),
        }
    }

    // Called only for a file with another name. Drop the exclusively
    // opened handle, unlink just this name and never truncate a replacement
    // that appeared before create_new. Preserve the backup stream binding.
    fn replace_linked(self, path: &Path) -> Result<Self> {
        let log = match self {
            Self::Logged(inner, backup, id, kind) => {
                drop(inner);
                Some((backup, id, kind))
            }
            Self::Local(file) => {
                drop(file);
                None
            }
            Self::Remote(_) => return Err(invalid("local file expected")),
        };
        std::fs::remove_file(path)?;
        let mut options = OpenOptions::new();
        options.create_new(true);
        let fresh = Self::Local(open_exclusive(path, options)?);
        Ok(match log {
            Some((backup, id, kind)) => Self::Logged(Box::new(fresh), backup, id, kind),
            None => fresh,
        })
    }

    fn len(&self) -> Result<u64> {
        match self {
            Self::Local(f) => Ok(f.metadata()?.len()),
            Self::Remote(f) => Ok(f.len()),
            Self::Logged(h, ..) => h.len(),
        }
    }
    fn sync_all(&self) -> Result<()> {
        match self {
            Self::Local(f) => f.sync_all(),
            Self::Remote(f) => f.sync(),
            Self::Logged(h, b, ..) => {
                h.sync_all()?;
                b.flush()
            }
        }
    }
    fn at(&self, buf: &mut [u8], pos: u64) -> Result<usize> {
        match self {
            Self::Remote(f) => f.read_at(buf, pos),
            Self::Logged(h, ..) => h.at(buf, pos),
            Self::Local(f) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::FileExt;
                    f.seek_read(buf, pos)
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::FileExt;
                    f.read_at(buf, pos)
                }
            }
        }
    }
    fn read_at(&self, mut pos: u64, mut buf: &mut [u8]) -> Result<()> {
        while !buf.is_empty() {
            let n = self.at(buf, pos)?;
            check(n != 0, "short disk read")?;
            pos += n as u64;
            buf = &mut buf[n..];
        }
        Ok(())
    }
}
impl Read for &Handle {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        match *self {
            Handle::Local(f) => {
                let mut stream = f;
                stream.read(buf)
            }
            Handle::Remote(f) => f.read(buf),
            Handle::Logged(h, ..) => (&**h).read(buf),
        }
    }
}
impl Write for &Handle {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        match *self {
            Handle::Local(f) => {
                let mut stream = f;
                stream.write(buf)
            }
            Handle::Remote(f) => f.write(buf),
            Handle::Logged(h, b, id, kind) => {
                let mut stream = &**h;
                let pos = stream.stream_position()?;
                let n = stream.write(buf)?;
                if n > 0 {
                    b.record(*id, *kind, pos, &buf[..n])?;
                }
                Ok(n)
            }
        }
    }
    fn flush(&mut self) -> Result<()> {
        self.sync_all()
    }
}
impl Seek for &Handle {
    fn seek(&mut self, pos: std::io::SeekFrom) -> Result<u64> {
        match *self {
            Handle::Local(f) => {
                let mut stream = f;
                stream.seek(pos)
            }
            Handle::Remote(f) => f.seek(pos),
            Handle::Logged(h, ..) => (&**h).seek(pos),
        }
    }
}
pub(crate) const PAGE: u64 = 4096;
pub(crate) type Page = Arc<[u8]>;
// A row/cursor pins one generation. Only pages subsequently changed at
// their old offsets are copied. Dropping the last handle releases them.
pub(crate) struct Snapshot {
    end: u64,
    // Created under Disk::io's write guard before the first overwrite.
    // Readers hold the matching read guard. Current snapshots therefore
    // need no second contended lock until old pages actually exist.
    frozen: std::sync::OnceLock<RwLock<history::Pages>>,
}

/// Determined under the engine's publication lock after cached upgrades
/// have been invalidated. Only None also permits reusing trie nodes.
pub(crate) enum Readers {
    None,
    All,
    Except(Weak<Snapshot>),
}

impl Snapshot {
    fn saved_pages(&self) -> Result<Option<std::sync::RwLockReadGuard<'_, history::Pages>>> {
        self.frozen
            .get()
            .map(RwLock::read)
            .transpose()
            .map_err(|_| invalid("snapshot lock poisoned"))
    }
}
#[derive(Default)]
struct Views {
    snapshots: Vec<Weak<Snapshot>>,
    staged: Option<stream::Reservation>,
    #[cfg(all(windows, target_pointer_width = "64"))]
    mapping: std::sync::OnceLock<Option<mapped::View>>,
}
impl Views {
    fn unmap(&mut self) {
        #[cfg(all(windows, target_pointer_width = "64"))]
        self.mapping.take();
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenIntent {
    // OpenOrCreate on an ordinary local user table (audit 3.5–3.10).
    LocalTable,
    Strict,
    Finalize,
}

pub(crate) struct Disk {
    // Capture the path used at open time. A later change of placement
    // rules must not change the identity recorded by a prepared writer.
    pub(crate) path: std::path::PathBuf,
    pub(crate) journal_token: std::sync::OnceLock<Box<str>>,
    // Windows seek_read moves the OS file position. Protect seek/write sequences
    // against lazy reads through older table handles, including remote handles.
    io: RwLock<Views>,
    cache: Arc<crate::cache::Cache>,
    file: u64,
    data: Handle,
    undo: Handle,
    marker: Handle,
}
impl Disk {
    /// A remote engine can also open local overrides. Use the actual handle
    /// even if the backup recorder wraps it or the settings have changed.
    pub(crate) fn is_remote(&self) -> bool {
        self.data.remote().is_some()
    }

    /// Returns whether a journal-committed participant still has a nonzero
    /// helper. The coordinator clears these only after checking every root.
    pub fn open(
        path: &Path,
        finalize: bool,
        remote: Option<&crate::remote::Remote>,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<(Self, bool)> {
        let intent = if finalize {
            OpenIntent::Finalize
        } else {
            OpenIntent::Strict
        };
        Self::acquire(path, remote, backup, cache)?.inspect_marker(intent, 5)
    }
    fn acquire(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        Self::from_handles(Self::open_handles(path, remote)?, path, backup, cache)
    }

    fn open_handles(path: &Path, remote: Option<&crate::remote::Remote>) -> Result<[Handle; 3]> {
        Ok(if let Some(r) = remote {
            r.files(path)?.map(Handle::Remote)
        } else {
            [
                open(path)?,
                open(&companion(path, ".rol"))?,
                open(&companion(path, ".rhp"))?,
            ]
            .map(Handle::Local)
        })
    }

    fn from_handles(
        handles: [Handle; 3],
        path: &Path,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        let logging = backup
            .map(|b| file_id(path).map(|id| (b, id)))
            .transpose()?;
        Self::from_tagged_handles(handles, path, logging, cache)
    }

    fn from_tagged_handles(
        handles: [Handle; 3],
        path: &Path,
        logging: Option<(&Backup, u64)>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        let [data, undo, marker] = if let Some((b, id)) = logging {
            let mut kinds = 0u8..;
            handles.map(|h| Handle::Logged(Box::new(h), b.clone(), id, kinds.next().unwrap()))
        } else {
            handles
        };
        Ok(Self {
            path: path.to_owned(),
            journal_token: Default::default(),
            data,
            undo,
            marker,
            io: Default::default(),
            cache: cache.clone(),
            file: cache.file_identity()?,
        })
    }

    // Only for a newly allocated local user table. Checking existence in
    // Scheme cannot prevent a competing schema from claiming the path
    // between the check and open. Never truncate or unlink on a late error.
    pub(crate) fn create_local(
        path: &Path,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
        pin: &mut [u8],
    ) -> Result<Self> {
        Self::create_set(path, backup, cache, true, pin)
    }

    fn create_set(
        path: &Path,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
        user_table: bool,
        pin: &mut [u8],
    ) -> Result<Self> {
        fn create(path: &Path) -> Result<Handle> {
            let mut options = OpenOptions::new();
            options.create_new(true);
            open_exclusive(path, options).map(Handle::Local)
        }
        let handles = [
            create(path)?,
            create(&companion(path, ".rol"))?,
            create(&companion(path, ".rhp"))?,
        ];
        if !pin.is_empty() {
            registered::locked_ids(handles.each_ref(), pin)?;
        }
        let disk = Self::from_handles(handles, path, backup, cache)?;
        if user_table && let Some(backup) = backup {
            backup.deleted(path)?;
        }
        disk.initialize_root()?;
        Ok(disk)
    }

    fn initialize_root(&self) -> Result<()> {
        (&self.data).write_all(&[0; 64])?;
        self.data.sync_all()
    }

    // Only the explicit CLR constructor replay may create a missing
    // participant or clear its marker before validating the root. Normal
    // recovery must continue to use open(..., true, ...) and preflight.
    pub(crate) fn finalize_in_order_net8(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<()> {
        let disk = Self::acquire(path, remote, backup, cache)?;
        if disk.len()? == 0 {
            (&disk.data).write_all(&[0; 64])?;
        }
        let n = disk.marker.len()?.min(8) as usize;
        if n != 0 {
            // FSR and RISR skip InitRollback for an empty helper. Any
            // other length triggers the unconditional committed reset,
            // even if the previous process already flushed a zero.
            (&disk.marker).read_exact(&mut [0u8; 8][..n])?;
            disk.finish()?;
            if disk.undo.len()? >= 131_072 {
                disk.undo.recycle_undo_net8()?;
            }
        }
        let root = disk.read_uncached_root()?;
        crate::disk_trie::Tree::from_root(&root, disk.len()?, cache)?;
        Ok(())
    }

    // RISR reads only the root at journal startup. Do not fetch a page
    // containing obsolete records before the reset decision.
    pub(crate) fn read_uncached_root(&self) -> Result<[u8; 64]> {
        let mut root = [0; 64];
        self.read_at(0, &mut root)?;
        Ok(root)
    }

    fn into_remote_file(self) -> Result<crate::remote::RemoteFile> {
        drop((self.undo, self.marker));
        let mut data = self.data;
        while let Handle::Logged(inner, ..) = data {
            data = *inner;
        }
        let Handle::Remote(file) = data else {
            return Err(invalid("remote table required"));
        };
        Ok(file)
    }

    pub(crate) fn close_remote(self) -> Result<()> {
        self.into_remote_file()?.close()
    }

    // Reset the private journal through its existing server ID only after
    // recovery has finalized every participant. Never reopen it by name
    // between checking a decision and deleting its physical storage.
    pub(crate) fn recreate_remote_journal_net8(
        self,
        path: &Path,
        remote: &crate::remote::Remote,
        backup: Option<&Backup>,
    ) -> Result<Self> {
        let cache = self.cache.clone();
        self.into_remote_file()?.delete_journal_net8()?;
        if let Some(backup) = backup {
            backup.deleted(path)?;
        }
        let next = Self::acquire(path, Some(remote), backup, &cache)?;
        check(
            next.data.len()? == 0 && next.undo.len()? == 0 && next.marker.len()? == 0,
            "remote journal recreated by another writer",
        )?;
        // RISR.InitFiles uses an unflushed write for a new empty root.
        // Check the fresh bytes here, then let LTrie reopen the root.
        (&next.data).write_all(&[0; 64])?;
        check(
            next.read_uncached_root()? == [0; 64],
            "unexpected recreated journal root",
        )?;
        Ok(next)
    }

    pub(crate) fn open_table(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        logging: Option<(&Backup, u64)>,
        cache: &Arc<crate::cache::Cache>,
        width: usize,
    ) -> Result<Self> {
        check((1..=8).contains(&width), "pointer width outside 1..8")?;
        let intent = if remote.is_some() {
            OpenIntent::Strict
        } else {
            OpenIntent::LocalTable
        };
        let disk =
            Self::from_tagged_handles(Self::open_handles(path, remote)?, path, logging, cache)?;
        Ok(disk.inspect_marker(intent, width)?.0)
    }

    pub(crate) fn open_decided(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        existing_only: bool,
        expected: &[u8],
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<(Self, bool)> {
        let handles = if let Some(remote) = remote {
            remote.open_files(path, existing_only)?.map(Handle::Remote)
        } else if existing_only {
            registered::existing_set(path, expected)?
        } else {
            let data = registered::existing(path)?;
            check(data.metadata()?.len() >= 64, "truncated DBreeze root")?;
            [
                data,
                open(&companion(path, ".rol"))?,
                open(&companion(path, ".rhp"))?,
            ]
            .map(Handle::Local)
        };
        let (disk, pending) = Self::from_handles(handles, path, backup, cache)?
            .inspect_marker(OpenIntent::Finalize, 5)?;
        // A previous recovery may have flushed zero and stopped before
        // recycling the log. An absent/empty helper skips this step in FSR.
        let recycle = !pending && disk.marker.len()? != 0 && disk.undo.len()? >= 131_072;
        Ok((disk, pending || recycle))
    }

    pub(crate) fn empty_journal_logs(&self) -> Result<bool> {
        Ok(self.marker.len()? == 0 && self.undo.len()? == 0)
    }

    pub(crate) fn journal_links(&self) -> Result<[bool; 3]> {
        Ok([
            registered::linked(self.data.local()?)?,
            registered::linked(self.undo.local()?)?,
            registered::linked(self.marker.local()?)?,
        ])
    }

    // Unregistered FSR replaces the journal by name after recovery. Keep
    // independent handles locked, including those of the companion files.
    pub(crate) fn reset_linked_journal(mut self, linked: [bool; 3]) -> Result<Self> {
        if linked[0] {
            self.data = self.data.replace_linked(&self.path)?;
        }
        if linked[1] {
            self.undo = self.undo.replace_linked(&companion(&self.path, ".rol"))?;
        }
        if linked[2] {
            self.marker = self.marker.replace_linked(&companion(&self.path, ".rhp"))?;
        }
        self.recreate_local()?;
        Ok(self)
    }

    pub(crate) fn finish_decided(self) -> Result<()> {
        self.finish()?;
        if self.undo.len()? >= 131_072 {
            if self.is_remote() {
                self.undo.recycle_undo_net8()?;
            } else {
                self.recycle_local_undo()?;
            }
        }
        Ok(())
    }

    fn inspect_marker(self, intent: OpenIntent, width: usize) -> Result<(Self, bool)> {
        let d = self;
        let ordinary = intent == OpenIntent::LocalTable;
        let finalize = intent == OpenIntent::Finalize;
        let n = d.marker.len()?;
        // A durable group decision supersedes a torn rollback pointer.
        // Defer all writes until every participant has passed preflight.
        if finalize && (1..8).contains(&n) {
            return Ok((d, true));
        }
        check(ordinary || n == 0 || n >= 8, "invalid .rhp length")?;
        let len = d.len()?;
        if len == 0 {
            check(!finalize, "missing committed participant")?;
            // FSR initializes the root *before* inspecting the rollback
            // pointer. Never use that rule for an existing-only file set.
            check(
                ordinary || (n == 0 && d.undo.len()? == 0),
                "missing DBreeze root",
            )?;
            d.initialize_root()?;
        } else {
            check(len >= 64, "truncated DBreeze root")?;
        }
        if n != 0 {
            let mut b = [0; 8];
            (&d.marker).read_exact(&mut b[..n.min(8) as usize])?;
            let end = u64::from_be_bytes(b) ^ (1 << 63);
            if end != 0 {
                if finalize {
                    return Ok((d, true));
                }
                if ordinary {
                    // For a recreated file an absent undo file or negative
                    // signed end gives FSR no records to replay.
                    if len != 0 || (end <= i64::MAX as u64 && d.undo.len()? != 0) {
                        d.restore_local_startup(end, width, len.max(64))?;
                    }
                } else {
                    d.restore(end, width)?;
                }
                d.finish()?;
            }
            if ordinary && d.undo.len()? >= 131_072 {
                return Ok((d.recycle_local_undo()?, false));
            }
        }
        Ok((d, false))
    }

    fn recycle_local_undo(mut self) -> Result<Self> {
        // Keep the exclusive handle when possible. A linked rollback file
        // must be replaced by name, never truncated through another alias.
        if registered::linked(self.undo.local()?)? {
            self.undo = self.undo.replace_linked(&companion(&self.path, ".rol"))?;
        } else {
            self.undo.recycle_undo_net8()?;
        }
        hit("recovery.rollback.recycled");
        Ok(self)
    }
    pub fn len(&self) -> Result<u64> {
        self.data.len()
    }
    pub fn snapshot(&self, end: u64) -> Result<Arc<Snapshot>> {
        let version = Arc::new(Snapshot {
            end,
            frozen: Default::default(),
        });
        let mut views = self.io.write().map_err(|_| invalid("disk lock poisoned"))?;
        views.snapshots.retain(|v| v.strong_count() != 0);
        views.snapshots.push(Arc::downgrade(&version));
        Ok(version)
    }
    // Called with io held. The caller's generation can end partway through
    // the last page, so a newer generation may need a longer copy.
    fn page(&self, start: u64, end: u64, _views: Option<&Views>) -> Result<Page> {
        let n = (end - start).min(PAGE) as usize;
        self.cache.page(self.file, start, n, || {
            // Read a full page straight into its final shared allocation.
            // A partial last page must keep its exact length across versions.
            let mut page: Page = if n == PAGE as usize {
                Arc::new([0; PAGE as usize])
            } else {
                Arc::from(&[0u8; PAGE as usize][..n])
            };
            let bytes = Arc::get_mut(&mut page).expect("new page");
            #[cfg(all(windows, target_pointer_width = "64"))]
            if _views.is_some_and(|v| v.mapped_read(self, end, start, bytes)) {
                return Ok(page);
            }
            self.read_at(start, bytes)?;
            Ok(page)
        })
    }
    /// Pin the immutable page for this version. The writer may evict or
    /// replace its cache entry immediately after the read lock is released.
    pub fn pin(&self, version: &Snapshot, pos: u64) -> Result<(Page, usize)> {
        check(pos < version.end, "pointer past snapshot")?;
        let views = self.io.read().map_err(|_| invalid("disk lock poisoned"))?;
        let start = pos / PAGE * PAGE;
        let frozen = version.saved_pages()?;
        let page = if let Some(saved) = frozen.as_ref()
            && let Some(page) = saved.get(start, version.end)?
        {
            page
        } else {
            self.page(start, version.end, Some(&views))?
        };
        Ok((page, (pos - start) as usize))
    }
    pub fn read(&self, version: &Snapshot, mut pos: u64, mut buf: &mut [u8]) -> Result<()> {
        let _guard = self.io.read().map_err(|_| invalid("disk lock poisoned"))?;
        check(
            pos <= version.end && buf.len() as u64 <= version.end - pos,
            "read past snapshot",
        )?;
        let frozen = version.saved_pages()?;
        if buf.len() > PAGE as usize && frozen.as_ref().is_none_or(|pages| pages.is_empty()) {
            return self.read_at(pos, buf);
        }
        while !buf.is_empty() {
            let start = pos / PAGE * PAGE;
            let data = if let Some(saved) = frozen.as_ref()
                && let Some(page) = saved.get(start, version.end)?
            {
                page
            } else {
                self.page(start, version.end, None)?
            };
            let i = (pos - start) as usize;
            let n = buf.len().min(data.len() - i);
            buf[..n].copy_from_slice(&data[i..i + n]);
            buf = &mut buf[n..];
            pos += n as u64;
        }
        Ok(())
    }
    /// After a failed journal write only a read through the existing
    /// handle can distinguish an invalid remote ID from a cached root.
    pub(crate) fn check_root_readable(&self) -> Result<()> {
        let _guard = self.io.read().map_err(|_| invalid("disk lock poisoned"))?;
        self.read_at(0, &mut [0; 64])
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> Result<()> {
        self.data.read_at(pos, buf)
    }
}

impl Handle {
    fn rollback_records(
        &self,
        file_len: u64,
        end: u64,
        width: usize,
    ) -> Result<Vec<(u64, u64, u64)>> {
        check(end <= self.len()?, "truncated rollback file")?;
        let mut source = self;
        source.rewind()?;
        let mut records = Vec::new();
        let mut pos = 0;
        let header = (width + 5) as u64;
        while pos < end {
            check(end - pos >= header, "truncated rollback header")?;
            let mut h = [0; 13];
            source.read_exact(&mut h[..width + 5])?;
            let start = pointer(&h[1..=width]);
            let n = pointer(&h[width + 1..width + 5]);
            check(
                h[0] == 1 && n <= end - pos - header && start <= file_len && n <= file_len - start,
                "invalid rollback record",
            )?;
            records.push((pos + header, start, n));
            pos += header + n;
            source.seek_relative(n as i64)?;
        }
        Ok(records)
    }
}

impl Disk {
    fn restore(&self, end: u64, width: usize) -> Result<()> {
        self.apply_undo(self.undo.rollback_records(self.len()?, end, width)?)
    }

    fn restore_local_startup(&self, end: u64, width: usize, len: u64) -> Result<()> {
        let mut records = self.undo.rollback_records(i64::MAX as u64, end, width)?;
        // A restart can find a new root, or a prefix written by a previous
        // replay. Accept a complete extension, but do not manufacture a hole
        // from an out-of-range rollback offset. Reuse the list on this rare
        // path and restore its log order before replaying overlapping writes.
        if records.iter().any(|&(_, start, n)| start + n > len) {
            records.sort_unstable_by_key(|&(_, start, _)| start);
            let mut covered = len;
            for &(_, start, n) in &records {
                check(start <= covered, "gap in rollback image")?;
                covered = covered.max(start + n);
            }
            records.sort_unstable_by_key(|&(pos, _, _)| pos);
        }
        self.apply_undo(records)
    }

    fn apply_undo(&self, records: Vec<(u64, u64, u64)>) -> Result<()> {
        let mut source = &self.undo;
        let mut out = &self.data;
        // Earlier before-images win in overlapping legacy logs. Replaying a
        // partially restored file from the beginning must produce the same bytes.
        for (pos, start, n) in records.into_iter().rev() {
            // A live group can now roll back without reopening its files.
            // Discard any page loaded between preparation and rollback.
            let mut page = start / PAGE * PAGE;
            while page < start + n {
                self.cache.invalidate(self.file, page)?;
                page += PAGE;
            }
            source.seek(std::io::SeekFrom::Start(pos))?;
            out.seek(std::io::SeekFrom::Start(start))?;
            check(
                std::io::copy(&mut source.take(n), &mut out)? == n,
                "incomplete undo",
            )?;
            hit("restore-record");
        }
        self.data.sync_all()?;
        hit("restore-synced");
        Ok(())
    }
    // Called only while a group has no decision. As on open, leave appended
    // bytes in place. The next writer must start at the actual end of file.
    pub(crate) fn abort_prepare(&self, base: u64, prepared: bool) -> Result<u64> {
        let mut views = self.io.write().map_err(|_| invalid("disk lock poisoned"))?;
        views.unmap();
        views.reclaim(self, base)?;
        if !prepared && let Some(data) = self.data.remote() {
            let undo = self
                .undo
                .remote()
                .ok_or_else(|| invalid("missing remote rollback"))?;
            let marker = self
                .marker
                .remote()
                .ok_or_else(|| invalid("missing remote marker"))?;
            crate::remote::RemoteFile::refresh_lengths([data, undo, marker], &self.path)?;
        }
        let len = self.len()?;
        check(len >= base, "table shrank during prepare")?;
        let end = match self.marker.len()? {
            0 => 0,
            8.. => {
                let mut bytes = [0; 8];
                let mut marker = &self.marker;
                marker.rewind()?;
                marker.read_exact(&mut bytes)?;
                u64::from_be_bytes(bytes) ^ (1 << 63)
            }
            _ => return Err(invalid("invalid .rhp length during rollback")),
        };
        if end == 0 {
            check(!prepared && len == base, "missing rollback pointer")?;
        } else {
            self.restore(end, 5)?;
            self.finish()?;
        }
        Ok(len)
    }
    fn mark(&self, n: u64) -> Result<()> {
        let mut f = &self.marker;
        f.rewind()?;
        f.write_all(&(n ^ (1 << 63)).to_be_bytes())?;
        #[cfg(test)]
        if n == 0 {
            manual_failure::check("written")?;
        }
        f.sync_all()?;
        #[cfg(test)]
        if n == 0 {
            manual_failure::check("flushed")?;
        }
        Ok(())
    }
    pub fn prepare(
        &self,
        base: u64,
        stream: Option<&stream::Stream>,
        append: impl FnOnce(&mut dyn Write) -> Result<()>,
        root: &[u8; 64],
        patches: &Patches,
        readers: Readers,
    ) -> Result<()> {
        let mut views = self.io.write().map_err(|_| invalid("disk lock poisoned"))?;
        views.unmap();
        views.validate(self, base, stream)?;
        if !matches!(readers, Readers::None) && !patches.is_empty() {
            for weak in &views.snapshots {
                if matches!(&readers, Readers::Except(skip) if weak.ptr_eq(skip)) {
                    continue;
                }
                let Some(view) = weak.upgrade() else { continue };
                let mut frozen = view
                    .frozen
                    .get_or_init(Default::default)
                    .write()
                    .map_err(|_| invalid("snapshot lock poisoned"))?;
                frozen.preserve(self, view.end, patches)?;
            }
        }
        let mut undo = &self.undo;
        undo.rewind()?;
        for (off, n) in std::iter::once((0, 64)).chain(patches.iter().map(|(&o, b)| (o, b.len()))) {
            check(
                off + n as u64 <= base && off < 1 << 40,
                "patch outside table",
            )?;
            let mut old = vec![0; 10 + n];
            old[0] = 1;
            old[1..6].copy_from_slice(&off.to_be_bytes()[3..]);
            old[6..10].copy_from_slice(&(n as u32).to_be_bytes());
            self.read_at(off, &mut old[10..])?;
            undo.write_all(&old)?;
        }
        undo.sync_all()?;
        hit("undo");
        self.mark(undo.stream_position()?)?;
        // After the durable marker the undo protocol owns the file, including
        // any direct appends. Never reclaim them through the draft path.
        views.staged = None;
        hit("marker");
        // The write lock excludes page loads until all new bytes are visible.
        // Old snapshots read overwritten ranges from their frozen pages.
        // Appended data alone is handled by the length check in Cache::page.
        self.cache.invalidate(self.file, 0)?;
        let mut last_page = 0;
        for (&off, bytes) in patches {
            let mut page = off / PAGE * PAGE;
            while page < off + bytes.len() as u64 {
                if page != last_page {
                    self.cache.invalidate(self.file, page)?;
                    last_page = page;
                }
                page += PAGE;
            }
        }
        let mut out = &self.data;
        if let Some(s) = stream {
            s.write_pages(&mut out)?;
        }
        out.seek(std::io::SeekFrom::Start(
            base + stream.map_or(0, stream::Stream::len),
        ))?;
        append(&mut out)?;
        for (&off, bytes) in patches {
            out.seek(std::io::SeekFrom::Start(off))?;
            out.write_all(bytes)?;
            hit("patch");
        }
        out.rewind()?;
        out.write_all(root)?;
        hit("root");
        out.sync_all()?;
        hit("data");
        Ok(())
    }
    pub fn finish(&self) -> Result<()> {
        self.mark(0)
    }
}
/// A block descriptor is always 8 + 4 + 4 big-endian bytes. The pointer
/// width constrains the full offset, never just the bytes used for I/O.
pub(crate) struct BlockDescriptor {
    pub offset: u64,
    pub capacity: u64,
    pub length: Option<usize>,
}

pub(crate) fn block_argument(raw: Option<&[u8]>) -> Result<Option<&[u8; 16]>> {
    match raw {
        None | Some([]) => Ok(None),
        Some(bytes) => Ok(Some(
            bytes
                .try_into()
                .map_err(|_| crate::utils::FieldError::Argument)?,
        )),
    }
}

pub(crate) fn block_descriptor(addr: &[u8; 16], width: usize) -> Result<Option<BlockDescriptor>> {
    let offset = u64::from_be_bytes(array(&addr[..8])?);
    let capacity = pointer(&addr[8..12]);
    let used = pointer(&addr[12..]);
    let null = used == 0x8000_0000;
    if offset == 0 && capacity == 0 && (used == 0 || null) {
        return Ok(None);
    }
    if offset < 64
        || (width < 8 && offset >> (8 * width) != 0)
        || offset > i64::MAX as u64 - capacity
        || capacity > i32::MAX as u64
        || (!null && used > capacity)
    {
        return Err(crate::utils::FieldError::Argument.into());
    }
    Ok(Some(BlockDescriptor {
        offset,
        capacity,
        length: (!null).then_some(used as usize),
    }))
}

pub(crate) fn block_fields(addr: &[u8; 16]) -> Result<(u64, usize)> {
    block_descriptor(addr, 5)?
        .and_then(|block| block.length.map(|n| (block.offset, n)))
        .ok_or_else(|| invalid("missing data block"))
}

#[cfg(test)]
#[test]
fn create_new_never_claims_an_intervening_file() -> Result<()> {
    // Simulate a competing writer arriving after the schema's preflight.
    let folder = Path::new(".artifacts/test").join(format!(
        "create-late-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&folder)?;
    let cache = Arc::new(crate::cache::Cache::new(Default::default())?);
    for (i, suffix) in ["", ".rol", ".rhp"].into_iter().enumerate() {
        let path = folder.join((10000001 + i).to_string());
        let occupied = companion(&path, suffix);
        std::fs::write(&occupied, b"another schema")?;
        let result = Disk::create_local(&path, None, &cache, &mut []);
        assert!(matches!(result, Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists));
        assert_eq!(std::fs::read(occupied)?, b"another schema");
        for (j, other) in ["", ".rol", ".rhp"].into_iter().enumerate() {
            let file = companion(&path, other);
            if j < i {
                assert_eq!(file.metadata()?.len(), 0);
            } else if j > i {
                assert!(!file.try_exists()?);
            }
        }
    }
    Ok(())
}
