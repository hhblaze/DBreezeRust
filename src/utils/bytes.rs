//! Public byte utilities from DBreeze.Utils. These encodings are separate from table key ordering.
use crate::{Result, check, data_types::DateTime, invalid};
use std::{cmp::Ordering, fmt::Write};
mod units;
pub use units::Utf16Replacement;
mod arrays;
mod fields;
pub use fields::{FieldError, FromDbBytes};

/// Little-endian DBreeze integer formats. Signed integers have a biased sign bit.
/// Nullable integers have a leading 0 or 1 and a fixed-width payload.
pub trait LittleEndian: Sized {
    type Bytes: AsRef<[u8]>;
    fn to_db_le(self) -> Self::Bytes;
    fn from_db_le(bytes: &[u8]) -> Result<Self>;
    /// Decode from an optional CLR byte array in little-endian order.
    fn from_optional_db_le(bytes: Option<&[u8]>) -> Result<Self> {
        Self::from_db_le(bytes.ok_or(FieldError::NullReference)?)
    }
}

macro_rules! little_endian {
    ($t:ty,$width:literal,$bias:expr) => {
        impl LittleEndian for $t {
            type Bytes = [u8; $width];
            fn to_db_le(self) -> Self::Bytes {
                (self ^ $bias).to_le_bytes()
            }
            fn from_db_le(bytes: &[u8]) -> Result<Self> {
                let b = bytes.get(..$width).ok_or(FieldError::IndexOutOfRange)?;
                Ok(<$t>::from_le_bytes(crate::array(b)?) ^ $bias)
            }
        }
        impl LittleEndian for Option<$t> {
            type Bytes = [u8; $width + 1];
            fn from_optional_db_le(bytes: Option<&[u8]>) -> Result<Self> {
                bytes.map_or(Ok(None), Self::from_db_le)
            }
            fn to_db_le(self) -> Self::Bytes {
                let mut b = [0; $width + 1];
                if let Some(v) = self {
                    b[0] = 1;
                    b[1..].copy_from_slice(&v.to_db_le());
                }
                b
            }
            fn from_db_le(bytes: &[u8]) -> Result<Self> {
                if bytes.len() != $width + 1 || bytes[0] == 0 {
                    return Ok(None);
                }
                <$t>::from_db_le(&bytes[1..]).map(Some)
            }
        }
    };
}
little_endian!(i16, 2, i16::MIN);
little_endian!(u16, 2, 0);
little_endian!(i32, 4, i32::MIN);
little_endian!(u32, 4, 0);
little_endian!(i64, 8, i64::MIN);
little_endian!(u64, 8, 0);

