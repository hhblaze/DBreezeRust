//! DBreeze Brotli exchanges. The _net8 adapters close one caller stream.
//! Decompression requires an explicit output limit, including on file paths.
use crate::{Result, check, invalid};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Poll, Waker},
};
mod codes;
mod net8;
mod optimal;
mod output;
mod smallest;

const BUFFER: usize = 64 * 1024;
// Windows .NET 8 FileStream.CopyToAsync uses a pooled read buffer.
const COPY_BUFFER: usize = 128 * 1024;
#[derive(Clone, Copy, Debug, Default)]
pub enum CompressionLevel {
    #[default]
    Optimal,
    Fastest,
    NoCompression,
    SmallestSize,
}
impl CompressionLevel {
    fn quality(self) -> u32 {
        match self {
            Self::Optimal => 4,
            Self::Fastest => 1,
            Self::NoCompression => 0,
            Self::SmallestSize => 11,
        }
    }
}
/// When the CLR file adapters may discard the contents of an existing output.
/// Both modes check that the source and destination are distinct files first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrotliFileMode {
    /// Validate before touching the destination. Stage decompression and
    /// cancellable compression until the final cancellation check (1.144).
    #[default]
    PreserveOnEarlyError,
    /// Historical File.Create replay. Opening the destination clears it
    /// even if the level is invalid or cancellation was already requested.
    Create,
}

/// Share a clone with the caller to cancel between reads and writes.
#[derive(Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);
impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Brotli operation cancelled",
            ))
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy)]
enum Operation {
    Compress(CompressionLevel),
    Decompress(u64),
}
struct Input<'a, R>(&'a mut R, &'a CancellationToken);
impl<R: Read> Read for Input<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        // The Brotli reader retries Interrupted. Stop supplying input and
        // translate the result to Interrupted outside the decoder.
        if self.1.is_cancelled() {
            return Ok(0);
        }
        let n = self.0.read(buf)?;
        check(n <= buf.len(), "invalid Brotli stream read count")?;
        Ok(n)
    }
}

