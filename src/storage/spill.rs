//! Private, disposable backing for local drafts and overwritten snapshot pages.
//! Never a DBreeze participant. A block stays immutable until its last reader.
use crate::{Result, check, invalid};
use std::{
    fs::{File, OpenOptions},
    io::{self, ErrorKind},
    path::Path,
    sync::{Arc, Mutex},
};

pub(crate) const CHUNK: usize = 1 << 20;

#[derive(Default)]
struct Slots {
    end: u64,
    free: [Vec<u64>; CHUNK.ilog2() as usize + 1],
}

pub(crate) struct Store {
    file: File,
    slots: Mutex<Slots>,
}

pub(super) fn private_file(table: &Path) -> Result<File> {
    let mut nonce = [0; 16];
    getrandom::getrandom(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
    let name = table.with_file_name(format!(".dbreeze-{:032x}.tmp", u128::from_le_bytes(nonce)));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_DELETE_ON_CLOSE. No other handle may reopen this file.
        options.share_mode(0).custom_flags(0x0400_0000);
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

impl Store {
    pub fn open(table: &Path) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            file: private_file(table)?,
            slots: Mutex::default(),
        }))
    }

    pub fn put(self: &Arc<Self>, mut bytes: &[u8]) -> Result<Block> {
        let len = bytes.len();
        check((1..=CHUNK).contains(&len), "invalid draft block size")?;
        let capacity = len.next_power_of_two();
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| invalid("draft slots poisoned"))?;
        let offset = match slots.free[capacity.ilog2() as usize].pop() {
            Some(offset) => offset,
            None => {
                let offset = slots.end;
                slots.end = offset
                    .checked_add(capacity as u64)
                    .ok_or_else(|| invalid("draft too large"))?;
                offset
            }
        };
        drop(slots);
        let slot = Slot {
            store: self.clone(),
            offset,
            len,
        };
        let mut pos = offset;
        while !bytes.is_empty() {
            #[cfg(windows)]
            let result = std::os::windows::fs::FileExt::seek_write(&self.file, bytes, pos);
            #[cfg(unix)]
            let result = std::os::unix::fs::FileExt::write_at(&self.file, bytes, pos);
            match result {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                n => {
                    let n = n?;
                    pos += n as u64;
                    bytes = &bytes[n..];
                }
            }
        }
        Ok(Block(Arc::new(slot)))
    }
}

struct Slot {
    store: Arc<Store>,
    offset: u64,
    len: usize,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut slots = self.store.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots.free[self.len.next_power_of_two().ilog2() as usize].push(self.offset);
    }
}

#[derive(Clone)]
pub(crate) struct Block(Arc<Slot>);

impl Block {
    pub fn len(&self) -> usize {
        self.0.len
    }

    pub fn read(&self, start: usize, mut dst: &mut [u8]) -> Result<()> {
        check(
            start <= self.len() && dst.len() <= self.len() - start,
            "invalid draft read",
        )?;
        let mut pos = self.0.offset + start as u64;
        let file = &self.0.store.file;
        while !dst.is_empty() {
            #[cfg(windows)]
            let result = std::os::windows::fs::FileExt::seek_read(file, dst, pos);
            #[cfg(unix)]
            let result = std::os::unix::fs::FileExt::read_at(file, dst, pos);
            match result {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                n => {
                    let n = n?;
                    pos += n as u64;
                    dst = &mut dst[n..];
                }
            }
        }
        Ok(())
    }
}
