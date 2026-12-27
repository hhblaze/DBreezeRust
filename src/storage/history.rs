//! Preimages for old table versions. Even one Row can later open a nested
//! table or follow a block reference, so saving just its value is insufficient.
//! Disk::io excludes every reader while we capture pages. No published data
//! is overwritten until the capture of every live version has succeeded.
use super::{Disk, Handle, PAGE, Page, Patches, spill};
use crate::{Result, cache::Cache, check};
use std::{
    collections::HashMap,
    io::{Seek, SeekFrom, Write},
    sync::{Arc, atomic::Ordering},
};

const SIZE: usize = PAGE as usize;
const PER_VERSION: usize = (1 << 20) / SIZE;
const PER_ENGINE: usize = (4 << 20) / SIZE;
const BATCH: usize = 64;

#[derive(Default)]
pub(super) struct Pages {
    resident: HashMap<u64, Page>,
    charged: Option<Arc<Cache>>,
    archive: Option<Box<Archive>>,
}

impl Drop for Pages {
    fn drop(&mut self) {
        if let Some(cache) = &self.charged {
            cache
                .history_pages
                .fetch_sub(self.resident.len(), Ordering::Relaxed);
        }
    }
}

impl Pages {
    pub(super) fn is_empty(&self) -> bool {
        self.resident.is_empty() && self.archive.is_none()
    }

    pub(super) fn get(&self, start: u64, end: u64) -> Result<Option<Page>> {
        let Some(file) = &self.archive else {
            return Ok(self.resident.get(&start).cloned());
        };
        let Some(offset) = file.offset(start) else {
            return Ok(None);
        };
        let n = (end - start).min(PAGE) as usize;
        let mut page: Page = if n == SIZE {
            Arc::new([0; SIZE])
        } else {
            Arc::from(&[0_u8; SIZE][..n])
        };
        file.file
            .read_at(offset, Arc::get_mut(&mut page).expect("new page"))?;
        Ok(Some(page))
    }

    fn insert(&mut self, disk: &Disk, start: u64, end: u64) -> Result<bool> {
        if self.resident.contains_key(&start) {
            return Ok(true);
        }
        // A remote participant must never create a local file from a server
        // path. Preserve its existing in-memory snapshot behavior.
        let local = !disk.is_remote();
        if local && self.resident.len() >= PER_VERSION {
            return Ok(false);
        }
        let page = disk.page(start, end, None)?;
        if local {
            let used = &disk.cache.history_pages;
            if used.fetch_add(1, Ordering::Relaxed) >= PER_ENGINE {
                used.fetch_sub(1, Ordering::Relaxed);
                return Ok(false);
            }
            self.charged.get_or_insert_with(|| disk.cache.clone());
        }
        self.resident.insert(start, page);
        Ok(true)
    }

    pub(super) fn preserve(&mut self, disk: &Disk, end: u64, patches: &Patches) -> Result<()> {
        // Patches are in file order. Even several thousand adjacent small
        // edits need only one preimage per page, including a partial tail.
        let mut next = 0;
        let mut pages =
            patches
                .iter()
                .take_while(|(off, _)| **off < end)
                .flat_map(|(&off, bytes)| {
                    let first = (off / PAGE * PAGE).max(next);
                    let limit = (off + bytes.len() as u64).min(end);
                    next = next.max(limit.next_multiple_of(PAGE));
                    (first..limit).step_by(SIZE)
                });
        if self.archive.is_none() {
            for start in pages.by_ref() {
                if self.insert(disk, start, end)? {
                    continue;
                }
                // Build privately. On failure every existing page remains
                // readable, including pages from earlier successful commits.
                let mut file = Archive::create(disk, &self.resident)?;
                file.capture(disk, end, std::iter::once(start).chain(pages))?;
                super::hit("history.saved");
                *self = Self {
                    archive: Some(Box::new(file)),
                    resident: HashMap::new(),
                    charged: None,
                };
                return Ok(());
            }
            return Ok(());
        }
        self.archive.as_mut().unwrap().capture(disk, end, pages)
    }
}

