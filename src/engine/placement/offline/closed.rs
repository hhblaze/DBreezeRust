//! Validate closed tables without invoking normal open, rollback or cleanup.
use crate::{Result, check, invalid, storage};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek},
    path::{Path, PathBuf},
};

const BLOCK: usize = 64 * 1024;
const EXT: [&str; 3] = ["", "rol", "rhp"];

#[derive(Default)]
pub(super) struct Verification {
    separate: bool,
    capture: bool,
    digest: Option<Sha256>,
    #[cfg(windows)]
    seen: std::collections::HashSet<[u8; 24]>,
    buffer: Vec<u8>,
}

fn read_only(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    options.open(path)
}

fn any_member(path: &Path) -> Result<bool> {
    for ext in EXT {
        match std::fs::symlink_metadata(path.with_extension(ext)) {
            Ok(_) => return Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

impl Verification {
    pub(super) fn copy(separate: bool) -> Self {
        Self {
            separate,
            ..Default::default()
        }
    }

    pub(super) fn movement(record: &[u8; 33], capture: bool) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"DBreeze closed move v1");
        digest.update(record);
        Self {
            digest: Some(digest),
            capture,
            ..Default::default()
        }
    }

    pub(super) fn complete(self) -> Option<[u8; 33]> {
        let mut bytes = [1; 33];
        bytes[1..].copy_from_slice(&self.digest?.finalize());
        Some(bytes)
    }

    pub(super) fn system(
        &mut self,
        path: &Path,
        from: Option<&Path>,
        write: bool,
    ) -> Result<[File; 3]> {
        let mut member = |ext| {
            let file = path.with_extension(ext);
            let mut options = OpenOptions::new();
            options.read(true).write(write);
            let mut handle = storage::open_locked(&file, options)?;
            self.check_file(&mut handle, &file, from.map(|p| p.with_extension(ext)), ext)?;
            handle.rewind()?;
            Ok::<_, std::io::Error>(handle)
        };
        Ok([member("")?, member("rol")?, member("rhp")?])
    }

    pub(super) fn auxiliary(&mut self, path: &Path, from: Option<&Path>) -> Result<()> {
        if !any_member(path)? && !from.map(any_member).transpose()?.unwrap_or(false) {
            return Ok(());
        }
        self.table(path, from)
    }

    pub(super) fn table(&mut self, path: &Path, from: Option<&Path>) -> Result<()> {
        for ext in EXT {
            let file = path.with_extension(ext);
            self.check_file(
                &mut read_only(&file)?,
                &file,
                from.map(|p| p.with_extension(ext)),
                ext,
            )?;
        }
        Ok(())
    }

    #[cfg(windows)]
    fn observe(&mut self, file: &File) -> Result<()> {
        check(
            self.seen.insert(storage::closed_id(file)?),
            "duplicate physical file in closed set",
        )
    }

    fn check_file(
        &mut self,
        file: &mut File,
        path: &Path,
        original: Option<PathBuf>,
        ext: &str,
    ) -> Result<()> {
        let length = if self.capture {
            file.metadata()?.len()
        } else {
            storage::independent_length(file)?
        };
        #[cfg(windows)]
        if self.digest.is_some() || original.is_some() {
            self.observe(file)?;
        }
        if ext.is_empty() {
            check(length >= 64, "truncated closed table root")?;
        } else if ext == "rhp" && length != 0 {
            let mut pointer = [0; 8];
            file.read_exact(&mut pointer)?;
            check(
                pointer == (1u64 << 63).to_be_bytes(),
                "active rollback, recover at original placement",
            )?;
            file.rewind()?;
        }
        if let Some(digest) = &mut self.digest {
            // Only fixed system basenames and decimal table numbers occur.
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("missing closed file name"))?;
            check(
                name.is_ascii() && name.len() <= 55,
                "invalid closed file name",
            )?;
            digest.update([name.len() as u8]);
            digest.update(length.to_be_bytes());
            digest.update(name.as_bytes());
            let mut remaining = length;
            while remaining != 0 {
                let n = remaining.min(BLOCK as u64) as usize;
                self.buffer.resize(BLOCK, 0);
                file.read_exact(&mut self.buffer[..n])?;
                digest.update(&self.buffer[..n]);
                remaining -= n as u64;
            }
        } else if let Some(source) = original {
            if source == path {
                return check(!self.separate, "separate copy shares a table path");
            }
            let mut source = read_only(&source)?;
            #[cfg(windows)]
            self.observe(&source)?;
            check(
                source.metadata()?.len() == length,
                "closed copy length differs",
            )?;
            let mut remaining = length;
            while remaining != 0 {
                let n = remaining.min(BLOCK as u64) as usize;
                self.buffer.resize(2 * BLOCK, 0);
                let (a, b) = self.buffer.split_at_mut(BLOCK);
                source.read_exact(&mut a[..n])?;
                file.read_exact(&mut b[..n])?;
                check(a[..n] == b[..n], "closed copy bytes differ")?;
                remaining -= n as u64;
            }
        }
        Ok(())
    }
}