// Skip entire equal blocks. On early mismatches only one block needs
// another pass to locate the first pair of different bytes.
fn common_prefix(x: &[u8], y: &[u8]) -> usize {
    let n = x.len().min(y.len());
    let mut i = 0;
    while n - i >= 32 && x[i..i + 32] == y[i..i + 32] {
        i += 32;
    }
    while i < n && x[i] == y[i] {
        i += 1;
    }
    i
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ByteListComparer;
impl ByteListComparer {
    pub fn compare(&self, x: &[u8], y: &[u8]) -> Ordering {
        x.cmp(y)
    }
    /// Exact .NET 8 Compare result for two byte arrays. A common prefix
    /// leaves the signed difference in their lengths.
    pub fn compare_arrays(&self, x: Option<&[u8]>, y: Option<&[u8]>) -> Result<i32> {
        Self::difference(x, y, true)
    }
    /// Exact Compare result when at least one source is a list, not an
    /// array. Pass each list's contents in enumeration order.
    pub fn compare_lists(&self, x: Option<&[u8]>, y: Option<&[u8]>) -> Result<i32> {
        Self::difference(x, y, false)
    }
    fn difference(x: Option<&[u8]>, y: Option<&[u8]>, arrays: bool) -> Result<i32> {
        let x = x.ok_or(FieldError::NullReference)?;
        let y = y.ok_or(FieldError::NullReference)?;
        let i = common_prefix(x, y);
        if let (Some(a), Some(b)) = (x.get(i), y.get(i)) {
            return Ok(i32::from(*a) - i32::from(*b));
        }
        if arrays {
            let count = |n| i32::try_from(n).map_err(|_| FieldError::Overflow);
            Ok(count(x.len())? - count(y.len())?)
        } else {
            Ok(x.len().cmp(&y.len()) as i32)
        }
    }
}

pub struct BytesProcessing;
impl BytesProcessing {
    pub fn enlarge_big_endian(bytes: &[u8], size: usize) -> Vec<u8> {
        let mut b = vec![0; size.max(bytes.len())];
        let offset = b.len() - bytes.len();
        b[offset..].copy_from_slice(bytes);
        b
    }
    pub fn enlarge_little_endian(bytes: &[u8], size: usize) -> Vec<u8> {
        let mut b = vec![0; size.max(bytes.len())];
        b[..bytes.len()].copy_from_slice(bytes);
        b
    }
    /// The reference returns the empty array for an empty source and null past the last byte of a nonempty source.
    pub fn substring(bytes: &[u8], start: usize, len: Option<usize>) -> Option<&[u8]> {
        if bytes.is_empty() {
            return Some(bytes);
        }
        if start >= bytes.len() {
            return None;
        }
        let rest = &bytes[start..];
        Some(&rest[..len.unwrap_or(rest.len()).min(rest.len())])
    }
    pub fn clone_array(bytes: &[u8]) -> Vec<u8> {
        bytes.to_vec()
    }
    /// Use a subslice of src to specify a source range.
    pub fn copy_inside(dest: &mut [u8], offset: usize, src: &[u8]) -> Result<()> {
        dest.get_mut(offset..)
            .and_then(|b| b.get_mut(..src.len()))
            .ok_or_else(|| invalid("copy outside array"))?
            .copy_from_slice(src);
        Ok(())
    }
    pub fn copy_inside_growing(dest: &[u8], offset: usize, src: &[u8]) -> Result<Vec<u8>> {
        let end = offset
            .checked_add(src.len())
            .ok_or_else(|| invalid("copy length overflow"))?;
        let mut b = Vec::new();
        b.try_reserve_exact(end.max(dest.len()))
            .map_err(|_| invalid("copy allocation failed"))?;
        b.extend_from_slice(dest);
        b.resize(end.max(dest.len()), 0);
        b[offset..end].copy_from_slice(src);
        Ok(b)
    }
    pub fn remove_leading(bytes: &[u8], value: u8) -> &[u8] {
        bytes
            .iter()
            .position(|&b| b != value)
            .map_or(&[], |i| &bytes[i..])
    }
    pub fn reverse(bytes: &[u8]) -> Vec<u8> {
        bytes.iter().rev().copied().collect()
    }
    /// Use single-byte slices for the byte overloads. Null parts contribute no bytes.
    pub fn concat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }
    pub fn index_of(bytes: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() {
            return None;
        }
        memchr::memmem::find(bytes, needle)
    }
    /// Optional CLR arrays. Missing inputs and empty patterns have no match.
    pub fn index_of_in_array(bytes: Option<&[u8]>, needle: Option<&[u8]>) -> Option<usize> {
        Self::index_of(bytes?, needle?)
    }
    /// Accept a caller-supplied encoder, including StringProcessing::ascii_bytes.
    pub fn index_of_string(
        bytes: &[u8],
        text: &str,
        encode: impl FnOnce(&str) -> Vec<u8>,
    ) -> Option<usize> {
        if text.is_empty() || bytes.is_empty() {
            return None;
        }
        Self::index_of(bytes, &encode(text))
    }
    /// CLR string search with nullable inputs, raw UTF-16 and a fallible
    /// caller-supplied encoding. Short-circuits before calling the encoder.
    pub fn index_of_string_from_array(
        bytes: Option<&[u8]>,
        text: Option<&[u16]>,
        encode: Option<impl FnOnce(&[u16]) -> Result<Vec<u8>>>,
    ) -> Result<Option<usize>> {
        let (Some(bytes), Some(text)) = (bytes, text) else {
            return Ok(None);
        };
        if bytes.is_empty() || text.is_empty() {
            return Ok(None);
        }
        let needle = encode.ok_or(FieldError::NullReference)?(text)?;
        Ok(Self::index_of(bytes, &needle))
    }
    pub fn dynamic_u64_from_array(bytes: Option<&[u8]>) -> Result<u64> {
        Ok(Self::dynamic_u64(bytes.ok_or(FieldError::NullReference)?))
    }
    pub fn dynamic_u64(bytes: &[u8]) -> u64 {
        // C# masks the shift count for inputs wider than 64 bits.
        bytes.iter().rev().enumerate().fold(0u64, |acc, (i, &b)| {
            acc.wrapping_add(u64::from(b) << ((i % 8) * 8))
        })
    }
    pub fn encode_legacy_date(date: DateTime) -> Result<[u8; 8]> {
        check(date.0 <= 3155378975999999999, "invalid ticks")?;
        Ok((date.0 ^ (1 << 63)).to_be_bytes())
    }
    pub fn decode_legacy_date_from_array(bytes: Option<&[u8]>) -> Result<DateTime> {
        Self::decode_legacy_date(bytes.ok_or(FieldError::NullReference)?)
    }
    pub fn decode_legacy_date(bytes: &[u8]) -> Result<DateTime> {
        let ticks = i64::from_db_bytes(bytes)?;
        if !(0..=3155378975999999999).contains(&ticks) {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        Ok(DateTime(ticks as u64))
    }
    /// Raw little-endian IEEE 754 values, without sortable number conversion.
    pub fn doubles_to_bytes(values: &[f64]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(std::mem::size_of_val(values));
        for v in values {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes
    }
    pub fn bytes_to_doubles(bytes: &[u8]) -> Result<Vec<f64>> {
        let (words, extra) = bytes.as_chunks::<8>();
        if !extra.is_empty() {
            return Err(FieldError::Argument.into());
        }
        Ok(words.iter().map(|&word| f64::from_le_bytes(word)).collect())
    }

    /// The width excludes the two-byte length. DBreeze 1.143 requires at least four bytes for both encodings.
    pub fn fixed_size_column(text: Option<&str>, width: i16, ascii: bool) -> Result<Vec<u8>> {
        let width = units::column_width(width, ascii)?;
        let mut b = vec![0; width + 2];
        let Some(text) = text else {
            b[..2].fill(255);
            return Ok(b);
        };
        let n = if ascii {
            let mut n = 0;
            for c in text.encode_utf16().take(width) {
                b[2 + n] = ascii_byte(c);
                n += 1;
            }
            n
        } else {
            let mut n = width.min(text.len());
            while !text.is_char_boundary(n) {
                n -= 1;
            }
            b[2..2 + n].copy_from_slice(&text.as_bytes()[..n]);
            n
        };
        b[..2].copy_from_slice(&(n as u16).to_be_bytes());
        Ok(b)
    }

    pub fn read_fixed_size_column(bytes: &[u8], ascii: bool) -> Result<Option<String>> {
        let [a, b, body @ ..] = bytes else {
            return Ok(None);
        };
        let n = u16::from_be_bytes([*a, *b]);
        if n == u16::MAX {
            return Ok(None);
        }
        if body.is_empty() {
            return Err(FieldError::ArgumentNull.into());
        }
        let text = &body[..body.len().min(n as usize)];
        Ok(Some(if ascii {
            StringProcessing::ascii_string(text)
        } else {
            StringProcessing::utf8_string(text)
        }))
    }
    pub fn to_base64(bytes: &[u8]) -> String {
        let mut buf = String::with_capacity(bytes.len().div_ceil(3) * 4);
        write_base64(bytes, &mut buf);
        buf
    }
    pub fn from_hex(text: &str) -> Result<Option<Vec<u8>>> {
        if text.is_empty() {
            return Ok(None);
        }
        if !text.len().is_multiple_of(2) || !text.is_ascii() {
            return Err(FieldError::Format.into());
        }
        let mut bytes = Vec::with_capacity(text.len() / 2);
        for pair in text.as_bytes().as_chunks::<2>().0 {
            bytes
                .push((units::ascii_hex(pair[0].into())? << 4) | units::ascii_hex(pair[1].into())?);
        }
        Ok(Some(bytes))
    }
    pub fn to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            units::push_hex(&mut s, b);
        }
        s
    }
    /// The overload accepting a nonempty separator also prefixes the first byte.
    pub fn hex_separated(bytes: &[u8], separator: &str) -> String {
        let mut s = String::with_capacity(bytes.len() * (2 + separator.len().max(1)));
        for (i, &b) in bytes.iter().enumerate() {
            if i == 0 {
                s.push_str(separator.trim_start());
            } else if separator.is_empty() {
                s.push('-');
            } else {
                s.push_str(separator);
            }
            units::push_hex(&mut s, b);
        }
        s
    }
    pub fn decimal_separated(bytes: &[u8], separator: &str) -> String {
        let sep = if separator.is_empty() { "-" } else { separator };
        let mut s = String::with_capacity(bytes.len() * (3 + sep.len()));
        for (i, b) in bytes.iter().enumerate() {
            if i > 0 {
                s.push_str(sep);
            }
            write!(s, "{b}").unwrap();
        }
        s
    }
    pub fn bits(value: u8) -> [u8; 8] {
        std::array::from_fn(|i| value >> (7 - i) & 1)
    }
    pub fn crc16(bytes: &[u8]) -> [u8; 2] {
        let mut crc = 0u16;
        for &b in bytes {
            crc = (crc >> 8) ^ CRC16[((crc as u8) ^ b) as usize];
        }
        crc.to_be_bytes()
    }

    pub fn increment(bytes: &[u8], grow: bool) -> Option<Vec<u8>> {
        if bytes.is_empty() {
            return None;
        }
        if let Some(b) = step(bytes, bytes.len(), true) {
            return Some(b);
        }
        if !grow {
            return None;
        }
        let mut out = vec![0; bytes.len() + 1];
        out[0] = 1;
        Some(out)
    }
    /// Return the preceding big-endian value at the original key width.
    pub fn decrement(bytes: &[u8]) -> Option<Vec<u8>> {
        step(bytes, bytes.len(), false)
    }
    /// Step the prefix before index, filling the suffix with zeros (up) or 255 (down).
    pub fn step_prefix(bytes: &[u8], index: i32, up: bool) -> Option<Vec<u8>> {
        if bytes.len() < 2 {
            return None;
        }
        let n = if index <= 0 || index as usize >= bytes.len() {
            bytes.len() - 1
        } else {
            index as usize
        };
        step(bytes, n, up)
    }
    pub fn dynamic_pointer_empty_from_array(bytes: Option<&[u8]>) -> bool {
        bytes.is_none_or(Self::dynamic_pointer_empty)
    }
    pub fn dynamic_pointer_empty(bytes: &[u8]) -> bool {
        bytes.len() != 16 || bytes[..8] == [0; 8]
    }
    pub fn pointer_empty_from_array(bytes: Option<&[u8]>, width: u16) -> bool {
        bytes.is_none_or(|p| Self::pointer_empty(p, width))
    }
    pub fn pointer_empty(bytes: &[u8], width: u16) -> bool {
        let n = width as usize;
        bytes.len() < n
            || (((1..=8).contains(&n) || bytes.len() == n) && bytes[..n].iter().all(|&b| b == 0))
    }
    pub fn equals(a: Option<&[u8]>, b: Option<&[u8]>) -> bool {
        a == b
    }
    pub fn compare(a: Option<&[u8]>, b: Option<&[u8]>) -> Ordering {
        a.unwrap_or_default().cmp(b.unwrap_or_default())
    }
    pub fn starts_with(a: Option<&[u8]>, prefix: Option<&[u8]>) -> bool {
        match (a, prefix) {
            (Some(a), Some(p)) => a.starts_with(p),
            (None, None) => true,
            _ => false,
        }
    }
    /// -1 for a null input and -2 when the entire first array is a prefix.
    pub fn equality_broken_index(a: Option<&[u8]>, b: Option<&[u8]>) -> isize {
        let (Some(a), Some(b)) = (a, b) else {
            return -1;
        };
        let n = common_prefix(a, b);
        if n < a.len() { n as isize } else { -2 }
    }
}

