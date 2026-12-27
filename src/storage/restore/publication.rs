//! Publish one data file atomically. The destination keeps both of its
//! locked companions and an inactive rollback marker throughout the move.
use super::{Disk, Handle, Image, RestoreSource, check_restore_paths};
use crate::{
    Result, check,
    storage::{
        companion, hit, open_locked,
        registered::{existing, linked},
    },
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(crate) struct Replacement {
    pub disk: Disk,
    pub published: bool,
    pub result: Result<()>,
}

struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

impl RestoreSource {
    fn stage(&self, destination: &Path, width: usize, force_copy: bool) -> Result<Option<Staged>> {
        let image = Image::with_width(&self.data, self.undo.as_ref(), self.marker.as_ref(), width)?;
        if !force_copy && image.records.is_empty() && !linked(self.data.local()?)? {
            return Ok(None);
        }
        let mut nonce = [0; 16];
        getrandom::getrandom(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
        let path = companion(
            destination,
            &format!(".restore-{:032x}", u128::from_le_bytes(nonce)),
        );
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        let output = open_locked(&path, options)?;
        let staged = Staged(path);
        // Drop the exclusive handle before the cleanup guard on any error.
        let mut output = output;
        hit("restore.copy.created");
        let mut bytes = vec![0; 65536];
        let mut pos = 0;
        while pos < image.length {
            let n = (image.length - pos).min(bytes.len() as u64) as usize;
            image.read(pos, &mut bytes[..n])?;
            output.write_all(&bytes[..n])?;
            pos += n as u64;
        }
        output.sync_all()?;
        hit("restore.copy.flushed");
        Ok(Some(staged))
    }
}

fn deallocate(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

impl Disk {
    // Outer error is reserved for a failed reopen. Once published, even a
    // failed backup or cleanup must return the new disk to its owner.
    pub(crate) fn replace_data(
        self,
        source: &Path,
        donor: Option<u64>,
        width: usize,
        expected: &[u8],
    ) -> Result<Replacement> {
        let Self {
            path,
            data,
            undo,
            marker,
            cache,
            ..
        } = self;
        let backup = match &data {
            Handle::Logged(_, backup, id, _) => Some((backup.clone(), *id)),
            _ => None,
        };
        let mut published = false;
        let mut copied = false;
        let result = (|| {
            check_restore_paths(source, &path)?;
            if marker.len()? != 0 {
                check(marker.len()? == 8, "invalid destination rollback marker")?;
                let mut bytes = [0; 8];
                marker.read_at(0, &mut bytes)?;
                check(
                    bytes == (1u64 << 63).to_be_bytes(),
                    "active destination rollback",
                )?;
            }
            let metadata = fs::symlink_metadata(source)?;
            let private = metadata.file_type().is_symlink();
            #[cfg(windows)]
            let private = {
                use std::os::windows::fs::MetadataExt;
                private || metadata.file_attributes() & 0x400 != 0
            };
            let stage = |force| {
                RestoreSource::open(source, !expected.is_empty(), expected)?
                    .stage(&path, width, force)
            };
            let mut staged = stage(private)?;
            drop(data);
            let publish = |from: &Path| {
                let apply = || {
                    hit("restore.before-replace");
                    fs::rename(from, &path)
                };
                if let Some((b, id)) = &backup {
                    b.publish_restore(*id, donor, from, apply)
                } else {
                    apply()?;
                    Ok(Ok(()))
                }
            };
            let finalized = loop {
                let from = staged.as_ref().map_or(source, |f| f.0.as_path());
                match publish(from) {
                    Err(e) if staged.is_none() && e.kind() == io::ErrorKind::CrossesDevices => {
                        staged = stage(true)?;
                    }
                    result => break result?,
                }
            };
            published = true;
            copied = staged.is_some();
            if let Some(mut tmp) = staged {
                // The name is free again. Do not remove a newly created file.
                tmp.0.clear();
            }
            hit("restore.replaced");
            finalized
        })();
        let file = existing(&path)?;
        let data = match backup {
            Some((b, id)) => Handle::Logged(Box::new(Handle::Local(file)), b, id, 0),
            None => Handle::Local(file),
        };
        let disk = Self {
            path,
            data,
            undo,
            marker,
            io: Default::default(),
            journal_token: Default::default(),
            file: cache.file_identity()?,
            cache,
        };
        let result = if published {
            let cleanup = (|| -> Result<()> {
                hit("restore.before-cleanup");
                if disk.undo.len()? != 0 {
                    disk.undo.local()?.set_len(0)?;
                }
                if copied {
                    deallocate(source)?;
                    hit("restore.source-removed");
                }
                deallocate(&companion(source, ".rhp"))?;
                hit("restore.helper-removed");
                deallocate(&companion(source, ".rol"))?;
                hit("restore.cleaned");
                Ok(())
            })();
            match (result, cleanup) {
                (Err(e), cleanup) => Err(io::Error::other(format!(
                    "table replaced, verify backup and start a fresh chain, do not retry: {e}; cleanup: {cleanup:?}"
                ))),
                (_, Err(e)) => Err(io::Error::other(format!(
                    "table replaced, inspect remaining files, do not retry: {e}"
                ))),
                _ => Ok(()),
            }
        } else {
            result
        };
        Ok(Replacement {
            disk,
            published,
            result,
        })
    }
}