// The low-level pump retries short writes. Convert a stalled writer into
// WriteZero and check cancellation before publishing each chunk.
struct Output<'a, W>(&'a mut W, &'a CancellationToken);
impl<W: Write> Write for Output<'_, W> {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        // The Brotli I/O wrapper retries Interrupted. Stop its loop here
        // and restore Interrupted at the public API boundary.
        if self.1.is_cancelled() {
            return Err(io::Error::other("Brotli cancelled"));
        }
        let n = self.0.write(buf)?;
        if n == 0 && !buf.is_empty() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        check(n <= buf.len(), "invalid Brotli stream write count")?;
        Ok(n)
    }
    fn flush(&mut self) -> Result<()> {
        if self.1.is_cancelled() {
            return Err(io::Error::other("Brotli cancelled"));
        }
        self.0.flush()
    }
}
fn write_chunk(writer: &mut impl Write, buf: &[u8], cancel: &CancellationToken) -> Result<()> {
    let result = Output(writer, cancel).write_all(buf);
    cancel.check()?;
    result
}
fn transfer(
    mut reader: impl Read,
    writer: &mut impl Write,
    limit: u64,
    cancel: &CancellationToken,
) -> Result<u64> {
    let mut buffer = vec![0; BUFFER];
    let mut total = 0u64;
    loop {
        cancel.check()?;
        let next = reader.read(&mut buffer);
        cancel.check()?;
        let n = next?;
        if n == 0 {
            break;
        }
        check(n as u64 <= limit - total, "Brotli output limit exceeded")?;
        cancel.check()?;
        write_chunk(writer, &buffer[..n], cancel)?;
        total += n as u64;
    }
    cancel.check()?;
    writer.flush()?;
    Ok(total)
}
// Quality 4 accumulates a meta-block before emitting output. Keep at
// most one MiB of lookahead, then replay that prefix to the regular
// H4 encoder. Only a single large write (array or MemoryStream) selects H54.
fn optimal_stream(
    src: &mut impl Read,
    dst: &mut impl Write,
    cancel: &CancellationToken,
) -> Result<u64> {
    let mut buffer = vec![0; COPY_BUFFER];
    let mut filled = 0;
    while filled < optimal::LIMIT {
        if buffer.len() == filled {
            buffer.resize((filled * 2).min(optimal::LIMIT), 0);
        }
        let end = buffer.len().min(filled + COPY_BUFFER);
        cancel.check()?;
        let read = src.read(&mut buffer[filled..end]);
        cancel.check()?;
        let n = match read {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        check(n <= end - filled, "invalid Brotli stream read count")?;
        if n == 0 {
            let encoded = optimal::compress(&buffer[..filled], cancel)?;
            for chunk in encoded.chunks(BUFFER) {
                cancel.check()?;
                write_chunk(dst, chunk, cancel)?;
            }
            cancel.check()?;
            dst.flush()?;
            return Ok(encoded.len() as u64);
        }
        filled += n;
    }
    let mut replay = io::Cursor::new(buffer).chain(src);
    optimal::encode(&mut replay, dst, 0, cancel)
}

fn encode_stream(
    src: &mut impl Read,
    dst: &mut impl Write,
    level: CompressionLevel,
    cancel: &CancellationToken,
) -> Result<u64> {
    let mut input = Input(src, cancel);
    // Start every read at offset zero, even after a short read.
    // Filling a partial buffer on the next call changes Brotli
    // boundaries for Fastest and NoCompression.
    use brotli::enc::{BrotliCompressCustomAlloc, BrotliEncoderParams, StandardAlloc};
    let params = BrotliEncoderParams {
        quality: level.quality() as i32,
        lgwin: 22,
        ..Default::default()
    };
    let written = BrotliCompressCustomAlloc(
        &mut input,
        &mut Output(dst, cancel),
        &mut vec![0; COPY_BUFFER],
        &mut vec![0; BUFFER],
        &params,
        StandardAlloc::default(),
    );
    cancel.check()?;
    let count = written?;
    dst.flush()?;
    Ok(count as u64)
}
impl Operation {
    fn stream(
        self,
        src: &mut impl Read,
        dst: &mut impl Write,
        cancel: &CancellationToken,
    ) -> Result<u64> {
        cancel.check()?;
        match self {
            Self::Compress(CompressionLevel::Optimal) => optimal_stream(src, dst, cancel),
            Self::Compress(CompressionLevel::SmallestSize) => smallest::encode(src, dst, cancel),
            Self::Compress(level) => encode_stream(src, dst, level, cancel),
            Self::Decompress(limit) => transfer(
                brotli::Decompressor::new(Input(src, cancel), BUFFER),
                dst,
                limit,
                cancel,
            ),
        }
    }
    fn bytes(self, mut src: &[u8], cancel: &CancellationToken) -> Result<Vec<u8>> {
        if let Self::Compress(level) = self {
            // MemoryStream supplies the complete input to Brotli in one write.
            // Chunk boundaries change the low-quality encoders' history.
            cancel.check()?;
            if matches!(level, CompressionLevel::Optimal) {
                return optimal::compress(src, cancel);
            }
            if matches!(level, CompressionLevel::SmallestSize) {
                let mut out = Vec::new();
                smallest::encode(&mut src, &mut out, cancel)?;
                return Ok(out);
            }
            let mut writer = brotli::CompressorWriter::new(Vec::new(), BUFFER, level.quality(), 22);
            writer.write_all(src)?;
            let bytes = writer.into_inner();
            cancel.check()?;
            return Ok(bytes);
        }
        let mut out = Vec::new();
        self.stream(&mut src, &mut out, cancel)?;
        Ok(out)
    }
    fn file(self, src: &Path, dst: &Path, cancel: Option<&CancellationToken>) -> Result<u64> {
        if let Some(token) = cancel {
            token.check()?;
        }
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(1); // FILE_SHARE_READ excludes writing a second hard link
        }
        let mut input = opts.open(src)?;
        check(
            input.metadata()?.is_file(),
            "Brotli input must be a regular file",
        )?;
        self.write_file(&mut input, dst, cancel, false)
    }
}
fn separate_files(input: &File, output: &File) -> Result<()> {
    let dst = output.metadata()?;
    check(dst.is_file(), "Brotli output must be a regular file")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let src = input.metadata()?;
        check(
            (src.dev(), src.ino()) != (dst.dev(), dst.ino()),
            "Brotli source equals destination",
        )?;
    }
    #[cfg(not(unix))]
    let _ = input;
    Ok(())
}

