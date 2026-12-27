use super::*;
use crate::storage::open_exclusive;
use std::{
    collections::{HashSet, btree_map::Entry},
    sync::{LazyLock, Mutex},
};

// Keep the public path-only structs constructible by literal. The shared
// borrow keeps the owner's address stable throughout the invocation.
// Neither callbacks nor file I/O run under this lock.
static RUNNING: LazyLock<Mutex<HashSet<usize>>> = LazyLock::new(Default::default);
struct RunGuard(usize);
impl RunGuard {
    fn enter<T>(owner: &T) -> Result<Self> {
        let key = std::ptr::from_ref(owner).addr();
        if !RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key)
        {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        Ok(Self(key))
    }
}
impl Drop for RunGuard {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupRestorationProcess {
    pub readiness_in_procent: i32,
    pub finished: bool,
}

/// A subscription belongs to a single restore event list. Removing it
/// does not affect other registrations of the same callback.
#[derive(Clone)]
pub struct RestoreSubscription(std::rc::Rc<()>);
type Listener<'a> = Box<dyn FnMut(BackupRestorationProcess) + 'a>;

/// A scoped equivalent of BackupRestorer.OnRestore. Registered listeners
/// may borrow local state. Dropping this list releases all of them.
pub struct RestoreEvents<'a> {
    restorer: &'a BackupRestorer,
    listeners: Vec<(RestoreSubscription, Listener<'a>)>,
}
impl<'a> RestoreEvents<'a> {
    pub fn subscribe(
        &mut self,
        handler: impl FnMut(BackupRestorationProcess) + 'a,
    ) -> RestoreSubscription {
        let token = RestoreSubscription(std::rc::Rc::new(()));
        self.listeners.push((token.clone(), Box::new(handler)));
        token
    }
    pub fn unsubscribe(&mut self, token: &RestoreSubscription) -> bool {
        let before = self.listeners.len();
        self.listeners
            .retain(|(t, _)| !std::rc::Rc::ptr_eq(&t.0, &token.0));
        self.listeners.len() != before
    }
    /// Run synchronously, delivering each event in registration order.
    pub fn start_restoration(&mut self) -> Result<()> {
        self.restorer.restore_with_progress(|state| {
            for (_, handler) in &mut self.listeners {
                handler(state)
            }
        })
    }
}

/// Replay all dbreeze_ibp_* files in ordinal order. Use only a closed
/// destination dedicated to this database. Discard it if replay fails.
#[derive(Clone, Debug, Default)]
pub struct BackupRestorer {
    pub backup_folder: PathBuf,
    pub data_base_folder: PathBuf,
}
impl BackupRestorer {
    pub fn new(backup_folder: impl Into<PathBuf>, data_base_folder: impl Into<PathBuf>) -> Self {
        Self {
            backup_folder: backup_folder.into(),
            data_base_folder: data_base_folder.into(),
        }
    }
    pub fn on_restore(&self) -> RestoreEvents<'_> {
        RestoreEvents {
            restorer: self,
            listeners: Vec::new(),
        }
    }
    pub fn start_restoration(&self) -> Result<()> {
        self.restore_with_progress(|_| {})
    }
    /// Deliver progress synchronously, including the final notification
    /// after all destination files have been flushed and closed.
    pub fn restore_with_progress(
        &self,
        notify: impl FnMut(BackupRestorationProcess),
    ) -> Result<()> {
        let _running = RunGuard::enter(self)?;
        let mut notify = notify;
        self.replay(false, |state| {
            notify(state);
            Ok(())
        })
    }
    fn replay(
        &self,
        new_only: bool,
        mut notify: impl FnMut(BackupRestorationProcess) -> Result<()>,
    ) -> Result<()> {
        let archives = &self.backup_folder;
        let destination = &self.data_base_folder;
        check(
            !archives.as_os_str().is_empty() && !destination.as_os_str().is_empty(),
            "empty IBP path",
        )?;
        // Resolve both paths using the same snapshot before the first
        // notification. Every queued command, including deletion, uses it.
        let cwd = if archives.is_absolute() && destination.is_absolute() {
            PathBuf::new()
        } else {
            std::env::current_dir()?
        };
        let resolve = |path: &Path| {
            let path = cwd.join(path);
            check(path.is_absolute(), "ambiguous drive-relative IBP path")?;
            std::path::absolute(path)
        };
        let archives = &resolve(archives)?;
        let destination = &resolve(destination)?;
        if !new_only {
            fs::create_dir_all(destination)?;
            fs::create_dir_all(archives)?;
        }
        let mut paths = Vec::new();
        let mut total = 0u64;
        for e in fs::read_dir(archives)? {
            let e = e?;
            if e.file_type()?.is_file()
                && e.file_name().to_string_lossy().starts_with("dbreeze_ibp_")
            {
                let len = e.metadata()?.len();
                total = total
                    .checked_add(len)
                    .ok_or_else(|| invalid("IBP chain length overflow"))?;
                paths.push((e.path(), len));
            }
        }
        // String.CompareOrdinal compares UTF-16 code units. UTF-8 byte order
        // places supplementary characters after U+E000 instead of before it.
        paths.sort_by_cached_key(|(p, _)| {
            let name = p.file_name().unwrap_or_default();
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                name.encode_wide().collect::<Vec<_>>()
            }
            #[cfg(not(windows))]
            name.to_string_lossy().encode_utf16().collect::<Vec<_>>()
        });
        if new_only {
            check(!paths.is_empty(), "no IBP archives")?;
            fs::create_dir(destination)?;
        }
        check(
            archives.canonicalize()? != destination.canonicalize()?,
            "IBP input equals destination",
        )?;
        let mut files = Targets::default();
        let mut done = 0;
        let mut last = 0;
        if total > 0 {
            notify(BackupRestorationProcess::default())?;
        }
        for (path, len) in paths {
            let file = File::open(path)?;
            #[cfg(unix)]
            file.try_lock_shared().map_err(std::io::Error::from)?;
            check(file.metadata()?.len() == len, "IBP archive changed")?;
            let mut r = BufReader::new(file);
            let mut remaining = len;
            while remaining > 0 {
                let mut length = [0; 4];
                r.read_exact(&mut length)?;
                let size = u32::from_be_bytes(length);
                let full_len = u64::from(size) + 4;
                check(
                    (9..=i32::MAX as u32).contains(&size) && full_len <= remaining,
                    "invalid or truncated IBP record",
                )?;
                files.apply(&mut r, destination, size)?;
                done += full_len;
                remaining -= full_len;
                let percent = (done as f64 * 100.0 / total as f64) as i32;
                if percent != last {
                    last = percent;
                    notify(BackupRestorationProcess {
                        readiness_in_procent: percent,
                        finished: false,
                    })?;
                }
            }
        }
        for f in files.0.into_values() {
            f.sync_all()?;
        }
        notify(BackupRestorationProcess {
            readiness_in_procent: 100,
            finished: true,
        })
    }
}