// Append only changed pages, regardless of their original offsets. A bucket
// indexes 64 adjacent table pages using one-based packed file positions.
// Four index bytes per page in a dense range, no table-sized allocation on
// the first edit at a high address. DBreeze's 5-byte offsets fit in 28 page bits.
struct Archive {
    file: Handle,
    directory: HashMap<u64, Box<[u32; BATCH]>>,
    count: u32,
}

impl Archive {
    fn create(disk: &Disk, resident: &HashMap<u64, Page>) -> Result<Self> {
        let mut file = Self {
            file: Handle::Local(spill::private_file(&disk.path)?),
            directory: HashMap::new(),
            count: 0,
        };
        // These bytes can predate the current contents of the main file.
        let mut entries: Vec<_> = resident.iter().collect();
        entries.sort_unstable_by_key(|entry| *entry.0);
        for batch in entries.chunks(BATCH) {
            let mut buf = vec![0; batch.len() * SIZE];
            for (dst, (_, page)) in buf.as_chunks_mut::<SIZE>().0.iter_mut().zip(batch) {
                dst[..page.len()].copy_from_slice(page);
            }
            file.append(&buf, batch.iter().map(|(start, _)| **start))?;
        }
        Ok(file)
    }

    fn location(start: u64) -> (u64, usize) {
        let id = start / PAGE;
        (id / BATCH as u64, id as usize % BATCH)
    }

    fn offset(&self, start: u64) -> Option<u64> {
        let (group, slot) = Self::location(start);
        let index = self.directory.get(&group)?[slot].checked_sub(1)?;
        Some(u64::from(index) * PAGE)
    }

    fn append(&mut self, buf: &[u8], starts: impl Iterator<Item = u64>) -> Result<()> {
        check(
            buf.len() / SIZE <= (u32::MAX - self.count) as usize,
            "snapshot file too large",
        )?;
        // Windows positional reads may move the handle's file position.
        // A failed append leaves its partial tail outside the directory.
        let mut out = &self.file;
        out.seek(SeekFrom::Start(u64::from(self.count) * PAGE))?;
        out.write_all(buf)?;
        for start in starts {
            let (group, slot) = Self::location(start);
            self.count += 1;
            self.directory
                .entry(group)
                .or_insert_with(|| Box::new([0; BATCH]))[slot] = self.count;
        }
        Ok(())
    }

    fn capture(&mut self, disk: &Disk, end: u64, pages: impl Iterator<Item = u64>) -> Result<()> {
        let mut buffer = Vec::new();
        let mut starts = [0; BATCH];
        let mut pending = 0;
        for page in pages {
            if self.offset(page).is_some() {
                continue;
            }
            starts[pending] = page;
            pending += 1;
            if pending == BATCH {
                self.copy(disk, end, &starts, &mut buffer)?;
                pending = 0;
            }
        }
        if pending > 0 {
            self.copy(disk, end, &starts[..pending], &mut buffer)?;
        }
        Ok(())
    }

    fn copy(&mut self, disk: &Disk, end: u64, starts: &[u64], buffer: &mut Vec<u8>) -> Result<()> {
        buffer.resize(starts.len() * SIZE, 0);
        let mut a = 0;
        while a < starts.len() {
            let mut b = a + 1;
            while b < starts.len() && starts[b] == starts[b - 1] + PAGE {
                b += 1;
            }
            let n = (end - starts[a]).min(((b - a) * SIZE) as u64) as usize;
            disk.read_at(starts[a], &mut buffer[a * SIZE..a * SIZE + n])?;
            buffer[a * SIZE + n..b * SIZE].fill(0);
            a = b;
        }
        self.append(buffer, starts.iter().copied())
    }
}

#[cfg(test)]
mod tests;