// Keep blocking codecs off the executor. A completed result is published
// before waking. Never invoke a waker while the completion mutex is held.
async fn offload<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let state = Arc::new(Mutex::new((None, None::<Waker>)));
    let worker = state.clone();
    std::thread::Builder::new()
        .name("dbreeze-brotli".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                .unwrap_or_else(|_| Err(io::Error::other("Brotli worker panicked")));
            let wake = {
                let mut slot = worker.lock().unwrap_or_else(|e| e.into_inner());
                slot.0 = Some(result);
                slot.1.take()
            };
            if let Some(w) = wake {
                w.wake();
            }
        })?;
    std::future::poll_fn(move |cx| {
        let Ok(mut slot) = state.lock() else {
            return Poll::Ready(Err(invalid("Brotli completion poisoned")));
        };
        if let Some(result) = slot.0.take() {
            Poll::Ready(result)
        } else {
            slot.1 = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await
}

pub struct CompressionBrotli;
impl CompressionBrotli {
    pub fn compress_bytes(bytes: &[u8], level: CompressionLevel) -> Result<Vec<u8>> {
        Operation::Compress(level).bytes(bytes, &CancellationToken::default())
    }
    pub fn decompress_bytes(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
        Operation::Decompress(limit as u64).bytes(bytes, &CancellationToken::default())
    }
    pub fn compress_stream(
        src: &mut impl Read,
        dst: &mut impl Write,
        level: CompressionLevel,
    ) -> Result<u64> {
        Operation::Compress(level).stream(src, dst, &CancellationToken::default())
    }
    pub fn decompress_stream(src: &mut impl Read, dst: &mut impl Write, limit: u64) -> Result<u64> {
        Operation::Decompress(limit).stream(src, dst, &CancellationToken::default())
    }
    /// Overwrites the destination. A failed operation may leave a partial file.
    pub fn compress_file(
        src: impl AsRef<Path>,
        dst: impl AsRef<Path>,
        level: CompressionLevel,
    ) -> Result<u64> {
        Operation::Compress(level).file(src.as_ref(), dst.as_ref(), None)
    }
    pub fn decompress_file(
        src: impl AsRef<Path>,
        dst: impl AsRef<Path>,
        limit: u64,
    ) -> Result<u64> {
        Operation::Decompress(limit).file(src.as_ref(), dst.as_ref(), None)
    }
    pub async fn compress_bytes_async(
        bytes: Vec<u8>,
        level: CompressionLevel,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>> {
        offload(move || Operation::Compress(level).bytes(&bytes, &cancel)).await
    }
    pub async fn decompress_bytes_async(
        bytes: Vec<u8>,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>> {
        offload(move || Operation::Decompress(limit as u64).bytes(&bytes, &cancel)).await
    }
    pub async fn compress_file_async(
        src: impl AsRef<Path>,
        dst: impl AsRef<Path>,
        level: CompressionLevel,
        cancel: CancellationToken,
    ) -> Result<u64> {
        let (src, dst) = (src.as_ref().to_owned(), dst.as_ref().to_owned());
        offload(move || Operation::Compress(level).file(&src, &dst, Some(&cancel))).await
    }
    pub async fn decompress_file_async(
        src: impl AsRef<Path>,
        dst: impl AsRef<Path>,
        limit: u64,
        cancel: CancellationToken,
    ) -> Result<u64> {
        let (src, dst) = (src.as_ref().to_owned(), dst.as_ref().to_owned());
        offload(move || Operation::Decompress(limit).file(&src, &dst, Some(&cancel))).await
    }
    /// Move the streams to a worker and return the writer on success.
    pub async fn compress_stream_async<W: Write + Send + 'static>(
        mut src: impl Read + Send + 'static,
        mut dst: W,
        level: CompressionLevel,
        cancel: CancellationToken,
    ) -> Result<W> {
        offload(move || {
            Operation::Compress(level).stream(&mut src, &mut dst, &cancel)?;
            Ok(dst)
        })
        .await
    }
    pub async fn decompress_stream_async<W: Write + Send + 'static>(
        mut src: impl Read + Send + 'static,
        mut dst: W,
        limit: u64,
        cancel: CancellationToken,
    ) -> Result<W> {
        offload(move || {
            Operation::Decompress(limit).stream(&mut src, &mut dst, &cancel)?;
            Ok(dst)
        })
        .await
    }
}
