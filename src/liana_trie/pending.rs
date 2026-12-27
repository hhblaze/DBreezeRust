//! Full unpublished chunks precede the hot append buffer. Logical addresses
//! do not change on spill, including when a header straddles two chunks.
use super::{Table, Tail};
use crate::{
    Result, invalid,
    storage::{
        hit,
        spill::{Block, CHUNK, Store},
    },
};
use std::{io::Write, sync::Arc};

const PAGE: usize = crate::storage::PAGE as usize;

// Avoid copying a whole MiB when e.g. a nested root or a few bytes of
// a previously appended value change. The overlay is allocated lazily.
#[derive(Clone)]
struct Chunk {
    original: Block,
    pages: Option<Arc<[Option<Block>]>>,
}

impl Chunk {
    fn new(original: Block) -> Self {
        Self {
            original,
            pages: None,
        }
    }

    fn read(&self, start: usize, dst: &mut [u8]) -> Result<()> {
        self.original.read(start, dst)?;
        if let Some(pages) = &self.pages {
            let end = start + dst.len();
            for id in start / PAGE..end.div_ceil(PAGE) {
                if let Some(page) = &pages[id] {
                    let a = start.max(id * PAGE);
                    let b = end.min((id + 1) * PAGE);
                    page.read(a % PAGE, &mut dst[a - start..b - start])?;
                }
            }
        }
        Ok(())
    }

    fn patched(&self, file: &Arc<Store>, start: usize, src: &[u8]) -> Result<Self> {
        if src.len() == CHUNK {
            return Ok(Self::new(file.put(src)?));
        }
        let mut out = self.clone();
        let pages = Arc::make_mut(
            out.pages
                .get_or_insert_with(|| vec![None; CHUNK / PAGE].into()),
        );
        let end = start + src.len();
        let mut buf = [0; PAGE];
        for id in start / PAGE..end.div_ceil(PAGE) {
            let a = start.max(id * PAGE);
            let b = end.min((id + 1) * PAGE);
            if b - a < PAGE {
                match &pages[id] {
                    Some(page) => page.read(0, &mut buf)?,
                    None => self.original.read(id * PAGE, &mut buf)?,
                }
            }
            buf[a - id * PAGE..b - id * PAGE].copy_from_slice(&src[a - start..b - start]);
            pages[id] = Some(file.put(&buf)?);
        }
        Ok(out)
    }
}

#[derive(Clone)]
pub(super) struct Prefix {
    file: Arc<Store>,
    chunks: Vec<Chunk>,
}

impl Prefix {
    pub(super) fn copy_to(&self, out: &mut dyn Write) -> Result<()> {
        let mut buf = vec![0; CHUNK];
        for chunk in &self.chunks {
            chunk.read(0, &mut buf)?;
            out.write_all(&buf)?;
            hit("draft.copy");
        }
        Ok(())
    }

    // Publish the block list only after every write succeeds. In particular
    // a failed oversized append must leave the preceding partial chunk intact.
    fn extend(&mut self, buf: &mut Vec<u8>, parts: &[&[u8]]) -> Result<()> {
        let old_len = buf.len();
        buf.reserve_exact(CHUNK - old_len);
        let mut next = Vec::new();
        let mut parts = parts.iter().copied().filter(|s| !s.is_empty());
        let mut part = parts.next().unwrap_or_default();
        while buf.len() < CHUNK && !part.is_empty() {
            let take = (CHUNK - buf.len()).min(part.len());
            buf.extend_from_slice(&part[..take]);
            part = &part[take..];
            if part.is_empty() {
                part = parts.next().unwrap_or_default();
            }
        }
        debug_assert_eq!(buf.len(), CHUNK);
        let first = self.file.put(buf);
        buf.truncate(old_len);
        next.push(first?);
        let mut rest = Vec::new();
        for mut bytes in std::iter::once(part).chain(parts) {
            while !bytes.is_empty() {
                if rest.is_empty() && bytes.len() >= CHUNK {
                    next.push(self.file.put(&bytes[..CHUNK])?);
                    bytes = &bytes[CHUNK..];
                } else {
                    let take = (CHUNK - rest.len()).min(bytes.len());
                    rest.extend_from_slice(&bytes[..take]);
                    bytes = &bytes[take..];
                    if rest.len() == CHUNK {
                        next.push(self.file.put(&rest)?);
                        rest.clear();
                    }
                }
            }
        }
        self.chunks.extend(next.into_iter().map(Chunk::new));
        buf.clear();
        buf.extend_from_slice(&rest);
        hit("draft.spill");
        Ok(())
    }
}

impl Table {
    fn prefix_start(&self) -> u64 {
        self.base + self.stream.as_ref().map_or(0, |s| s.len())
    }

    pub(super) fn buffer_start(&self) -> u64 {
        self.prefix_start()
            + self
                .prefix
                .as_ref()
                .map_or(0, |p| p.chunks.len() as u64 * CHUNK as u64)
    }