fn step(bytes: &[u8], n: usize, up: bool) -> Option<Vec<u8>> {
    let fill = if up { 0 } else { 255 };
    let pos = bytes[..n].iter().rposition(|&b| b != !fill)?;
    let mut out = vec![fill; bytes.len()];
    out[..pos].copy_from_slice(&bytes[..pos]);
    out[pos] = if up { bytes[pos] + 1 } else { bytes[pos] - 1 };
    Some(out)
}

const CRC16: [u16; 256] = {
    let mut values = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut v = i as u16;
        let mut j = 0;
        while j < 8 {
            v = (v >> 1) ^ if v & 1 == 1 { 0xa001 } else { 0 };
            j += 1;
        }
        values[i] = v;
        i += 1;
    }
    values
};

fn ascii_byte(c: u16) -> u8 {
    if c < 128 { c as u8 } else { b'?' }
}

pub struct StringProcessing;
impl StringProcessing {
    pub fn ascii_bytes(text: &str) -> Vec<u8> {
        text.encode_utf16().map(ascii_byte).collect()
    }
    pub fn utf8_bytes(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }
    pub fn unicode_bytes(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    pub fn ascii_string(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|&b| char::from(ascii_byte(b as u16)))
            .collect()
    }
    pub fn utf8_string(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }
    pub fn unicode_string(bytes: &[u8]) -> String {
        let (words, extra) = bytes.as_chunks::<2>();
        let mut result = String::with_capacity(bytes.len() / 2);
        for c in char::decode_utf16(words.iter().map(|&w| u16::from_le_bytes(w))) {
            result.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        if !extra.is_empty() {
            result.push(char::REPLACEMENT_CHARACTER);
        }
        result
    }
    /// Reverse UTF-16 code units, including unpaired surrogates in the result.
    pub fn reverse_utf16(input: &str) -> Vec<u16> {
        let mut units: Vec<_> = input.encode_utf16().collect();
        units.reverse();
        units
    }
    pub fn reverse_string(input: &str) -> Result<String> {
        String::from_utf16(&Self::reverse_utf16(input))
            .map_err(|_| invalid("reversed UTF-16 contains unpaired surrogates"))
    }
    /// Literal longest match. Inserted text is never scanned for additional matches.
    pub fn replace_multiple(input: &str, pairs: &[(&str, &str)]) -> Result<String> {
        if pairs.is_empty() {
            return Ok(input.to_owned());
        }
        let mut choices = std::collections::BTreeMap::<char, Vec<(&str, &str)>>::new();
        let mut empty = None;
        for &(from, to) in pairs {
            if let Some(first) = from.chars().next() {
                choices.entry(first).or_default().push((from, to));
            } else {
                empty = Some(to);
            }
        }
        for options in choices.values_mut() {
            options.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        }
        let mut result = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(c) = rest.chars().next() {
            if let Some(&(from, to)) = choices
                .get(&c)
                .and_then(|v| v.iter().find(|(k, _)| rest.starts_with(k)))
            {
                result.push_str(to);
                rest = &rest[from.len()..];
            } else {
                if let Some(to) = empty {
                    check(
                        to.is_empty() || c.len_utf16() == 1,
                        "replacement splits a surrogate pair",
                    )?;
                    result.push_str(to);
                }
                result.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        if let Some(to) = empty {
            result.push_str(to);
        }
        Ok(result)
    }
}

pub(crate) fn write_base64(bytes: &[u8], buf: &mut String) {
    const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in bytes.chunks(3) {
        let mut word = [0; 4];
        word[1..=chunk.len()].copy_from_slice(chunk);
        let word = u32::from_be_bytes(word);
        for i in 0..4 {
            buf.push(if i > chunk.len() {
                '='
            } else {
                BASE64[((word >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
}
