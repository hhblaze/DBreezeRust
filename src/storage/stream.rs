//! Append full buffers behind the committed table without publishing a root.
//! The exclusive local handle has one writer. Ordinary reads are capped by
//! Snapshot::end. A retained draft can also see these bytes, so we must save
//! them before reusing a rolled-back tail or publishing mutable records.
use super::{
    Disk, Handle, Views, check, hit, invalid,
    spill::{Block, CHUNK, Store},
};
use crate::Result;
use std::{
    collections::BTreeMap,
    io::{Seek, SeekFrom, Write},
    sync::{Arc, OnceLock, Weak},
};

const PAGE: usize = super::PAGE as usize;

struct Region {
    disk: Weak<Disk>,
    saved: OnceLock<Vec<Block>>,
}

impl Drop for Region {
    fn drop(&mut self) {
        // Rollback / Drop of the last live version. A read may still own the
        // lock. In that case the next writer reclaims the reservation instead.
        // A successful prepare has already removed it under the same lock.
        if let Some(disk) = self.disk.upgrade()
            && let Ok(mut views) = disk.io.try_write()
            && let Some(old) = &views.staged
            && std::ptr::eq(old.owner.as_ptr(), self)
            && let Ok(file) = disk.data.local()
            && disk.len().is_ok_and(|n| n == old.end)
            && file.set_len(old.base).is_ok()
        {
            views.staged = None;
        }
    }
}

// Protected by Disk::io. A weak owner lets an ordinary rollback reclaim the
// reservation without ever copying it. Only this exact handle can truncate it.
pub(super) struct Reservation {
    owner: Weak<Region>,
    base: u64,
    end: u64,
}

#[derive(Clone)]
pub(crate) struct Stream {
    region: Arc<Region>,
    len: u64,
    // Keep edits private even if an old dirty reader still has this prefix.
    pages: Arc<BTreeMap<u64, Block>>,
    scratch: Option<Arc<Store>>,
}

impl Reservation {
    fn save(&self, disk: &Disk) -> Result<()> {
        let Some(region) = self.owner.upgrade() else {
            return Ok(());
        };
        if region.saved.get().is_none() {
            let file = Store::open(&disk.path)?;
            let mut blocks = Vec::new();
            let mut buf = vec![0; CHUNK];
            for off in (self.base..self.end).step_by(CHUNK) {
                disk.read_at(off, &mut buf)?;
                blocks.push(file.put(&buf)?);
            }
            region
                .saved
                .set(blocks)
                .map_err(|_| invalid("duplicate draft copy"))?;
        }
        Ok(())
    }
}

impl Views {
    // Called with the disk write lock held, before a different draft can
    // append. Never truncate an unknown file length or a published region.
    pub(super) fn reclaim(&mut self, disk: &Disk, base: u64) -> Result<()> {
        if let Some(old) = &self.staged {
            check(
                old.base == base && disk.len()? == old.end,
                "invalid staged tail",
            )?;
            old.save(disk)?;
            disk.data.local()?.set_len(base)?;
            self.staged = None;
        }
        Ok(())
    }

    pub(super) fn validate(
        &mut self,
        disk: &Disk,
        base: u64,
        stream: Option<&Stream>,
    ) -> Result<()> {
        if let Some(s) = stream.filter(|s| s.len != 0) {
            let active = self
                .staged
                .as_ref()
                .ok_or_else(|| invalid("missing staged tail"))?;
            check(
                active.base == base
                    && active.end == base + s.len
                    && active.owner.as_ptr() == Arc::as_ptr(&s.region)
                    && disk.len()? == active.end,
                "staged tail changed",
            )?;
            if Arc::strong_count(&s.region) > 1 {
                active.save(disk)?;
            }
        } else {
            self.reclaim(disk, base)?;
            check(disk.len()? == base, "table length changed")?;
        }
        Ok(())
    }
}

impl Disk {
    pub(crate) fn can_stream(&self) -> bool {
        // Backup must see data in journal order, never before the marker.
        matches!(self.data, Handle::Local(_))
    }
}

