//! File output for DBreeze.Net8 1.144. Keep the existing handle, including
//! any hard links. Stage cancellable compression and all decompression.
use super::{COPY_BUFFER, CancellationToken, Operation, net8, separate_files};
use crate::Result;
use std::{
    fs::{File, OpenOptions},
    io::{self, Seek, Write},
    path::{Path, PathBuf},
};

const MAX_PAGES: usize = 9;

fn destination() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options
}

// Keep the spill private and tie its lifetime to the open file, including
// early returns from the transform, cancellation or failed publication.
fn spill(path: &Path) -> Result<File> {
    let mut nonce = [0; 16];
    getrandom::getrandom(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
    let name = path.with_file_name(format!(".dbreeze-{:032x}.tmp", u128::from_le_bytes(nonce)));
    let mut options = destination();
    options.read(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_SEQUENTIAL_SCAN
        options.custom_flags(0x0400_0000 | 0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&name)?;
    #[cfg(not(windows))]
    std::fs::remove_file(&name)?;
    Ok(file)
}

struct Pending {
    path: PathBuf,
    existing: Option<File>,
    pages: Vec<Vec<u8>>,
    tail: Option<File>,
}
impl Pending {
    fn open(input: &File, path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let existing = match destination().open(&path) {
            Ok(file) => {
                separate_files(input, &file)?;
                Some(file)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            existing,
            pages: Vec::new(),
            tail: None,
        })
    }

    fn publish(mut self, token: &CancellationToken) -> Result<u64> {
        if let Some(tail) = self.tail.as_mut() {
            tail.rewind()?;
        }
        token.check()?;
        // Never overwrite a file created by another writer during the transform.
        // Cancellation after this point must not interrupt the final copy.
        let mut output = match self.existing {
            Some(file) => file,
            None => destination().create_new(true).open(self.path)?,
        };
        let mut total = 0;
        for page in self.pages {
            output.write_all(&page)?;
            total += page.len() as u64;
        }
        if let Some(mut tail) = self.tail {
            total += io::copy(&mut tail, &mut output)?;
        }
        if output.metadata()?.len() > total {
            output.set_len(total)?;
        }
        Ok(total)
    }
}
impl Write for Pending {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        if let Some(tail) = self.tail.as_mut() {
            return tail.write(data);
        }
        if self.pages.last().is_none_or(|p| p.len() == COPY_BUFFER) {
            if self.pages.len() == MAX_PAGES {
                return self.tail.insert(spill(&self.path)?).write(data);
            }
            self.pages.push(Vec::with_capacity(COPY_BUFFER));
        }
        let page = self.pages.last_mut().unwrap();
        let n = data.len().min(COPY_BUFFER - page.len());
        page.extend_from_slice(&data[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> Result<()> {
        if let Some(tail) = self.tail.as_mut() {
            tail.flush()?;
        }
        Ok(())
    }
}

impl Operation {
    pub(super) fn write_file(
        self,
        input: &mut File,
        path: &Path,
        cancel: Option<&CancellationToken>,
        net8: bool,
    ) -> Result<u64> {
        if cancel.is_none() && matches!(self, Self::Compress(_)) {
            let mut output = destination().create(true).truncate(false).open(path)?;
            separate_files(input, &output)?;
            output.set_len(0)?;
            return self.stream(input, &mut output, &CancellationToken::default());
        }
        let default;
        let token = match cancel {
            Some(t) => t,
            None => {
                default = CancellationToken::default();
                &default
            }
        };
        token.check()?;
        let mut pending = Pending::open(input, path)?;
        match self {
            Self::Decompress(limit) if net8 => net8::decode(input, &mut pending, limit, token)?,
            _ => self.stream(input, &mut pending, token)?,
        };
        pending.publish(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder() -> Result<PathBuf> {
        let mut nonce = [0; 8];
        getrandom::getrandom(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
        let dir =
            Path::new(".artifacts/test").join(format!("br-publish-{}", u64::from_ne_bytes(nonce)));
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn cancellation_before_publish_preserves_destination_and_removes_spill() -> Result<()> {
        let dir = folder()?;
        let source = dir.join("source");
        fs::write(&source, b"source")?;
        let input = File::open(source)?;
        for present in [false, true] {
            let path = dir.join("target");
            if present {
                fs::write(&path, b"previous")?;
            }
            for extra in [0, 1, COPY_BUFFER + 1] {
                let mut pending = Pending::open(&input, &path)?;
                pending.write_all(&vec![1; MAX_PAGES * COPY_BUFFER + extra])?;
                assert_eq!(pending.pages.len(), MAX_PAGES);
                assert_eq!(pending.tail.is_some(), extra != 0);
                let token = CancellationToken::default();
                token.cancel();
                assert_eq!(
                    pending.publish(&token).unwrap_err().kind(),
                    io::ErrorKind::Interrupted
                );
                assert_eq!(path.try_exists()?, present);
                if present {
                    assert_eq!(fs::read(&path)?, b"previous");
                }
                assert_eq!(fs::read_dir(&dir)?.count(), 1 + usize::from(present));
            }
        }
        Ok(())
    }

    #[test]
    fn file_created_during_compression_is_not_overwritten() -> Result<()> {
        let dir = folder()?;
        let input = File::create(dir.join("source"))?;
        let path = dir.join("target");
        let mut pending = Pending::open(&input, &path)?;
        pending.write_all(b"staged")?;
        fs::write(&path, b"concurrent")?;
        assert_eq!(
            pending
                .publish(&CancellationToken::default())
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path)?, b"concurrent");
        Ok(())
    }
}
