//! Ordered scratch for large batches and independent reconstruction.
//! Local disk only. Scratch never participates in recovery.
use super::{CORRUPT, INVALID, Result, invalid, require};
use crate::Transaction;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const FAN_IN: usize = 8;
pub(super) type Entry = (Vec<u8>, Vec<u8>);
pub(super) type Stream<'a> = Box<dyn Iterator<Item = Result<Entry>> + 'a>;

struct Run {
    file: File,
    level: usize,
    index: Vec<(Vec<u8>, u64)>,
    end: u64,
}

// Independent cursor positions allow a posting scan, a lengths lookup and
// another term scan to interleave on the same transaction-owner thread.
struct Window<'a>(&'a File, u64);
impl Read for Window<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.seek(SeekFrom::Start(self.1))?;
        let n = self.0.read(buf)?;
        self.1 += n as u64;
        Ok(n)
    }
}

fn scratch(folder: &Path) -> Result<File> {
    let mut nonce = [0; 16];
    getrandom::getrandom(&mut nonce).map_err(|e| std::io::Error::other(e.to_string()))?;
    let path = folder.join(format!(
        ".dbreeze-bm25-{:032x}.tmp",
        u128::from_le_bytes(nonce)
    ));
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0).custom_flags(0x0400_0000 | 0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(&path)?;
    #[cfg(not(windows))]
    std::fs::remove_file(path)?;
    Ok(file)
}

impl Run {
    fn write(
        folder: &Path,
        level: usize,
        indexed: bool,
        rows: impl Iterator<Item = Result<Entry>>,
    ) -> Result<Self> {
        let mut file = scratch(folder)?;
        let mut index = vec![];
        let mut end = 0;
        let mut next = 0;
        {
            let mut out = BufWriter::with_capacity(65536, &mut file);
            for item in rows {
                let (k, v) = item?;
                if indexed && end >= next {
                    index.push((k.clone(), end));
                    next = end + 8192;
                }
                end += 8 + (k.len() + v.len()) as u64;
                for part in [k, v] {
                    let len = u32::try_from(part.len()).map_err(|_| invalid(INVALID))?;
                    out.write_all(&len.to_le_bytes())?;
                    out.write_all(&part)?;
                }
            }
            out.flush()?;
        }
        Ok(Self {
            file,
            level,
            index,
            end,
        })
    }

    fn stream(&self) -> Result<Stream<'_>> {
        self.stream_from(&[])
    }

    fn stream_from(&self, key: &[u8]) -> Result<Stream<'_>> {
        let i = self.index.partition_point(|(k, _)| k.as_slice() <= key);
        let pos = if i == 0 { 0 } else { self.index[i - 1].1 };
        let mut left = self.end - pos;
        let mut input = BufReader::with_capacity(
            if key.is_empty() { 65536 } else { 8192 },
            Window(&self.file, pos),
        );
        Ok(Box::new(std::iter::from_fn(move || {
            if left == 0 {
                return None;
            }
            let mut read = || -> Result<Vec<u8>> {
                let mut len = [0; 4];
                input.read_exact(&mut len)?;
                let n = u32::from_le_bytes(len) as u64;
                require(n + 4 <= left && n <= 1 << 30, CORRUPT)?;
                left -= n + 4;
                let mut bytes = vec![0; n as usize];
                input.read_exact(&mut bytes)?;
                Ok(bytes)
            };
            Some((|| Ok((read()?, read()?)))())
        })))
    }
}

// Input order is oldest to newest. Consume all copies of an equal key.
fn merge<'a>(inputs: Vec<Stream<'a>>) -> Stream<'a> {
    let mut streams: Vec<_> = inputs.into_iter().map(Iterator::peekable).collect();
    Box::new(std::iter::from_fn(move || {
        let mut key: Option<Vec<u8>> = None;
        for stream in &mut streams {
            match stream.peek() {
                Some(Ok((k, _))) if key.as_ref().is_none_or(|x| k < x) => key = Some(k.clone()),
                Some(Err(_)) => return stream.next(),
                _ => {}
            }
        }
        let key = key?;
        let mut result = None;
        for stream in &mut streams {
            if matches!(stream.peek(),Some(Ok((k,_))) if *k==key) {
                result = stream.next();
            }
        }
        result
    }))
}