impl Stream {
    pub(crate) fn new(disk: &Arc<Disk>) -> Self {
        Self {
            region: Arc::new(Region {
                disk: Arc::downgrade(disk),
                saved: OnceLock::new(),
            }),
            len: 0,
            pages: Arc::default(),
            scratch: None,
        }
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(crate) fn push(&mut self, disk: &Disk, base: u64, buf: &[u8]) -> Result<()> {
        debug_assert_eq!(buf.len(), CHUNK);
        let mut views = disk.io.write().map_err(|_| invalid("disk lock poisoned"))?;
        let pos = base + self.len;
        if self.len == 0 {
            views.unmap();
            views.reclaim(disk, base)?;
            check(disk.len()? == base, "table length changed")?;
            views.staged = Some(Reservation {
                owner: Arc::downgrade(&self.region),
                base,
                end: base,
            });
        }
        let tail = views
            .staged
            .as_mut()
            .ok_or_else(|| invalid("missing staged tail"))?;
        check(
            tail.end == pos
                && tail.owner.as_ptr() == Arc::as_ptr(&self.region)
                && self.region.saved.get().is_none(),
            "stale staged writer",
        )?;
        let mut data = disk.data.local()?;
        data.seek(SeekFrom::Start(pos))?;
        if let Err(e) = data.write_all(buf) {
            // A short write is not a complete block. Preserve the previous
            // logical end even on an out-of-space error.
            data.set_len(pos)?;
            return Err(e);
        }
        self.len += CHUNK as u64;
        tail.end += CHUNK as u64;
        Ok(())
    }

    pub(crate) fn read(&self, disk: &Disk, base: u64, off: u64, dst: &mut [u8]) -> Result<()> {
        let _guard = disk.io.read().map_err(|_| invalid("disk lock poisoned"))?;
        let start = (off - base) as usize;
        let end = start + dst.len();
        if let Some(saved) = self.region.saved.get() {
            let first = start / CHUNK;
            let blocks = saved
                .get(first..end.div_ceil(CHUNK))
                .ok_or_else(|| invalid("missing saved draft block"))?;
            for (index, block) in blocks.iter().enumerate() {
                let i = first + index;
                let a = start.max(i * CHUNK);
                let b = end.min((i + 1) * CHUNK);
                block.read(a % CHUNK, &mut dst[a - start..b - start])?;
            }
        } else {
            disk.read_at(off, dst)?;
        }
        let first = base + (start / PAGE * PAGE) as u64;
        let stop = off + dst.len() as u64;
        for (&pos, page) in self.pages.range(first..stop) {
            let a = pos.max(off);
            let b = stop.min(pos + PAGE as u64);
            page.read(
                (a - pos) as usize,
                &mut dst[(a - off) as usize..(b - off) as usize],
            )?;
        }
        Ok(())
    }

    // Stage replacements separately so an I/O failure in a later block does
    // not apply the first half of a cross-boundary edit.
    pub(crate) fn replacements(
        &mut self,
        disk: &Disk,
        base: u64,
        off: u64,
        src: &[u8],
    ) -> Result<Vec<(u64, Block)>> {
        if src.is_empty() {
            return Ok(Vec::new());
        }
        if self.scratch.is_none() {
            self.scratch = Some(Store::open(&disk.path)?);
        }
        let file = self.scratch.as_ref().unwrap();
        let mut buf = [0; PAGE];
        let mut pages = Vec::new();
        let start = (off - base) as usize;
        let end = start + src.len();
        for i in start / PAGE..end.div_ceil(PAGE) {
            let pos = base + (i * PAGE) as u64;
            let a = start.max(i * PAGE);
            let b = end.min((i + 1) * PAGE);
            if b - a < PAGE {
                self.read(disk, base, pos, &mut buf)?;
            }
            buf[a - i * PAGE..b - i * PAGE].copy_from_slice(&src[a - start..b - start]);
            pages.push((pos, file.put(&buf)?));
        }
        Ok(pages)
    }

    pub(crate) fn apply(&mut self, pages: Vec<(u64, Block)>) {
        Arc::make_mut(&mut self.pages).extend(pages);
    }

    pub(super) fn write_pages(&self, out: &mut &Handle) -> Result<()> {
        let mut buf = [0; PAGE];
        for (&pos, page) in self.pages.iter() {
            page.read(0, &mut buf)?;
            out.seek(SeekFrom::Start(pos))?;
            out.write_all(&buf)?;
            hit("draft.page");
        }
        Ok(())
    }
}
