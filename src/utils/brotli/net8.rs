//! DBreeze.Net8 1.144 validation, stream ownership and complete Brotli decoding.
use super::{
    BUFFER, BrotliFileMode, CancellationToken, CompressionBrotli, CompressionLevel, Operation,
    offload, separate_files,
};
use crate::{Result, check, utils::FieldError};
use brotli::{BrotliDecompressStream, BrotliResult, BrotliState, HeapAlloc};
use std::{
    fs::OpenOptions,
    io::{Cursor, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

fn file_name(path: Option<&Path>) -> Result<&Path> {
    let path = path.ok_or(FieldError::ArgumentNull)?;
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes.is_empty() || bytes.contains(&0) {
        return Err(FieldError::Argument.into());
    }
    Ok(path)
}

fn level(value: i32) -> Result<CompressionLevel> {
    Ok(match value {
        0 => CompressionLevel::Optimal,
        1 => CompressionLevel::Fastest,
        2 => CompressionLevel::NoCompression,
        3 => CompressionLevel::SmallestSize,
        _ => return Err(FieldError::Argument.into()),
    })
}

// Only a genuinely empty source can end before the decoder reports success.
pub(super) fn decode(
    mut source: impl Read,
    target: &mut impl Write,
    limit: u64,
    cancel: &CancellationToken,
) -> Result<u64> {
    let mut state = BrotliState::new_strict(
        HeapAlloc::default(),
        HeapAlloc::default(),
        HeapAlloc::default(),
    );
    let mut input = vec![0; BUFFER];
    let mut output = vec![0; BUFFER];
    let (mut offset, mut left, mut total) = (0, 0, 0);
    let mut delivered = 0u64;
    let mut read = true;
    let mut started = false;
    loop {
        cancel.check()?;
        if read {
            offset = 0;
            left = source.read(&mut input)?;
            cancel.check()?;
            check(left <= input.len(), "invalid Brotli stream read count")?;
            if left == 0 {
                check(!started, "incomplete Brotli stream")?;
                return Ok(0);
            }
            started = true;
        }
        let mut available = (limit - delivered)
            .saturating_add(1)
            .min(output.len() as u64) as usize;
        let mut written = 0;
        let status = BrotliDecompressStream(
            &mut left,
            &mut offset,
            &input,
            &mut available,
            &mut written,
            &mut output,
            &mut total,
            &mut state,
        );
        if matches!(status, BrotliResult::ResultFailure) {
            return Err(FieldError::InvalidOperation.into());
        }
        check(
            written as u64 <= limit - delivered,
            "Brotli output limit exceeded",
        )?;
        if written != 0 {
            cancel.check()?;
            super::write_chunk(target, &output[..written], cancel)?;
            delivered += written as u64;
        }
        read = match status {
            BrotliResult::ResultSuccess => return Ok(delivered),
            // A full output buffer can leave decoded bytes in the ring at EOF.
            BrotliResult::NeedsMoreInput => available != 0,
            BrotliResult::NeedsMoreOutput => false,
            BrotliResult::ResultFailure => unreachable!(),
        };
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Encode(i32),
    Decode(u64),
}
impl Mode {
    fn bytes(self, input: Option<&[u8]>, token: &CancellationToken) -> Result<Vec<u8>> {
        match self {
            Self::Encode(code) => Operation::Compress(level(code)?)
                .bytes(input.ok_or(FieldError::NullReference)?, token),
            Self::Decode(limit) => {
                let mut out = Vec::new();
                decode(
                    input.ok_or(FieldError::ArgumentNull)?,
                    &mut out,
                    limit,
                    token,
                )?;
                Ok(out)
            }
        }
    }

    fn streams<R: Read, W: Write>(
        self,
        source: &mut Option<R>,
        target: &mut Option<W>,
        token: &CancellationToken,
    ) -> Result<u64> {
        match self {
            Self::Encode(code) => {
                let operation = Operation::Compress(level(code)?);
                let mut writer = target.take().ok_or(FieldError::ArgumentNull)?;
                let reader = source.as_mut().ok_or(FieldError::NullReference)?;
                operation.stream(reader, &mut writer, token)
            }
            Self::Decode(limit) => {
                let reader = source.take().ok_or(FieldError::ArgumentNull)?;
                let writer = target.as_mut().ok_or(FieldError::ArgumentNull)?;
                decode(reader, writer, limit, token)
            }
        }
    }

    async fn streams_async<R: Read + Send + 'static, W: Write + Send + 'static>(
        self,
        source: &mut Option<R>,
        target: &mut Option<W>,
        token: CancellationToken,
    ) -> Result<u64> {
        let (mut src, mut dst) = (source.take(), target.take());
        let (src, dst, result) = offload(move || {
            let result = self.streams(&mut src, &mut dst, &token);
            Ok((src, dst, result))
        })
        .await?;
        *source = src;
        *target = dst;
        result
    }

    fn file(
        self,
        source: Option<&Path>,
        target: Option<&Path>,
        cancel: Option<&CancellationToken>,
        mode: BrotliFileMode,
    ) -> Result<u64> {
        // In 1.144 opening the source precedes level, cancellation and target checks.
        let source = file_name(source)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let mut input = options.open(source)?;
        check(
            input.metadata()?.is_file(),
            "Brotli input must be a regular file",
        )?;
        if mode == BrotliFileMode::PreserveOnEarlyError {
            let op = match self {
                Self::Encode(code) => Operation::Compress(level(code)?),
                Self::Decode(limit) => Operation::Decompress(limit),
            };
            if let Some(token) = cancel {
                token.check()?;
            }
            return op.write_file(&mut input, file_name(target)?, cancel, true);
        }
        // Historical, explicitly requested File.Create behavior.
        let mut output = options
            .create(true)
            .truncate(false)
            .open(file_name(target)?)?;
        separate_files(&input, &output)?;
        output.set_len(0)?;
        if let Self::Encode(code) = self {
            level(code)?;
            if cancel.is_some_and(CancellationToken::is_cancelled) {
                output.write_all(&[0x3b])?;
                return Err(ErrorKind::Interrupted.into());
            }
        }
        match cancel {
            Some(token) => self.streams(&mut Some(input), &mut Some(output), token),
            None => self.streams(
                &mut Some(input),
                &mut Some(output),
                &CancellationToken::default(),
            ),
        }
    }
}

fn compress_memory<T: AsRef<[u8]>, W: Write>(
    source: &mut Option<Cursor<T>>,
    target: &mut Option<W>,
    code: i32,
    token: &CancellationToken,
) -> Result<u64> {
    let encoder = Operation::Compress(level(code)?);
    let mut dst = target.take().ok_or(FieldError::ArgumentNull)?;
    let src = source.as_mut().ok_or(FieldError::NullReference)?;
    token.check()?;
    let len = src.get_ref().as_ref().len();
    let start = src.position().min(len as u64) as usize;
    if start < len {
        src.set_position(len as u64);
    }
    let encoded = encoder.bytes(&src.get_ref().as_ref()[start..], token)?;
    for chunk in encoded.chunks(BUFFER) {
        token.check()?;
        super::write_chunk(&mut dst, chunk, token)?;
    }
    token.check()?;
    dst.flush()?;
    Ok(encoded.len() as u64)
}

impl CompressionBrotli {
    /// MemoryStream.CopyToAsync presents the remaining bytes as a
    /// single write. This affects the history at qualities zero and one.
    pub fn compress_memory_stream_net8<T: AsRef<[u8]>, W: Write>(
        source: &mut Option<Cursor<T>>,
        target: &mut Option<W>,
        code: i32,
    ) -> Result<u64> {
        compress_memory(source, target, code, &CancellationToken::default())
    }
    /// The original input cursor is restored after awaiting the operation.
    pub async fn compress_memory_stream_async_net8<
        T: AsRef<[u8]> + Send + 'static,
        W: Write + Send + 'static,
    >(
        source: &mut Option<Cursor<T>>,
        target: &mut Option<W>,
        code: i32,
        token: CancellationToken,
    ) -> Result<u64> {
        let (mut src, mut dst) = (source.take(), target.take());
        let (src, dst, result) = offload(move || {
            let result = compress_memory(&mut src, &mut dst, code, &token);
            Ok((src, dst, result))
        })
        .await?;
        *source = src;
        *target = dst;
        result
    }
    /// CompressionLevel is the signed CLR value (0 through 3).
    pub fn compress_bytes_net8(input: Option<&[u8]>, level: i32) -> Result<Vec<u8>> {
        Mode::Encode(level).bytes(input, &CancellationToken::default())
    }
    /// Accept an empty source and require a complete stream for nonempty input.
    pub fn decompress_bytes_net8(input: Option<&[u8]>, limit: usize) -> Result<Vec<u8>> {
        Mode::Decode(limit as u64).bytes(input, &CancellationToken::default())
    }
    pub async fn compress_bytes_async_net8(
        input: Option<Vec<u8>>,
        level: i32,
        token: CancellationToken,
    ) -> Result<Vec<u8>> {
        offload(move || Mode::Encode(level).bytes(input.as_deref(), &token)).await
    }
    pub async fn decompress_bytes_async_net8(
        input: Option<Vec<u8>>,
        limit: usize,
        token: CancellationToken,
    ) -> Result<Vec<u8>> {
        offload(move || Mode::Decode(limit as u64).bytes(input.as_deref(), &token)).await
    }

    /// The compressor takes the output stream. The input stays with the caller.
    pub fn compress_stream_net8<R: Read, W: Write>(
        source: &mut Option<R>,
        target: &mut Option<W>,
        level: i32,
    ) -> Result<u64> {
        Mode::Encode(level).streams(source, target, &CancellationToken::default())
    }
    /// The decompressor takes the input stream. The output stays with the caller.
    pub fn decompress_stream_net8<R: Read, W: Write>(
        source: &mut Option<R>,
        target: &mut Option<W>,
        limit: u64,
    ) -> Result<u64> {
        Mode::Decode(limit).streams(source, target, &CancellationToken::default())
    }
    /// Await the operation to recover the input stream, including on codec errors.
    pub async fn compress_stream_async_net8<R: Read + Send + 'static, W: Write + Send + 'static>(
        source: &mut Option<R>,
        target: &mut Option<W>,
        level: i32,
        token: CancellationToken,
    ) -> Result<u64> {
        Mode::Encode(level)
            .streams_async(source, target, token)
            .await
    }
    /// Await the operation to recover the output stream, including on codec errors.
    pub async fn decompress_stream_async_net8<
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    >(
        source: &mut Option<R>,
        target: &mut Option<W>,
        limit: u64,
        token: CancellationToken,
    ) -> Result<u64> {
        Mode::Decode(limit)
            .streams_async(source, target, token)
            .await
    }

    /// CLR file access opens the input for reading and writing before
    /// validating the level, cancellation and finally the output path.
    pub fn compress_file_net8(
        source: Option<&Path>,
        target: Option<&Path>,
        level: i32,
    ) -> Result<u64> {
        Self::compress_file_with_mode_net8(source, target, level, BrotliFileMode::default())
    }
    /// Choose the file creation semantics explicitly. With `Create`, an invalid
    /// compression level leaves a successfully opened destination empty.
    pub fn compress_file_with_mode_net8(
        source: Option<&Path>,
        target: Option<&Path>,
        level: i32,
        mode: BrotliFileMode,
    ) -> Result<u64> {
        Mode::Encode(level).file(source, target, None, mode)
    }
    /// Rejects invalid or incomplete data before writing the destination.
    pub fn decompress_file_net8(
        source: Option<&Path>,
        target: Option<&Path>,
        limit: u64,
    ) -> Result<u64> {
        Mode::Decode(limit).file(source, target, None, BrotliFileMode::default())
    }
    /// Cancellation before publication preserves the destination or its absence.
    pub async fn compress_file_async_net8(
        source: Option<PathBuf>,
        target: Option<PathBuf>,
        level: i32,
        token: CancellationToken,
    ) -> Result<u64> {
        Self::compress_file_async_with_mode_net8(
            source,
            target,
            level,
            token,
            BrotliFileMode::default(),
        )
        .await
    }
    /// With `Create`, cancellation at entry replaces even an existing output
    /// with the empty Brotli stream if the compression level is valid.
    pub async fn compress_file_async_with_mode_net8(
        source: Option<PathBuf>,
        target: Option<PathBuf>,
        level: i32,
        token: CancellationToken,
        mode: BrotliFileMode,
    ) -> Result<u64> {
        offload(move || {
            Mode::Encode(level).file(source.as_deref(), target.as_deref(), Some(&token), mode)
        })
        .await
    }
    /// Decode to a bounded buffer and a private spill file before publication.
    pub async fn decompress_file_async_net8(
        source: Option<PathBuf>,
        target: Option<PathBuf>,
        limit: u64,
        token: CancellationToken,
    ) -> Result<u64> {
        Self::decompress_file_async_with_mode_net8(
            source,
            target,
            limit,
            token,
            BrotliFileMode::default(),
        )
        .await
    }
    /// Historical `Create` truncates before checking the cancellation token.
    pub async fn decompress_file_async_with_mode_net8(
        source: Option<PathBuf>,
        target: Option<PathBuf>,
        limit: u64,
        token: CancellationToken,
        mode: BrotliFileMode,
    ) -> Result<u64> {
        offload(move || {
            Mode::Decode(limit).file(source.as_deref(), target.as_deref(), Some(&token), mode)
        })
        .await
    }
}