pub(super) struct Runs {
    folder: Option<PathBuf>,
    limit: usize,
    runs: Vec<Run>,
    tail: BTreeMap<Vec<u8>, Vec<u8>>,
    bytes: usize,
    indexed: bool,
}
impl Runs {
    pub fn new(tx: &Transaction<'_>, table: &str) -> Result<Self> {
        let state = tx.engine.lock()?;
        Ok(Self::at(
            state.bm25_folder(table)?,
            state.bm25_sort_buffer_size,
        ))
    }
    fn at(folder: Option<PathBuf>, limit: usize) -> Self {
        Self {
            folder,
            limit,
            runs: vec![],
            tail: BTreeMap::new(),
            bytes: 0,
            indexed: false,
        }
    }
    pub fn empty_like(&self) -> Self {
        Self::at(self.folder.clone(), self.limit)
    }
    pub fn overlay(&self) -> Self {
        let mut result = self.empty_like();
        result.indexed = true;
        result
    }
    // The derived records of a multi-chunk read can be larger than its input.
    pub fn needs_overlay(&self, chunk: usize, chunk_bytes: usize) -> bool {
        self.folder.is_some()
            && (!self.runs.is_empty() || self.tail.len() > chunk || self.bytes >= chunk_bytes)
    }
    pub fn find(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        if let Some(v) = self.tail.get(key) {
            return Ok(Some(v.clone()));
        }
        for run in self.runs.iter().rev() {
            if run.index.first().is_some_and(|(k, _)| k.as_slice() > key) {
                continue;
            }
            for item in run.stream_from(key)? {
                let (k, v) = item?;
                match k.as_slice().cmp(key) {
                    std::cmp::Ordering::Less => continue,
                    std::cmp::Ordering::Equal => return Ok(Some(v)),
                    std::cmp::Ordering::Greater => break,
                }
            }
        }
        Ok(None)
    }
    pub fn prefix(&self, key: &[u8]) -> Result<Stream<'_>> {
        let mut streams = Vec::<Stream<'_>>::new();
        for run in &self.runs {
            let from = key.to_vec();
            let iter = run
                .stream_from(key)?
                .skip_while(move |r| r.as_ref().is_ok_and(|(k, _)| k < &from));
            let prefix = key.to_vec();
            streams.push(Box::new(iter.take_while(move |r| {
                r.as_ref().is_ok_and(|(k, _)| k.starts_with(&prefix)) || r.is_err()
            })));
        }
        let prefix = key.to_vec();
        streams.push(Box::new(
            self.tail
                .range(key.to_vec()..)
                .take_while(move |(k, _)| k.starts_with(&prefix))
                .map(|(k, v)| Ok((k.clone(), v.clone()))),
        ));
        Ok(merge(streams))
    }
    pub fn is_empty(&self) -> bool {
        self.tail.is_empty() && self.runs.is_empty()
    }
    pub fn put(&mut self, k: Vec<u8>, v: Vec<u8>) -> Result<()> {
        self.bytes += v.len();
        let overhead = k.len() + 96;
        if let Some(old) = self.tail.insert(k, v) {
            self.bytes -= old.len();
        } else {
            self.bytes += overhead;
        }
        if self.folder.is_some() && self.bytes >= self.limit {
            self.flush()?;
        }
        Ok(())
    }
    // A validated call is attached only after all fallible I/O. A failed
    // enumerator, validation or spill leaves earlier edits readable.
    pub fn append(&mut self, other: Self) -> Result<()> {
        if self.is_empty() {
            *self = other;
            return Ok(());
        }
        if self.folder.is_some()
            && (!other.runs.is_empty() || self.bytes + other.bytes >= self.limit)
        {
            self.flush()?;
            if !other.runs.is_empty() {
                // Attach a whole large call as one chronological unit. This
                // keeps tier compaction effective across arbitrary batch sizes.
                let next = Run::write(
                    self.folder.as_ref().unwrap(),
                    0,
                    self.indexed,
                    other.rows()?,
                )?;
                self.runs.push(next);
                return Ok(());
            }
        }
        for (k, v) in other.tail {
            self.put(k, v)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        let folder = self.folder.as_ref().unwrap();
        if !self.tail.is_empty() {
            let run = Run::write(
                folder,
                0,
                self.indexed,
                self.tail.iter().map(|(k, v)| Ok((k.clone(), v.clone()))),
            )?;
            self.runs.push(run);
            self.tail.clear();
            self.bytes = 0;
        }
        // Tiered compaction keeps the number of open streams logarithmic.
        while self.runs.len() >= FAN_IN {
            let i = self.runs.len() - FAN_IN;
            let level = self.runs[i].level;
            if self.runs[i..].iter().any(|r| r.level != level) {
                break;
            }
            let input = self.runs[i..]
                .iter()
                .map(Run::stream)
                .collect::<Result<_>>()?;
            let merged = Run::write(folder, level + 1, self.indexed, merge(input))?;
            self.runs.truncate(i);
            self.runs.push(merged);
        }
        Ok(())
    }
    pub fn rows(&self) -> Result<Stream<'_>> {
        let tail: Stream<'_> = Box::new(self.tail.iter().map(|(k, v)| Ok((k.clone(), v.clone()))));
        if self.runs.is_empty() {
            return Ok(tail);
        }
        let mut streams = self
            .runs
            .iter()
            .map(Run::stream)
            .collect::<Result<Vec<_>>>()?;
        streams.push(tail);
        Ok(merge(streams))
    }
}
