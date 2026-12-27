//! Public GZipStream behavior, separate from the strict storage codec.
use crate::{Result, check, invalid, utils::FieldError};
use zlib_rs::{Inflate, InflateFlush, Status};
mod deflate;
pub(crate) use deflate::gzip_fastest;

/// .NET 8 GZip_Compress with the optimal level and Windows header.
/// Match the Windows x64 .NET 8 encoder across all supported Rust targets.
pub fn gzip_compress_net8(data: Option<&[u8]>) -> Result<Vec<u8>> {
    let data = data.ok_or(FieldError::NullReference)?;
    Ok(deflate::gzip(data))
}

thread_local! {
    // Inflate::reset(false) resets a raw DEFLATE stream. reset(true)
    // selects zlib framing, so it cannot reset a GZip header parser.
    static RAW: std::cell::RefCell<Inflate> =
        std::cell::RefCell::new(Inflate::new(false, 15));
}

/// DBreeze.Net8 1.145 checks the trailer of every GZip member.
/// Ordinary trailing bytes are ignored. A lone 1F starts a partial header.
/// The size limit applies to the combined output from all members.
pub fn gzip_decompress_net8(data: Option<&[u8]>, limit: usize) -> Result<Option<Vec<u8>>> {
    let mut input = data.ok_or(FieldError::ArgumentNull)?;
    let mut decoded = Vec::new();
    while !input.is_empty() {
        let used = gzip_member(input, &mut decoded, limit)?;
        input = &input[used..];
        check(input != [0x1f], "incomplete GZip header")?;
        if !input.starts_with(&[31, 139]) {
            break;
        }
    }
    Ok((!decoded.is_empty()).then_some(decoded))
}

fn gzip_member(input: &[u8], decoded: &mut Vec<u8>, limit: usize) -> Result<usize> {
    let start = decoded.len();
    // Only the plain ten-byte header can be skipped unconditionally.
    // Always validate CRC32 and ISIZE, including for empty members.
    if input.len() >= 18
        && input.starts_with(&[31, 139, 8, 0])
        && let Ok(Some(consumed)) = RAW.try_with(|cell| {
            let mut reader = cell.try_borrow_mut().ok()?;
            reader.reset(false);
            Some(inflate_member(&mut reader, &input[10..], decoded, limit))
        })
    {
        let end = 10 + consumed?;
        check(
            input[end..].starts_with(&super::trailer(&decoded[start..])),
            "invalid gzip trailer",
        )?;
        return Ok(end + 8);
    }
    // Optional header fields (including FHCRC), nested calls and thread
    // shutdown use a fresh GZip-aware reader.
    inflate_member(&mut Inflate::new(true, 31), input, decoded, limit)
}

fn inflate_member(
    reader: &mut Inflate,
    input: &[u8],
    decoded: &mut Vec<u8>,
    limit: usize,
) -> Result<usize> {
    let start = decoded.len();
    let mut buf = [0u8; 8192];
    loop {
        let size = buf.len().min((limit - decoded.len()).saturating_add(1));
        let at = reader.total_in() as usize;
        let state = reader
            .decompress(&input[at..], &mut buf[..size], InflateFlush::NoFlush)
            .map_err(|_| invalid("corrupt GZip data"))?;
        let next = reader.total_in() as usize;
        let n = reader.total_out() as usize - (decoded.len() - start);
        check(
            n <= limit - decoded.len(),
            "decompressed data exceeds limit",
        )?;
        // At the last chunk avoid doubling a large Vec for a short tail.
        // Never use an untrusted size from the file to reserve memory.
        if state == Status::StreamEnd && input.len() - next <= 8 && decoded.capacity() >= buf.len()
        {
            decoded.reserve_exact(n);
        }
        decoded.extend_from_slice(&buf[..n]);
        if state == Status::StreamEnd {
            return Ok(next);
        }
        check(next != at || n != 0, "incomplete GZip member")?;
    }
}

#[test]
fn nested_decoder_preserves_outer_stream() -> Result<()> {
    let member = super::gzip(&[42; 4_097])?;
    RAW.with(|cell| -> Result<()> {
        let mut reader = cell.borrow_mut();
        reader.reset(false);
        let mut first = [0; 1];
        reader
            .decompress(&member[10..], &mut first, InflateFlush::NoFlush)
            .unwrap();
        assert_eq!(first, [42]);
        let at = reader.total_in() as usize;
        assert!(gzip_decompress_net8(Some(&member), 4_096).is_err());
        let next = super::gzip(b"inner")?;
        assert_eq!(
            gzip_decompress_net8(Some(&next), 5)?.as_deref(),
            Some(&b"inner"[..])
        );
        let mut tail = [0; 4_097];
        assert_eq!(
            reader
                .decompress(&member[10 + at..], &mut tail, InflateFlush::NoFlush)
                .unwrap(),
            Status::StreamEnd
        );
        assert_eq!(reader.total_out(), 4_097);
        assert_eq!(&tail[..4_096], &[42; 4_096]);
        Ok(())
    })
}
