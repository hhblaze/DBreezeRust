use super::*;
use crate::{
    exceptions::DBreezeErrorCode,
    storage::{hit, open_exclusive},
    utils::calendar::date,
};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

/// Shared incremental backup stream. A default stream is inactive until a
/// folder is set. Use one instance per database, including its system tables.
#[derive(Clone, Debug)]
pub struct Backup(Arc<Mutex<State>>);
#[derive(Debug)]
struct State {
    // Keep the caller's spelling for the getter, but never resolve the
    // active archive again after a working-directory change.
    folder: Option<PathBuf>,
    active_folder: Option<PathBuf>,
    enabled: bool,
    interval: u32,
    active: Option<(u64, BufWriter<File>)>,
    dirty: bool,
    failed: bool,
}

impl Default for Backup {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(State {
            folder: Some(PathBuf::new()),
            active_folder: None,
            enabled: false,
            interval: 1440,
            active: None,
            dirty: false,
            failed: false,
        })))
    }
}
const BASE: u64 = 315_532_800;
fn slot(seconds: u64, interval: u32) -> u64 {
    let period = u64::from(interval) * 60;
    BASE + seconds.saturating_sub(BASE) / period * period
}
fn name(seconds: u64) -> String {
    let (year, month, day) = date(seconds / 86_400 + 719_162);
    format!(
        "dbreeze_ibp_{year:04}{month:02}{day:02}{:02}{:02}00.ibp",
        seconds / 3600 % 24,
        seconds / 60 % 60
    )
}

