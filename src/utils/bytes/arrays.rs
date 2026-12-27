//! Array operations with CLR null, signed offsets and overlap semantics.
//! All checks happen before the first write to a caller's buffer.
use super::{BytesProcessing, FieldError};
use crate::Result;
use std::{borrow::Cow, io, ops::Range};

fn offset(n: i32) -> Result<usize> {
    usize::try_from(n).map_err(|_| FieldError::ArgumentOutOfRange.into())
}
// Array.MaxLength for a byte[] in the target runtime.
const ARRAY_MAX: usize = 0x7fff_ffc7;

fn allocation(len: usize) -> Result<Vec<u8>> {
    if len > ARRAY_MAX {
        return Err(io::ErrorKind::OutOfMemory.into());
    }
    let mut dst = Vec::new();
    dst.try_reserve_exact(len)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    Ok(dst)
}
fn window(len: usize, range: Option<(i32, i32)>) -> Result<Range<usize>> {
    let Some((start, count)) = range else {
        return Ok(0..len);
    };
    let start = offset(start)?;
    let count = offset(count)?;
    if start > len || count > len - start {
        return Err(FieldError::ArgumentOutOfRange.into());
    }
    Ok(start..start + count)
}
fn destination(len: usize, start: i32, count: usize) -> Result<Range<usize>> {
    let start = offset(start)?;
    if start > len {
        return Err(FieldError::ArgumentOutOfRange.into());
    }
    if count > len - start {
        return Err(FieldError::Argument.into());
    }
    Ok(start..start + count)
}

fn enlarge(data: Option<&[u8]>, size: i32, right_align: bool) -> Result<Cow<'_, [u8]>> {
    if let Some(data) = data
        && i64::from(size) <= data.len() as i64
    {
        return Ok(Cow::Borrowed(data));
    }
    let size = usize::try_from(size).map_err(|_| FieldError::Overflow)?;
    let bytes = data.unwrap_or_default();
    let mut dst = allocation(size)?;
    if right_align {
        dst.resize(size - bytes.len(), 0)
    }
    dst.extend_from_slice(bytes);
    dst.resize(size, 0);
    Ok(Cow::Owned(dst))
}

fn join<'a>(head: Option<&'a [u8]>, tail: Option<&[Option<&'a [u8]>]>) -> Result<Vec<u8>> {
    let tail = tail.ok_or(FieldError::NullReference)?;
    let parts = || head.into_iter().chain(tail.iter().copied().flatten());
    let mut total = 0u64;
    for part in parts() {
        total = total
            .checked_add(part.len() as u64)
            .ok_or(FieldError::ArgumentOutOfRange)?;
    }
    let mut dst = concat_buffer(total)?;
    for part in parts() {
        dst.extend_from_slice(part);
    }
    Ok(dst)
}

/// Check the final length after evaluating all components, before allocating.
pub(super) fn concat_buffer(total: u64) -> Result<Vec<u8>> {
    if total > ARRAY_MAX as u64 {
        return Err(FieldError::ArgumentOutOfRange.into());
    }
    allocation(total as usize)
}
impl BytesProcessing {
    /// Returns the original slice if its length already suffices.
    pub fn enlarge_big_endian_from_array(data: Option<&[u8]>, size: i32) -> Result<Cow<'_, [u8]>> {
        enlarge(data, size, true)
    }
    pub fn enlarge_little_endian_from_array(
        data: Option<&[u8]>,
        size: i32,
    ) -> Result<Cow<'_, [u8]>> {
        enlarge(data, size, false)
    }
    /// Substring with signed CLR start and optional length. The result
    /// borrows the source. Call to_vec() for an independent mutable copy.
    pub fn substring_from_array(
        data: Option<&[u8]>,
        start: i32,
        length: Option<i32>,
    ) -> Result<Option<&[u8]>> {
        let Some(data) = data else { return Ok(None) };
        if data.is_empty() {
            return Ok(Some(data));
        }
        if i64::from(start) >= data.len() as i64 {
            return Ok(None);
        }
        let i = offset(start)?;
        let n = match length {
            None => data.len() - i,
            Some(n) if i64::from(start.wrapping_add(n)) > data.len() as i64 => data.len() - i,
            Some(n) => offset(n)?,
        };
        let result = data.get(i..i + n).ok_or(FieldError::ArgumentOutOfRange)?;
        Ok(Some(result))
    }
    /// Copy the full source or (start, count) from another array.
    pub fn copy_inside_array(
        dest: Option<&mut [u8]>,
        at: i32,
        src: Option<&[u8]>,
        range: Option<(i32, i32)>,
    ) -> Result<()> {
        let src = src.unwrap_or_default();
        let data = &src[window(src.len(), range)?];
        let dest = dest.unwrap_or_default();
        let target = destination(dest.len(), at, data.len())?;
        dest[target].copy_from_slice(data);
        Ok(())
    }
    /// Copy within one array, including overlapping source and destination.
    pub fn copy_inside_self(data: &mut [u8], at: i32, range: Option<(i32, i32)>) -> Result<()> {
        let source = window(data.len(), range)?;
        let target = destination(data.len(), at, source.len())?;
        data.copy_within(source, target.start);
        Ok(())
    }
    /// Return a fresh copy. A gap before the source is zero-filled.
    pub fn copy_inside_growing_from_array(
        dest: Option<&[u8]>,
        at: i32,
        src: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let dest = dest.ok_or(FieldError::NullReference)?;
        let src = src.ok_or(FieldError::NullReference)?;
        let start = offset(at)?;
        let end = start
            .checked_add(src.len())
            .filter(|&n| n <= i32::MAX as usize)
            .ok_or(FieldError::ArgumentOutOfRange)?;
        let mut dst = allocation(end.max(dest.len()))?;
        dst.extend_from_slice(&dest[..start.min(dest.len())]);
        dst.resize(start, 0);
        dst.extend_from_slice(src);
        if end < dest.len() {
            dst.extend_from_slice(&dest[end..]);
        }
        Ok(dst)
    }

    /// ConcatMany with a params array. Null elements contribute zero bytes.
    pub fn concat_many(first: Option<&[u8]>, parts: Option<&[Option<&[u8]>]>) -> Result<Vec<u8>> {
        join(first, parts)
    }
    /// ConcatMany with IList. Pass None as first for Concat(IList).
    pub fn concat_list(first: Option<&[u8]>, parts: Option<&[Option<&[u8]>]>) -> Result<Vec<u8>> {
        join(first, parts)
    }
    pub fn bytes_to_doubles_from_array(data: Option<&[u8]>) -> Result<Vec<f64>> {
        Self::bytes_to_doubles(data.ok_or(FieldError::NullReference)?)
    }
    /// Validate the complete output before copying any part of the array.
    pub fn doubles_to_bytes_from_array(data: Option<&[f64]>) -> Result<Vec<u8>> {
        let data = data.ok_or(FieldError::NullReference)?;
        let mut bytes = allocation(Self::double_array_byte_count_net8(data.len())?)?;
        for v in data {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        Ok(bytes)
    }

    /// The output must fit a CLR byte array, even on a 64-bit platform.
    pub fn double_array_byte_count_net8(elements: usize) -> Result<usize> {
        if elements > ARRAY_MAX / 8 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        Ok(elements * 8)
    }

    /// DBreeze.Net8 1.144 checks the byte count before multiplying.
    pub fn doubles_to_bytes_net8(data: Option<&[f64]>) -> Result<Vec<u8>> {
        Self::doubles_to_bytes_from_array(data)
    }
}
