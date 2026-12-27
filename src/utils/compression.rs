//! Independent gzip members for DBreeze values. Only the codec workspaces
//! survive a call, never a caller's output Vec or a reference to the input.
use crate::{Result, check, invalid};
mod net8;
use flate2::{Compression, Crc, Decompress, FlushDecompress, Status, write::DeflateEncoder};
pub(crate) use net8::gzip_fastest;
pub use net8::{gzip_compress_net8, gzip_decompress_net8};
use std::cell::RefCell;
use std::io::{Read, Write};

thread_local! {
    static ENCODER: RefCell<DeflateEncoder<Vec<u8>>> =
        RefCell::new(DeflateEncoder::new(Vec::new(), Compression::fast()));
    static DECODER: RefCell<Decompress> = RefCell::new(Decompress::new(false));
}

// Same RFC 1952 header as GzEncoder with fast compression, no options,
// zero timestamp and an unspecified operating system.
const HEADER: [u8; 10] = [31, 139, 8, 0, 0, 0, 0, 0, 4, 255];

fn trailer(bytes: &[u8]) -> [u8; 8] {
    let mut crc = Crc::new();
    crc.update(bytes);
    let mut result = [0; 8];
    result[..4].copy_from_slice(&crc.sum().to_le_bytes());
    result[4..].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    result
}

/// Compress one self-contained gzip member at the fast compression level.
pub fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    ENCODER
        .try_with(|encoder| {
            let mut writer = encoder.borrow_mut();
            let target = writer.get_mut();
            target.reserve(data.len().min(4096) + 32);
            target.extend_from_slice(&HEADER);
            writer.write_all(data)?;
            // Finish the stream and move its bytes out before reusing the encoder.
            let mut result = writer.reset(Vec::new())?;
            result.extend_from_slice(&trailer(data));
            Ok(result)
        })
        .unwrap_or_else(|_| {
            // Thread-local destructors can call the library during thread exit.
            let mut writer = flate2::write::GzEncoder::new(Vec::new(), Compression::fast());
            writer.write_all(data)?;
            writer.finish()
        })
}

/// DBreeze .NET 8 GZip_Decompress. Concatenated gzip members form one
/// output. A zero-byte result is null. A limit applies to the whole stream.
/// A missing trailer or checksum error fails even after a valid prefix.
pub fn gzip_decompress(data: &[u8], limit: usize) -> Result<Option<Vec<u8>>> {
    gzip_decompress_net8(Some(data), limit)
}

/// Decode the first member, checking its CRC and uncompressed size. The
/// length supplied by the file is never used as an allocation request.
pub fn gunzip(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    if data.len() < 18 || !data.starts_with(&HEADER[..4]) {
        return decode_general(data, limit);
    }
    DECODER
        .try_with(|decoder| {
            let mut reader = decoder.borrow_mut();
            reader.reset(false);
            let body = &data[HEADER.len()..];
            let mut bytes = Vec::new();
            let mut buffer = [0; 8192];
            loop {
                let at = reader.total_in() as usize;
                let size = (limit - bytes.len()).saturating_add(1).min(buffer.len());
                let status = reader
                    .decompress(&body[at..], &mut buffer[..size], FlushDecompress::None)
                    .map_err(|_| invalid("corrupt deflate stream"))?;
                let next = reader.total_in() as usize;
                let written = reader.total_out() as usize - bytes.len();
                check(
                    written <= limit - bytes.len(),
                    "decompressed data exceeds limit",
                )?;
                bytes.extend_from_slice(&buffer[..written]);
                if status == Status::StreamEnd {
                    check(
                        body[next..].starts_with(&trailer(&bytes)),
                        "invalid gzip trailer",
                    )?;
                    return Ok(bytes);
                }
                check(written != 0 || at != next, "truncated deflate stream")?;
            }
        })
        .unwrap_or_else(|_| decode_general(data, limit))
}

// Delegate optional gzip header fields (including FHCRC) to flate2.
fn decode_general(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    flate2::bufread::GzDecoder::new(data)
        .take(limit.saturating_add(1) as u64)
        .read_to_end(&mut bytes)?;
    check(bytes.len() <= limit, "decompressed data exceeds limit")?;
    Ok(bytes)
}

#[test]
fn same_stream_as_fresh_encoder_for_large_random_and_repetitive_inputs() {
    let mut seed = 11u32;
    for len in [
        0, 1, 17, 256, 8192, 32767, 32768, 32769, 131072, 2_000_000, 19,
    ] {
        let random: Vec<u8> = (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        for data in [random, vec![b'a'; len]] {
            let mut reference = flate2::write::GzEncoder::new(Vec::new(), Compression::fast());
            reference.write_all(&data).unwrap();
            let expected = reference.finish().unwrap();
            let actual = gzip(&data).unwrap();
            assert!(actual == expected, "different gzip stream for {len} bytes");
            assert_eq!(gunzip(&actual, len).unwrap(), data);
        }
    }
}

#[test]
fn nullable_gzip_checks_all_members_with_one_bound() -> Result<()> {
    assert_eq!(gzip_decompress(&[], 0)?, None);
    let mut data = gzip(&[])?;
    assert_eq!(gzip_decompress(&data, 0)?, None);
    data.extend(gzip(b"first")?);
    data.extend(gzip(&[])?);
    data.extend(gzip(b"second")?);
    assert_eq!(
        gzip_decompress(&data, 11)?.as_deref(),
        Some(&b"firstsecond"[..])
    );
    assert!(gzip_decompress(&data, 10).is_err());
    assert!(gzip_decompress(&data[..data.len() - 1], 11).is_err());
    let crc = data.len() - 8;
    data[crc] ^= 1;
    assert!(gzip_decompress(&data, 11).is_err());
    Ok(())
}