/// Nullable CLR path properties. A new restorer has neither property set.
#[derive(Clone, Debug, Default)]
pub struct Net8BackupRestorer {
    pub backup_folder: Option<PathBuf>,
    pub data_base_folder: Option<PathBuf>,
}

type Callback<'a> =
    std::rc::Rc<dyn Fn(&mut BackupRestorationProcess, &Net8RestoreEvents<'a>) -> Result<()> + 'a>;
type Callbacks<'a> = std::rc::Rc<Vec<(RestoreSubscription, Callback<'a>)>>;

/// An invocation snapshots the ordered subscribers. Changes to the list
/// take effect at the next notification. All callbacks in one invocation
/// receive the same mutable progress object.
pub struct Net8RestoreEvents<'a> {
    restorer: &'a Net8BackupRestorer,
    listeners: std::cell::RefCell<Callbacks<'a>>,
}

impl Net8BackupRestorer {
    pub fn on_restore(&self) -> Net8RestoreEvents<'_> {
        Net8RestoreEvents {
            restorer: self,
            listeners: Default::default(),
        }
    }

    pub fn start_restoration(&self) -> Result<()> {
        self.on_restore().start_restoration()
    }

    fn paths(&self) -> Result<BackupRestorer> {
        let path = |p: &Option<PathBuf>, name| {
            p.as_ref()
                .filter(|p| !p.as_os_str().is_empty())
                .cloned()
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, name))
        };
        let out = path(&self.data_base_folder, "DataBaseFolder")?;
        Ok(BackupRestorer::new(
            path(&self.backup_folder, "BackupFolder")?,
            out,
        ))
    }
}
impl<'a> Net8RestoreEvents<'a> {
    pub fn subscribe(
        &self,
        handler: impl Fn(&mut BackupRestorationProcess, &Net8RestoreEvents<'a>) -> Result<()> + 'a,
    ) -> RestoreSubscription {
        let token = RestoreSubscription(std::rc::Rc::new(()));
        std::rc::Rc::make_mut(&mut self.listeners.borrow_mut())
            .push((token.clone(), std::rc::Rc::new(handler)));
        token
    }

    pub fn unsubscribe(&self, token: &RestoreSubscription) -> bool {
        let mut listeners = self.listeners.borrow_mut();
        let Some(index) = listeners
            .iter()
            .position(|(t, _)| std::rc::Rc::ptr_eq(&t.0, &token.0))
        else {
            return false;
        };
        std::rc::Rc::make_mut(&mut listeners).remove(index);
        true
    }

    /// The first callback error aborts replay. As with parse errors,
    /// discard the partially restored destination.
    pub fn start_restoration(&self) -> Result<()> {
        let _running = RunGuard::enter(self.restorer)?;
        self.restorer.paths()?.replay(false, |mut state| {
            let current = self.listeners.borrow().clone();
            for (_, callback) in current.iter() {
                callback(&mut state, self)?;
            }
            Ok(())
        })
    }
}

/// Replay an ordered chain into a new directory. A failed restore must be discarded.
pub fn restore(archives: &Path, destination: &Path) -> Result<()> {
    BackupRestorer::new(archives, destination).replay(true, |_| Ok(()))
}

#[derive(Default)]
struct Targets(BTreeMap<PathBuf, File>);
impl Targets {
    fn open(&mut self, path: PathBuf) -> Result<&mut File> {
        match self.0.entry(path) {
            Entry::Occupied(e) => Ok(e.into_mut()),
            Entry::Vacant(e) => {
                let mut opts = OpenOptions::new();
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    opts.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
                }
                #[cfg(target_os = "linux")]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.custom_flags(libc::O_NOFOLLOW);
                }
                if let Ok(meta) = fs::symlink_metadata(e.key()) {
                    check(meta.is_file(), "IBP target must be a regular file")?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        check(meta.nlink() == 1, "IBP target has multiple links")?;
                    }
                }
                let f = open_exclusive(e.key(), opts)?;
                Ok(e.insert(f))
            }
        }
    }
    fn apply(&mut self, r: &mut impl Read, dir: &Path, size: u32) -> Result<()> {
        let mut word = [0; 8];
        r.read_exact(&mut word)?;
        let p = dir.join(filename(u64::from_be_bytes(word)));
        let mut tag = [0];
        r.read_exact(&mut tag)?;
        match tag[0] {
            kind @ 0..=2 if size >= 17 => {
                r.read_exact(&mut word)?;
                let pos = u64::from_be_bytes(word) ^ (1 << 63);
                let n = u64::from(size - 17);
                check(pos <= i64::MAX as u64 - n, "backup offset overflow")?;
                let path = p.with_extension(EXT[kind as usize]);
                if !self.0.contains_key(&path) {
                    for ext in EXT {
                        self.open(p.with_extension(ext))?;
                    }
                }
                let out = self.0.get_mut(&path).unwrap();
                out.seek(SeekFrom::Start(pos))?;
                check(
                    std::io::copy(&mut r.take(n), out)? == n,
                    "truncated IBP payload",
                )?;
            }
            kind @ 3..=4 if size == 9 => {
                self.open(p.with_extension(EXT[(kind - 3) as usize]))?
                    .set_len(0)?;
            }
            5 if size == 9 => {
                for ext in EXT {
                    let path = p.with_extension(ext);
                    if path.try_exists()? {
                        self.open(path.clone())?;
                        self.0.remove(&path);
                        fs::remove_file(path)?;
                    }
                }
            }
            _ => return Err(invalid("invalid IBP command")),
        }
        Ok(())
    }
}