impl State {
    fn check(&self) -> Result<()> {
        check(!self.failed, "incremental backup failed, start a new chain")
    }
    fn sync(&mut self) -> Result<()> {
        self.check()?;
        if self.dirty
            && let Some((_, w)) = &mut self.active
        {
            self.failed = true;
            w.flush()?;
            w.get_ref().sync_all()?;
            hit("backup.flushed");
            self.failed = false;
            self.dirty = false;
        }
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        let result = self.sync();
        self.active = None;
        result
    }
    fn select_interval(&mut self, now: u64) -> Result<()> {
        let time = slot(now, self.interval);
        if self.active.as_ref().is_none_or(|(t, _)| *t != time) {
            self.close()?;
            self.failed = true;
            let mut opts = OpenOptions::new();
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // FILE_FLAG_WRITE_THROUGH | FILE_FLAG_OPEN_REPARSE_POINT
                opts.custom_flags(0x8020_0000);
            }
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(libc::O_SYNC | libc::O_NOFOLLOW);
            }
            let mut file = open_exclusive(
                &self
                    .active_folder
                    .as_deref()
                    .ok_or_else(|| invalid("missing backup folder"))?
                    .join(name(time)),
                opts,
            )?;
            file.seek(SeekFrom::End(0))?;
            self.active = Some((time, BufWriter::with_capacity(8192, file)));
            self.failed = false;
        }
        Ok(())
    }

    fn write(&mut self, now: u64, id: u64, kind: u8, pos: u64, bytes: &[u8]) -> Result<()> {
        self.check()?;
        if !self.enabled {
            return Ok(());
        }
        self.select_interval(now)?;
        let (_, w) = self.active.as_mut().unwrap();
        self.failed = true;
        if kind <= 2 {
            check(bytes.len() <= i32::MAX as usize - 17, "IBP write too large")?;
            write_image_record(w, id, kind, pos, bytes)?;
        } else {
            header(w, id, kind, 9)?;
        }
        self.dirty = true;
        hit("backup.record.written");
        self.failed = false;
        Ok(())
    }
}
impl Drop for State {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl Backup {
    pub fn new(folder: impl AsRef<Path>) -> Result<Self> {
        let b = Self::default();
        b.set_backup_folder_name(folder)?;
        Ok(b)
    }
    fn lock(&self) -> Result<MutexGuard<'_, State>> {
        self.0
            .lock()
            .map_err(|_| invalid("incremental backup lock poisoned"))
    }
    pub fn backup_folder_name(&self) -> Result<PathBuf> {
        Ok(self.backup_folder_name_net8()?.unwrap_or_default())
    }
    pub(crate) fn enabled(&self) -> Result<bool> {
        Ok(self.lock()?.enabled)
    }
    // Registration borrows settings only, never the caller's archive
    // handle. A missing archive directory must not start a new chain.
    pub(crate) fn for_registration(&self) -> Result<Self> {
        let state = self.lock()?;
        state.check()?;
        let folder = state
            .folder
            .as_ref()
            .filter(|p| p.is_absolute() && p.is_dir())
            .ok_or_else(|| {
                invalid("registration requires an existing absolute backup directory")
            })?;
        Ok(Self(Arc::new(Mutex::new(State {
            folder: Some(folder.clone()),
            active_folder: Some(folder.clone()),
            enabled: true,
            interval: state.interval,
            active: None,
            dirty: false,
            failed: false,
        }))))
    }
    pub fn set_backup_folder_name(&self, folder: impl AsRef<Path>) -> Result<()> {
        self.set_backup_folder_name_net8(Some(folder.as_ref()))
    }
    /// Accept a nullable BackupFolderName as in the managed constructor.
    pub fn new_net8(folder: Option<&Path>) -> Result<Self> {
        let b = Self::default();
        b.set_backup_folder_name_net8(folder)?;
        Ok(b)
    }
    /// Includes the last rejected path. A failed assignment disables recording.
    pub fn backup_folder_name_net8(&self) -> Result<Option<PathBuf>> {
        Ok(self.lock()?.folder.clone())
    }
    pub fn set_backup_folder_name_net8(&self, folder: Option<&Path>) -> Result<()> {
        let mut s = self.lock()?;
        s.close()?;
        s.enabled = false;
        s.folder = folder.map(Path::to_owned);
        s.active_folder = None;
        let absolute = folder
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| invalid("empty backup folder"))
            .and_then(std::path::absolute)
            .and_then(|path| {
                fs::create_dir_all(&path)?;
                Ok(path)
            })
            .map_err(|e| DBreezeErrorCode::CreateBackupFolder.wrap(e))?;
        s.active_folder = Some(absolute);
        s.enabled = true;
        Ok(())
    }
    pub fn incremental_backup_file_interval_min(&self) -> Result<u32> {
        Ok(self.lock()?.interval)
    }
    pub fn set_incremental_backup_file_interval_min(&self, minutes: u32) -> Result<()> {
        self.lock()?.interval = minutes.max(5);
        Ok(())
    }
    /// Durably flush all pending records across tables.
    pub fn flush(&self) -> Result<()> {
        self.lock()?.sync()
    }
    /// Close the current archive. Later writes will reopen it for append.
    pub fn dispose(&self) -> Result<()> {
        self.lock()?.close()
    }

    pub(crate) fn record(&self, id: u64, kind: u8, pos: u64, bytes: &[u8]) -> Result<()> {
        let mut state = self.lock()?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(std::io::Error::other)?;
        state.write(now.as_secs(), id, kind, pos, bytes)
    }
    pub(crate) fn deleted(&self, path: &Path) -> Result<()> {
        self.deleted_id(file_id(path)?)
    }

    pub(crate) fn deleted_id(&self, id: u64) -> Result<()> {
        self.record(id, 5, 0, &[])?;
        self.flush()
    }

    // Keep the entire transfer in one interval. A zero first frame length
    // rejects every incomplete prefix, even at a valid chunk boundary.
    // The outer error means publication failed. An inner error means the
    // replacement is authoritative but the backup needs attention.
    pub(crate) fn publish_restore(
        &self,
        id: u64,
        donor: Option<u64>,
        image: &Path,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<Result<()>> {
        let mut state = self.lock()?;
        state.check()?;
        if !state.enabled {
            publish()?;
            return Ok(Ok(()));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(std::io::Error::other)?
            .as_secs();
        state.select_interval(now)?;
        state.sync()?;
        state.failed = true;
        let (_, writer) = state.active.as_mut().unwrap();
        let start = writer.stream_position()?;
        let prepared = (|| {
            header(writer, id, 3, 0)?;
            hit("restore.archive.begin");
            header(writer, id, 4, 9)?;
            header(writer, id, 5, 9)?;
            let mut file = crate::storage::open_locked(image, {
                let mut options = OpenOptions::new();
                options.read(true);
                options
            })?;
            let length = file.metadata()?.len();
            check(length >= 64, "truncated replacement image")?;
            let mut buffer = vec![0; 65536];
            let mut at = 0;
            while at < length {
                let n = (length - at).min(buffer.len() as u64) as usize;
                file.read_exact(&mut buffer[..n])?;
                write_image_record(writer, id, 0, at, &buffer[..n])?;
                at += n as u64;
                hit("restore.archive.chunk");
            }
            drop(file);
            let inactive = (1u64 << 63).to_be_bytes();
            write_image_record(writer, id, 2, 0, &inactive)?;
            if let Some(donor) = donor {
                // Older readers close files at command 5 and retain the bytes.
                for kind in [3, 4, 5] {
                    header(writer, donor, kind, 9)?;
                }
                write_image_record(writer, donor, 0, 0, &[0; 64])?;
                write_image_record(writer, donor, 2, 0, &inactive)?;
                header(writer, donor, 5, 9)?;
            }
            writer.flush()?;
            writer.get_ref().sync_all()?;
            hit("restore.archive.prepared");
            publish()
        })();
        if let Err(e) = prepared {
            // A failed truncate leaves the chain disabled. Never silently
            // append past a partially published replacement.
            writer.seek(SeekFrom::Start(start))?;
            writer.get_ref().set_len(start)?;
            writer.get_ref().sync_all()?;
            state.failed = false;
            return Err(e);
        }
        let result = (|| {
            hit("restore.archive.before-finalize");
            let end = writer.stream_position()?;
            writer.seek(SeekFrom::Start(start + 3))?;
            writer.write_all(&[9])?;
            writer.seek(SeekFrom::Start(end))?;
            writer.get_ref().sync_all()?;
            hit("restore.archive.completed");
            Ok(())
        })();
        state.failed = result.is_err();
        Ok(result)
    }
}

fn write_image_record(w: &mut impl Write, id: u64, kind: u8, at: u64, bytes: &[u8]) -> Result<()> {
    header(w, id, kind, 17 + bytes.len() as u32)?;
    w.write_all(&(at ^ (1 << 63)).to_be_bytes())?;
    w.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_publication_removes_only_the_unpublished_archive_group() -> Result<()> {
        let root = Path::new(".artifacts/test").join(format!(
            "rejected-archive-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let archive = root.join("archive");
        let backup = Backup::new(&archive)?;
        let image = root.join("image");
        fs::write(&image, vec![7; 150000])?;
        backup.record(41, 0, 0, &[1; 64])?;
        let rejected = backup.publish_restore(41, Some(42), &image, || {
            Err(std::io::ErrorKind::PermissionDenied.into())
        });
        assert_eq!(
            rejected.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        backup.record(41, 0, 1, &[5])?;
        backup.dispose()?;
        let out = root.join("out");
        restore(&archive, &out)?;
        let mut expected = [1; 64];
        expected[1] = 5;
        assert_eq!(fs::read(out.join("41"))?, expected);
        assert!(!out.join("42").exists());
        Ok(())
    }

    #[test]
    fn utc_slot_alignment() {
        assert_eq!(
            name(slot(BASE + 5 * 60 - 1, 5)),
            "dbreeze_ibp_19800101000000.ibp"
        );
        assert_eq!(
            name(slot(BASE + 5 * 60, 5)),
            "dbreeze_ibp_19800101000500.ibp"
        );
        assert_eq!(
            name(slot(1_709_251_199, 1440)),
            "dbreeze_ibp_20240229000000.ibp"
        );
        assert_eq!(
            name(slot(1_709_251_199, 5)),
            "dbreeze_ibp_20240229235500.ibp"
        );
        assert_eq!(
            name(slot(1_709_251_200, 5)),
            "dbreeze_ibp_20240301000000.ibp"
        );
    }
}
