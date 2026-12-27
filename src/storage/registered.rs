//! Strict local open. Hold all three exclusive handles before inspecting
//! the rollback pointer or issuing the first write.
use super::{Backup, Disk, File, Handle, OpenOptions, Path, Result, check, companion, open_locked};
use std::sync::Arc;

pub(super) fn existing(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    open_locked(path, options)
}

#[cfg(windows)]
fn file_info(file: &File, class: i32) -> Result<[u64; 3]> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[expect(unsafe_code, reason = "Win32 FILE_STANDARD_INFO and FILE_ID_INFO ABI")]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            handle: *mut c_void,
            class: i32,
            info: *mut c_void,
            size: u32,
        ) -> i32;
    }
    let mut info = [0u64; 3];
    check(
        matches!(class, 1 | 18),
        "unsupported file information class",
    )?;
    // SAFETY: File owns the open HANDLE throughout this synchronous call.
    // Both FILE_STANDARD_INFO (1) and FILE_ID_INFO (18) fit the supplied
    // 24 bytes, aligned to 8. All bit patterns are valid in this initialized
    // integer buffer and no alias is used while the API fills the buffer.
    #[expect(unsafe_code, reason = "inspect the locked file without reopening it")]
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            class,
            info.as_mut_ptr().cast(),
            size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info)
}

#[cfg(windows)]
pub(super) fn identity(path: &Path) -> Result<Option<[u64; 3]>> {
    use std::os::windows::fs::OpenOptionsExt;
    // Metadata only, including directories. Either participant may
    // already be held exclusively by this engine.
    let file = match OpenOptions::new()
        .access_mode(0)
        .custom_flags(0x0200_0000)
        .open(path)
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let id = file_info(&file, 18)?;
    check(id[1] | id[2] != 0, "missing file identity")?;
    Ok(Some(id))
}

#[cfg(windows)]
pub(super) fn linked(file: &File) -> Result<bool> {
    Ok(file_info(file, 1)?[2] as u32 != 1)
}

#[cfg(unix)]
pub(super) fn linked(file: &File) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.nlink() != 1)
}

// Unlike the alias test during restore, an approval requires each path
// to have one name only. Check both properties on the same handle.
#[cfg(windows)]
fn write_id(file: &File, out: &mut [u8]) -> Result<()> {
    let id = file_info(file, 18)?;
    check(id[1] | id[2] != 0, "missing file identity")?;
    for (field, word) in out.as_chunks_mut::<8>().0.iter_mut().zip(id) {
        field.copy_from_slice(&word.to_le_bytes());
    }
    Ok(())
}

#[cfg(not(windows))]
fn write_id(_: &File, _: &mut [u8]) -> Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub(crate) fn windows_ids(path: &Path, out: &mut [u8]) -> Result<()> {
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;
    check(matches!(out.len(), 24 | 72), "invalid file identity size")?;
    for (i, dst) in out.as_chunks_mut::<24>().0.iter_mut().enumerate() {
        let mut options = OpenOptions::new();
        #[cfg(windows)]
        options.access_mode(0);
        #[cfg(not(windows))]
        options.read(true);
        let file = match i {
            0 => options.open(path),
            1 => options.open(companion(path, ".rol")),
            _ => options.open(companion(path, ".rhp")),
        }?;
        independent_length(&file)?;
        write_id(&file, dst)?;
    }
    Ok(())
}

pub(super) fn locked_ids(handles: [&Handle; 3], out: &mut [u8]) -> Result<()> {
    check(matches!(out.len(), 24 | 72), "invalid file identity size")?;
    for (file, dst) in handles.into_iter().zip(out.as_chunks_mut::<24>().0) {
        write_id(file.local()?, dst)?;
    }
    Ok(())
}

fn verify_locked(handles: &[Handle; 3], expected: &[u8]) -> Result<()> {
    if expected.is_empty() {
        return Ok(());
    }
    let mut ids = [0; 72];
    let actual = ids
        .get_mut(..expected.len())
        .ok_or_else(|| crate::invalid("invalid file identity size"))?;
    locked_ids(handles.each_ref(), actual)?;
    check(
        actual == expected,
        "opened files differ from Windows approval",
    )
}

#[cfg(windows)]
pub(crate) fn independent_length(file: &File) -> Result<u64> {
    // On little-endian Windows the second word is EndOfFile, followed
    // at byte offset 16 by the 32-bit NumberOfLinks.
    let info = file_info(file, 1)?;
    check(
        info[2] as u32 == 1,
        "registered DBreeze file has multiple hard links",
    )?;
    check(info[1] <= i64::MAX as u64, "negative file length")?;
    Ok(info[1])
}

#[cfg(not(windows))]
pub(crate) fn independent_length(file: &File) -> Result<u64> {
    Ok(file.metadata()?.len())
}

#[cfg(windows)]
pub(crate) fn closed_id(file: &File) -> Result<[u8; 24]> {
    let mut id = [0; 24];
    write_id(file, &mut id)?;
    Ok(id)
}