    pub(super) fn append_pending<const N: usize>(&mut self, parts: [&[u8]; N]) -> Result<()> {
        let incoming = parts.iter().map(|p| p.len()).sum::<usize>();
        if self.tail.len() + incoming > CHUNK
            && let Some(disk) = &self.disk
            && !disk.is_remote()
        {
            let Tail::Flat(buf) = Arc::make_mut(&mut self.tail) else {
                return Err(invalid("non-contiguous disk buffer"));
            };
            // Only one complete block can be written by a small append. A
            // multi-block value still uses the atomic private spill path.
            if self.prefix.is_none()
                && incoming <= CHUNK
                && (self.tree.is_some() || self.stream.is_some())
                && disk.can_stream()
            {
                let old = buf.len();
                buf.reserve_exact(CHUNK - old);
                for part in parts {
                    buf.extend_from_slice(&part[..part.len().min(CHUNK - buf.len())]);
                }
                let stream = self
                    .stream
                    .get_or_insert_with(|| Box::new(crate::storage::stream::Stream::new(disk)));
                let result = stream.push(disk, self.base, buf);
                buf.truncate(old);
                result?;
                buf.clear();
                let mut skip = CHUNK - old;
                for part in parts {
                    let n = skip.min(part.len());
                    buf.extend_from_slice(&part[n..]);
                    skip -= n;
                }
                hit("draft.stream");
                return Ok(());
            }
            if self.prefix.is_none() {
                let file = Store::open(&disk.path)?;
                self.prefix = Some(Arc::new(Prefix {
                    file,
                    chunks: Vec::new(),
                }));
            }
            Arc::make_mut(self.prefix.as_mut().expect("installed prefix")).extend(buf, &parts)?;
        } else {
            Arc::make_mut(&mut self.tail).append(parts, self.disk.is_none());
        }
        Ok(())
    }

    pub(super) fn read_pending(&self, off: u64, n: usize) -> Result<Vec<u8>> {
        let start = self.buffer_start();
        if off >= start {
            return Ok(self.tail.read((off - start) as usize, n));
        }
        let mut result = vec![0; n];
        let mut dst = result.as_mut_slice();
        let prefix_start = self.prefix_start();
        let mut off = off;
        if off < prefix_start {
            let take = n.min((prefix_start - off) as usize);
            self.stream.as_ref().unwrap().read(
                self.disk.as_ref().unwrap(),
                self.base,
                off,
                &mut dst[..take],
            )?;
            dst = &mut dst[take..];
            off += take as u64;
            if dst.is_empty() {
                return Ok(result);
            }
        }
        let mut at = (off - prefix_start) as usize;
        let Some(prefix) = self.prefix.as_ref() else {
            dst.copy_from_slice(&self.tail.contiguous(0)[..dst.len()]);
            return Ok(result);
        };
        while !dst.is_empty() && at / CHUNK < prefix.chunks.len() {
            let take = dst.len().min(CHUNK - at % CHUNK);
            prefix.chunks[at / CHUNK].read(at % CHUNK, &mut dst[..take])?;
            at += take;
            dst = &mut dst[take..];
        }
        if !dst.is_empty() {
            dst.copy_from_slice(&self.tail.contiguous(0)[..dst.len()]);
        }
        Ok(result)
    }

    pub(super) fn patch_pending(&mut self, off: u64, mut src: &[u8]) -> Result<()> {
        let start = self.buffer_start();
        if off >= start {
            Arc::make_mut(&mut self.tail).patch((off - start) as usize, src);
            return Ok(());
        }
        let prefix_start = self.prefix_start();
        if off < prefix_start {
            let take = src.len().min((prefix_start - off) as usize);
            let pages = self.stream.as_mut().unwrap().replacements(
                self.disk.as_ref().unwrap(),
                self.base,
                off,
                &src[..take],
            )?;
            if take < src.len() {
                self.patch_pending(prefix_start, &src[take..])?;
            }
            self.stream.as_mut().unwrap().apply(pages);
            return Ok(());
        }
        let prefix = Arc::make_mut(self.prefix.as_mut().expect("address in prefix"));
        let mut at = (off - prefix_start) as usize;
        let first = at / CHUNK;
        let mut replacements = Vec::new();
        while !src.is_empty() && at / CHUNK < prefix.chunks.len() {
            let i = at % CHUNK;
            let take = src.len().min(CHUNK - i);
            replacements.push(prefix.chunks[at / CHUNK].patched(&prefix.file, i, &src[..take])?);
            at += take;
            src = &src[take..];
        }
        for (old, new) in prefix.chunks[first..].iter_mut().zip(replacements) {
            *old = new;
        }
        if !src.is_empty() {
            Arc::make_mut(&mut self.tail).patch(0, src);
        }
        Ok(())
    }
}
