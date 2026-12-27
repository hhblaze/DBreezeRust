//! Bridge arbitrary .NET strings without a preliminary Unicode conversion.
use super::{BytesProcessing, FieldError, StringProcessing, ascii_byte};
use crate::Result;
use std::collections::BTreeMap;

pub(super) fn column_width(width: i16, ascii: bool) -> Result<usize> {
    if width < 4 {
        return Err(if ascii && width < 1 {
            FieldError::FixedSizeAscii
        } else {
            FieldError::FixedSizeUtf8
        }
        .into());
    }
    Ok(width as usize)
}
fn chars(units: &[u16]) -> impl Iterator<Item = char> + '_ {
    char::decode_utf16(units.iter().copied()).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
}
pub(super) fn ascii_hex(u: u16) -> Result<u8> {
    match u {
        48..=57 => Ok((u - 48) as u8),
        65..=70 => Ok((u - 55) as u8),
        97..=102 => Ok((u - 87) as u8),
        _ => Err(FieldError::Format.into()),
    }
}
const HEX: &[u8; 16] = b"0123456789ABCDEF";
pub(super) fn push_hex(out: &mut String, b: u8) {
    out.push(HEX[usize::from(b >> 4)] as char);
    out.push(HEX[usize::from(b & 15)] as char);
}
fn whitespace(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(char::is_whitespace)
}

impl BytesProcessing {
    /// Encode directly from raw UTF-16. At most one extra scalar needs
    /// decoding to decide whether it fits the final gap.
    pub fn fixed_size_column_utf16(
        text: Option<&[u16]>,
        width: i16,
        ascii: bool,
    ) -> Result<Vec<u8>> {
        let width = column_width(width, ascii)?;
        let mut bytes = vec![0; width + 2];
        let Some(text) = text else {
            bytes[..2].fill(255);
            return Ok(bytes);
        };
        let mut n = 0;
        if ascii {
            for &unit in text.iter().take(width) {
                bytes[n + 2] = ascii_byte(unit);
                n += 1;
            }
        } else {
            for c in chars(text) {
                let end = n + c.len_utf8();
                if end > width {
                    break;
                }
                c.encode_utf8(&mut bytes[2 + n..2 + end]);
                n = end;
                if n == width {
                    break;
                }
            }
        }
        bytes[..2].copy_from_slice(&(n as u16).to_be_bytes());
        Ok(bytes)
    }
    pub fn read_fixed_size_column_from_array(
        bytes: Option<&[u8]>,
        ascii: bool,
    ) -> Result<Option<String>> {
        Self::read_fixed_size_column(bytes.unwrap_or_default(), ascii)
    }
    pub fn to_base64_from_array(bytes: Option<&[u8]>) -> Result<String> {
        Ok(Self::to_base64(bytes.ok_or(FieldError::ArgumentNull)?))
    }
    pub fn from_hex_utf16(text: Option<&[u16]>) -> Result<Option<Vec<u8>>> {
        let Some(text) = text.filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let (pairs, rest) = text.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(FieldError::Format.into());
        }
        let mut bytes = Vec::with_capacity(pairs.len());
        for &[a, b] in pairs {
            bytes.push((ascii_hex(a)? << 4) | ascii_hex(b)?);
        }
        Ok(Some(bytes))
    }
    /// Preserve any separator code units, including unpaired surrogates.
    pub fn hex_separated_utf16(bytes: Option<&[u8]>, separator: Option<&[u16]>) -> Vec<u16> {
        let bytes = bytes.unwrap_or_default();
        let sep = separator.unwrap_or_default();
        let prefix = sep
            .iter()
            .position(|&s| !whitespace(s))
            .unwrap_or(sep.len());
        let mut out = Vec::with_capacity(bytes.len().saturating_mul(2 + sep.len().max(1)));
        for (i, &b) in bytes.iter().enumerate() {
            if i == 0 {
                out.extend_from_slice(&sep[prefix..]);
            } else if sep.is_empty() {
                out.push(u16::from(b'-'));
            } else {
                out.extend_from_slice(sep);
            }
            out.push(u16::from(HEX[usize::from(b >> 4)]));
            out.push(u16::from(HEX[usize::from(b & 15)]));
        }
        out
    }
    pub fn decimal_separated_utf16(bytes: Option<&[u8]>, separator: Option<&[u16]>) -> Vec<u16> {
        let bytes = bytes.unwrap_or_default();
        let sep = separator.filter(|s| !s.is_empty()).unwrap_or(&[45]);
        let mut out = Vec::with_capacity(bytes.len().saturating_mul(3 + sep.len()));
        for (i, &b) in bytes.iter().enumerate() {
            if i != 0 {
                out.extend_from_slice(sep);
            }
            if b >= 100 {
                out.push(u16::from(48 + b / 100));
            }
            if b >= 10 {
                out.push(u16::from(48 + b / 10 % 10));
            }
            out.push(u16::from(48 + b % 10));
        }
        out
    }
}