pub(super) fn existing_set(path: &Path, expected: &[u8]) -> Result<[Handle; 3]> {
    let data = existing(path)?;
    let undo = existing(&companion(path, ".rol"))?;
    let marker = existing(&companion(path, ".rhp"))?;
    check(independent_length(&data)? >= 64, "truncated DBreeze root")?;
    independent_length(&marker)?;
    independent_length(&undo)?;
    let handles = [data, undo, marker].map(Handle::Local);
    verify_locked(&handles, expected)?;
    Ok(handles)
}

impl Disk {
    // Closed maintenance owns these exclusive handles from the very
    // first byte compared. Never open again, recover, or recycle a log.
    pub(crate) fn from_closed_system(
        files: [File; 3],
        path: &Path,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        Self::from_handles(files.map(Handle::Local), path, backup, cache)
    }

    pub(crate) fn capture_ids(&self, out: &mut [u8]) -> Result<()> {
        locked_ids([&self.data, &self.undo, &self.marker], out)
    }

    pub(crate) fn hold_for_rename(
        path: &Path,
        cache: &Arc<crate::cache::Cache>,
        expected: &[u8],
    ) -> Result<Self> {
        // Opening a normal tree here could create a missing companion or
        // apply an uncommitted rollback before the name change is accepted.
        let files = if expected.is_empty() {
            [
                existing(path)?,
                existing(&companion(path, ".rol"))?,
                existing(&companion(path, ".rhp"))?,
            ]
            .map(Handle::Local)
        } else {
            existing_set(path, expected)?
        };
        Self::from_handles(files, path, None, cache)
    }

    // Called after placement approval and after this file has completed
    // any active rollback. Keep the handle (and therefore the Windows ID).
    pub(crate) fn recycle_registered_undo(&self) -> Result<()> {
        if self.marker.len()? != 0 && self.undo.len()? >= 131_072 {
            self.undo.recycle_undo_net8()?;
            super::hit("recovery.rollback.recycled");
        }
        Ok(())
    }

    // Only the engine's private journal may discard its tail. A crash
    // before finish can replay the previous decision. From finish onwards
    // the durable zero root cannot address any of the trimmed bytes.
    pub(crate) fn reset_local_journal(&mut self, length: u64) -> Result<()> {
        let next = self.cache.file_identity()?;
        self.prepare(
            length,
            None,
            |_| Ok(()),
            &[0; 64],
            &Default::default(),
            super::Readers::None,
        )?;
        self.finish()?;
        super::hit("journal.empty-root.committed");
        for (handle, size, point) in [
            (&self.data, 64, "journal.tail.trimmed"),
            (&self.undo, 0, "journal.rollback.trimmed"),
            (&self.marker, 0, "journal.helper.trimmed"),
        ] {
            let file = handle.local()?;
            file.set_len(size)?;
            file.sync_all()?;
            super::hit(point);
        }
        self.file = next;
        self.io = Default::default();
        Ok(())
    }

    pub(crate) fn open_registered(
        path: &Path,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
        expected: &[u8],
    ) -> Result<Self> {
        let disk = Self::from_handles(existing_set(path, expected)?, path, backup, cache)?;
        Ok(disk.inspect_marker(super::OpenIntent::Strict, 5)?.0)
    }

    pub(crate) fn create_system(
        path: &Path,
        backup: Option<&Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        // A newly provisioned queue or resources file emits the initial
        // root to the archive, without a user-table reset record.
        Self::create_set(path, backup, cache, false, &mut [])
    }
}

#[cfg(all(test, windows))]
#[test]
fn locked_identity_precedes_rollback_and_group_recovery() -> Result<()> {
    use std::fs;
    let dir = Path::new(".artifacts/test").join(format!(
        "pinned-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir)?;
    let cache = Arc::new(crate::cache::Cache::new(Default::default())?);
    let path = dir.join("10000001");
    let saved = dir.join("saved");
    let undo = path.with_extension("rol");
    let marker = path.with_extension("rhp");
    fs::write(&path, [0; 64])?;
    // A real before-image that would change the data on ordinary recovery.
    fs::write(&undo, [1, 0, 0, 0, 0, 63, 0, 0, 0, 1, 93])?;
    let pointer = ((1u64 << 63) + 11).to_be_bytes();
    fs::write(&marker, pointer)?;
    let mut ids = [0; 72];
    windows_ids(&path, &mut ids)?;
    for member in [&path, &undo, &marker] {
        fs::rename(member, &saved)?;
        fs::copy(&saved, member)?;
        assert!(Disk::open_registered(&path, None, &cache, &ids).is_err());
        assert!(Disk::open_decided(&path, None, true, &ids, None, &cache).is_err());
        assert_eq!(fs::read(&path)?, [0; 64]);
        assert_eq!(fs::read(&marker)?, pointer);
        fs::rename(&saved, member)?;
    }
    drop(Disk::open_registered(&path, None, &cache, &ids)?);
    assert_eq!(fs::read(&path)?[63], 93);
    assert_eq!(fs::read(&marker)?, (1u64 << 63).to_be_bytes());
    Ok(())
}