/// A literal UTF-16 key and its replacement. A missing replacement deletes
/// the matched units. Keys in one dictionary must be unique.
pub type Utf16Replacement<'a> = (&'a [u16], Option<&'a [u16]>);

impl StringProcessing {
    pub fn ascii_bytes_utf16(input: Option<&[u16]>) -> Result<Vec<u8>> {
        Ok(input
            .ok_or(FieldError::ArgumentNull)?
            .iter()
            .copied()
            .map(ascii_byte)
            .collect())
    }
    pub fn utf8_bytes_utf16(input: Option<&[u16]>) -> Result<Vec<u8>> {
        let data = input.ok_or(FieldError::ArgumentNull)?;
        let mut output = String::with_capacity(data.len());
        output.extend(chars(data));
        Ok(output.into_bytes())
    }
    pub fn unicode_bytes_utf16(input: Option<&[u16]>) -> Result<Vec<u8>> {
        let data = input.ok_or(FieldError::ArgumentNull)?;
        let mut out = Vec::with_capacity(2 * data.len());
        for c in chars(data) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
        Ok(out)
    }
    pub fn reverse_units(input: Option<&[u16]>) -> Result<Vec<u16>> {
        Ok(input
            .ok_or(FieldError::NullReference)?
            .iter()
            .rev()
            .copied()
            .collect())
    }
    /// Replace the longest literal prefix at each UTF-16 position, without
    /// rescanning output. Empty matches advance by one code unit.
    pub fn replace_multiple_utf16(
        input: Option<&[u16]>,
        replacements: Option<&[Utf16Replacement<'_>]>,
    ) -> Option<Vec<u16>> {
        let mut rest = input?;
        let Some(rules) = replacements.filter(|r| !r.is_empty()) else {
            return Some(rest.to_vec());
        };
        let mut by_first = BTreeMap::<u16, Vec<Utf16Replacement<'_>>>::new();
        let mut empty: &[u16] = &[];
        for &(from, to) in rules {
            if let Some(&first) = from.first() {
                by_first.entry(first).or_default().push((from, to));
            } else {
                empty = to.unwrap_or_default();
            }
        }
        for options in by_first.values_mut() {
            options.sort_by_key(|(key, _)| std::cmp::Reverse(key.len()));
        }
        let mut result = Vec::with_capacity(rest.len());
        while let Some(&unit) = rest.first() {
            if let Some(&(from, to)) = by_first
                .get(&unit)
                .and_then(|v| v.iter().find(|(k, _)| rest.starts_with(k)))
            {
                result.extend_from_slice(to.unwrap_or_default());
                rest = &rest[from.len()..];
            } else {
                result.extend_from_slice(empty);
                result.push(unit);
                rest = &rest[1..];
            }
        }
        result.extend_from_slice(empty);
        Some(result)
    }
}
