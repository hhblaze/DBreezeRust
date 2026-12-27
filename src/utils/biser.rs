//! Binary Biser streams. These encodings are distinct from ordered table keys.
//! The caller supplies the field types in schema order. Invalid and truncated
//! fields produce errors. Use get_or_default for an omitted trailing field.
use super::{FieldError, read_varint, varint};
use crate::{
    Result, array, check,
    data_types::{DateTime, Decimal, DecimalBits, Guid},
    invalid,
};

use std::borrow::Cow;

mod frames;
pub use frames::{Net8Encode, Net8Encoder};
mod net8;
pub use net8::{BiserDecodeNet8, Net8Decoder};
mod dictionaries;
pub use dictionaries::*;
mod js;
pub use js::JsEncode;
pub mod json;
pub use json::{
    DateTimeStyle, JsonDate, JsonDecode, JsonDecoder, JsonEncode, JsonEncoder, JsonSettings,
    JsonStringStyle, JsonValue, Net8JsonDecode, Net8JsonDecoder, Net8JsonEncode, Net8JsonEncoder,
    Net8JsonKey, TimeSpan, Utf16Json, Utf16String,
};

/// DBreeze.Biser.EncodeZigZag uses a signed result and the CLR shift mask.
pub fn encode_zig_zag_bits(v: i64, bit_length: i32) -> i64 {
    v.wrapping_shl(1) ^ v.wrapping_shr(bit_length.wrapping_sub(1) as u32)
}
pub fn encode_zig_zag(v: i64) -> u64 {
    encode_zig_zag_bits(v, 64) as u64
}
/// GetVarintBytes(UInt64). For a reusable destination use [super::varint].
pub fn get_varint_bytes(value: u64) -> Vec<u8> {
    let bits = (u64::BITS - value.leading_zeros()).max(1);
    let mut bytes = Vec::with_capacity(bits.div_ceil(7) as usize);
    varint(value, &mut bytes);
    bytes
}
/// GetVarintBytes(Int64) applies ZigZag before encoding.
pub fn get_signed_varint_bytes(value: i64) -> Vec<u8> {
    get_varint_bytes(encode_zig_zag(value))
}
/// Biser.ToTarget with a possibly null CLR byte array.
pub fn to_target_from_array(bytes: Option<&[u8]>, size_bits: i32) -> Result<u64> {
    to_target(bytes.ok_or(FieldError::NullReference)?, size_bits)
}
/// Read the first varint as Biser.ToTarget does. The limit applies to
/// the shift before the last group, even if its payload crosses that limit.
/// For ordinary unsigned fields use `Decoder::get::<u64>()`.
pub fn to_target(bytes: &[u8], size_bits: i32) -> Result<u64> {
    let mut value = 0u64;
    let mut shift = 0i32;
    for &byte in bytes {
        if shift > size_bits || (shift == 63 && byte > 1) {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift = shift.wrapping_add(7);
    }
    Err(FieldError::Argument.into())
}
pub fn decode_zig_zag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

pub trait BiserEncode {
    /// Strings, blobs and Guid already begin with a presence marker.
    const TAGGED: bool = false;
    fn write(&self, out: &mut Encoder) -> Result<()>;
}
pub trait BiserDecode: Sized {
    const TAGGED: bool = false;
    fn read(input: &mut Decoder<'_>) -> Result<Self>;
}

#[derive(Default)]
pub struct Encoder {
    bytes: Vec<u8>,
}
impl Encoder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn encode(self) -> Vec<u8> {
        self.bytes
    }
    #[allow(clippy::should_implement_trait)]
    pub fn add<T: BiserEncode>(&mut self, value: T) -> Result<&mut Self> {
        let start = self.bytes.len();
        if let Err(e) = value.write(self) {
            self.bytes.truncate(start);
            return Err(e);
        }
        Ok(self)
    }
    /// Encode a nullable sequence, supplying the writer for each element.
    pub fn add_collection<I: IntoIterator>(
        &mut self,
        sequence: Option<I>,
        mut write: impl FnMut(&mut Self, I::Item) -> Result<()>,
    ) -> Result<&mut Self> {
        let Some(items) = sequence else {
            self.bytes.push(1);
            return Ok(self);
        };
        let mut inner = Encoder::new();
        for item in items {
            let start = inner.bytes.len();
            write(&mut inner, item)?;
            check(inner.bytes.len() > start, "empty Biser collection element")?;
        }
        check(
            inner.bytes.len() <= i32::MAX as usize,
            "Biser collection too large",
        )?;
        collection(inner.encode(), &mut self.bytes);
        Ok(self)
    }
}

pub struct Decoder<'a> {
    bytes: &'a [u8],
    // The .NET frame reader restores up to four displaced payload bytes
    // inline. Both raw and varint reads must consume them first.
    prefix: [u8; 4],
    prefix_len: u8,
    bounded: bool,
}
impl<'a> Decoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            prefix: [0; 4],
            prefix_len: 0,
            bounded: false,
        }
    }
    pub fn remaining(&self) -> usize {
        self.bytes.len() + self.prefix_len as usize
    }
    pub fn get<T: BiserDecode>(&mut self) -> Result<T> {
        let start = self.bytes;
        T::read(self).inspect_err(|_| self.bytes = start)
    }
    pub fn get_or_default<T: BiserDecode + Default>(&mut self) -> Result<T> {
        if self.bytes.is_empty() {
            Ok(T::default())
        } else {
            self.get()
        }
    }
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (part, rest) = self
            .bytes
            .split_at_checked(len)
            .ok_or_else(|| invalid("truncated Biser field"))?;
        self.bytes = rest;
        Ok(part)
    }
    fn tag(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    /// Consume the prefix of a nullable object or collection.
    pub fn check_null(&mut self) -> Result<bool> {
        match self.tag()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("invalid Biser null marker")),
        }
    }
    pub fn get_collection<T>(
        &mut self,
        mut read: impl FnMut(&mut Decoder<'_>) -> Result<T>,
    ) -> Result<Option<Vec<T>>> {
        let mut result = Vec::new();
        let present = self.visit_collection(false, |inner| {
            result.push(read(inner)?);
            Ok(())
        })?;
        Ok(present.then_some(result))
    }
    /// Visit each element of a sequence, dictionary or set. Returns false
    /// for null. Pass true only after check_null() returned false.
    /// On error the cursor is restored. Callback side effects are retained.
    pub fn visit_collection(
        &mut self,
        is_null_checked: bool,
        mut visit: impl FnMut(&mut Decoder<'_>) -> Result<()>,
    ) -> Result<bool> {
        let mut cursor = Decoder::new(self.bytes);
        if !is_null_checked && cursor.check_null()? {
            self.bytes = cursor.bytes;
            return Ok(false);
        }
        let data = collection_body(&mut cursor.bytes)?;
        let mut inner = Decoder::new(&data);
        while inner.remaining() > 0 {
            let before = inner.remaining();
            visit(&mut inner)?;
            check(
                inner.remaining() < before,
                "Biser element consumed no bytes",
            )?;
        }
        self.bytes = cursor.bytes;
        Ok(true)
    }
    /// Historical borrowed view of the contiguous part of an octet frame.
    /// This skips displaced bytes, as required by the original slice API.
    /// Use Net8Decoder::get_collection with u8 for complete 1.144 values.
    pub fn get_octet_collection_net8(&mut self, is_null_checked: bool) -> Result<Option<&'a [u8]>> {
        let mut cursor = Decoder::new(self.bytes);
        let value = if !is_null_checked && cursor.check_null()? {
            None
        } else {
            let (body, shift) = collection_frame(&mut cursor.bytes)?;
            Some(&body[..body.len() - shift])
        };
        self.bytes = cursor.bytes;
        Ok(value)
    }

    fn bool_or(&mut self, default: bool) -> bool {
        if let Some((&value, rest)) = self.bytes.split_first() {
            self.bytes = rest;
            value == 1
        } else {
            default
        }
    }
    /// GetBool returns false at end of input. Only byte 1 means true.
    pub fn get_bool_net8(&mut self) -> bool {
        self.bool_or(false)
    }
    /// JSGetBool returns true at end of input, unlike GetBool.
    pub fn js_get_bool_net8(&mut self) -> bool {
        self.bool_or(true)
    }
    /// Nullable fields distinguish a missing tag from a missing value.
    pub fn get_nullable_bool_net8(&mut self) -> Result<Option<bool>> {
        self.get_net8()
    }
    /// Add(ushort) uses an unsigned varint, including in nullable fields.
    pub fn get_ushort_net8(&mut self) -> Result<u16> {
        self.get_net8()
    }
    pub fn get_nullable_ushort_net8(&mut self) -> Result<Option<u16>> {
        self.get_net8()
    }
}

// Biser reserves one byte for the length, then moves any payload bytes
// displaced by a wider varint to the end of the collection.
pub(crate) fn collection(mut items: Vec<u8>, b: &mut Vec<u8>) {
    b.push(0);
    let start = b.len();
    varint(items.len() as u64, b);
    items.rotate_left(b.len() - start - 1);
    b.extend(items)
}
pub(crate) fn unpack_collection<'a>(b: &mut &'a [u8]) -> Result<Cow<'a, [u8]>> {
    check(b.first() == Some(&0), "missing Biser collection")?;
    *b = &b[1..];
    collection_body(b)
}
fn collection_frame<'a>(b: &mut &'a [u8]) -> Result<(&'a [u8], usize)> {
    let start = b.len();
    let len = usize::try_from(read_varint(b)?).map_err(|_| invalid("Biser length overflow"))?;
    let rotate = start - b.len() - 1;
    check(
        len <= b.len()
            && rotate <= 4
            && (rotate == 0 || len >= 1usize << (7 * rotate))
            && len <= i32::MAX as usize,
        "invalid Biser collection",
    )?;
    let (frame, tail) = b.split_at(len);
    *b = tail;
    Ok((frame, rotate))
}

fn collection_body<'a>(b: &mut &'a [u8]) -> Result<Cow<'a, [u8]>> {
    let (body, rotate) = collection_frame(b)?;
    let mut data = Cow::Borrowed(body);
    if rotate != 0 {
        data.to_mut().rotate_right(rotate);
    }
    Ok(data)
}

impl<T: BiserEncode + ?Sized> BiserEncode for &T {
    const TAGGED: bool = T::TAGGED;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        (*self).write(out)
    }
}
impl<T: BiserEncode> BiserEncode for Option<T> {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        if let Some(value) = self {
            if !T::TAGGED {
                out.bytes.push(0)
            }
            value.write(out)
        } else {
            out.bytes.push(1);
            Ok(())
        }
    }
}
impl<T: BiserDecode> BiserDecode for Option<T> {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        if T::TAGGED {
            if input.bytes.first() == Some(&1) {
                input.bytes = &input.bytes[1..];
                return Ok(None);
            }
        } else if input.check_null()? {
            return Ok(None);
        }
        T::read(input).map(Some)
    }
}
macro_rules! integer {
    ($ty:ty,$signed:expr) => {
        impl BiserEncode for $ty {
            fn write(&self, out: &mut Encoder) -> Result<()> {
                let bits = if $signed {
                    encode_zig_zag(*self as i64)
                } else {
                    *self as u64
                };
                varint(bits, &mut out.bytes);
                Ok(())
            }
        }
        impl BiserDecode for $ty {
            fn read(input: &mut Decoder<'_>) -> Result<Self> {
                let v = read_varint(&mut input.bytes)?;
                let n = if $signed {
                    decode_zig_zag(v) as i128
                } else {
                    v as i128
                };
                Self::try_from(n).map_err(|_| invalid("Biser integer overflow"))
            }
        }
    };
}
integer!(i16, true);
integer!(i32, true);
integer!(i64, true);
integer!(u16, false);
integer!(u32, false);
integer!(u64, false);
macro_rules! octet {
    ($ty:ty) => {
        impl BiserEncode for $ty {
            fn write(&self, out: &mut Encoder) -> Result<()> {
                out.bytes.push(*self as u8);
                Ok(())
            }
        }
        impl BiserDecode for $ty {
            fn read(input: &mut Decoder<'_>) -> Result<Self> {
                Ok(input.tag()? as Self)
            }
        }
    };
}
octet!(i8);
octet!(u8);
impl BiserEncode for bool {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        u8::from(*self).write(out)
    }
}
impl BiserDecode for bool {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        match input.tag()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("invalid Biser boolean")),
        }
    }
}
macro_rules! float {
    ($ty:ty) => {
        impl BiserEncode for $ty {
            fn write(&self, out: &mut Encoder) -> Result<()> {
                self.to_bits().write(out)
            }
        }
        impl BiserDecode for $ty {
            fn read(input: &mut Decoder<'_>) -> Result<Self> {
                Ok(Self::from_bits(input.get()?))
            }
        }
    };
}
float!(f32);
float!(f64);

impl BiserEncode for [u8] {
    const TAGGED: bool = true;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        if self.is_empty() {
            out.bytes.push(2)
        } else {
            check(
                self.len() <= i32::MAX as usize,
                "Biser byte array too large",
            )?;
            out.bytes.push(0);
            varint(self.len() as u64, &mut out.bytes);
            out.bytes.extend(self);
        }
        Ok(())
    }
}
impl<'a> Decoder<'a> {
    fn blob(&mut self) -> Result<&'a [u8]> {
        match self.tag()? {
            2 => Ok(&[]),
            0 => {
                let len = self.get::<u32>()? as usize;
                self.take(len)
            }
            _ => Err(invalid("expected non-null Biser byte array")),
        }
    }
    /// DBreeze.Net8 GetString, including the UTF-8 replacement fallback.
    /// Use `get::<Option<String>>()` to reject malformed input instead.
    pub fn get_string_net8(&mut self) -> Result<Option<String>> {
        let mut cursor = Decoder::new(self.bytes);
        let value = if cursor.bytes.first() == Some(&1) {
            cursor.tag()?;
            None
        } else {
            Some(String::from_utf8_lossy(cursor.blob()?).into_owned())
        };
        self.bytes = cursor.bytes;
        Ok(value)
    }
}
impl BiserDecode for Vec<u8> {
    const TAGGED: bool = true;
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        Ok(input.blob()?.to_vec())
    }
}
impl BiserEncode for Vec<u8> {
    const TAGGED: bool = true;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        self.as_slice().write(out)
    }
}
impl BiserEncode for str {
    const TAGGED: bool = true;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        self.as_bytes().write(out)
    }
}
impl BiserEncode for String {
    const TAGGED: bool = true;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        self.as_str().write(out)
    }
}
/// Biser's ordinary string format is UTF-8. Invalid UTF-16 units are
/// replaced during encoding. Use JS string fields to retain all units.
impl BiserEncode for Utf16String {
    const TAGGED: bool = true;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        String::from_utf16_lossy(&self.0).write(out)
    }
}
impl BiserDecode for Utf16String {
    const TAGGED: bool = true;
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        Ok(Self(input.get::<String>()?.encode_utf16().collect()))
    }
}
impl BiserDecode for String {
    const TAGGED: bool = true;
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        String::from_utf8(input.get()?).map_err(|_| invalid("invalid Biser UTF-8"))
    }
}
/// One System.Char, which can include a single surrogate code unit.
/// Binary Biser and UTF-8 JSON replace a standalone surrogate with U+FFFD.
/// Use get_json_utf16 or js_add_utf16 when the original units matter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Utf16Unit(pub u16);

impl Utf16Unit {
    fn scalar(self) -> char {
        char::from_u32(self.0.into()).unwrap_or(char::REPLACEMENT_CHARACTER)
    }
    fn first(value: &str) -> Result<Self> {
        value
            .encode_utf16()
            .next()
            .map(Self)
            .ok_or_else(|| invalid("empty .NET character"))
    }
}
impl BiserEncode for Utf16Unit {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        self.scalar().write(out)
    }
}
impl BiserDecode for Utf16Unit {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        Self::first(&String::from_utf8_lossy(input.blob()?))
    }
}
impl BiserEncode for char {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        check(self.len_utf16() == 1, "Biser char exceeds one UTF-16 unit")?;
        self.encode_utf8(&mut [0; 4]).write(out)
    }
}
impl BiserDecode for char {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        let s = input.get::<String>()?;
        let mut chars = s.chars();
        let c = chars
            .next()
            .ok_or_else(|| invalid("missing Biser character"))?;
        check(
            chars.next().is_none() && c.len_utf16() == 1,
            "invalid Biser char",
        )?;
        Ok(c)
    }
}
impl BiserEncode for Guid {
    const TAGGED: bool = true;
    fn write(&self, out: &mut Encoder) -> Result<()> {
        self.0.as_slice().write(out)
    }
}
impl BiserDecode for Guid {
    const TAGGED: bool = true;
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        Ok(Self(array(&input.get::<Vec<u8>>()?)?))
    }
}
const MAX_TICKS: u64 = 3_155_378_975_999_999_999;
impl BiserEncode for DateTime {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        check(self.0 <= MAX_TICKS, "invalid ticks")?;
        (self.0 as i64).write(out)
    }
}
impl BiserDecode for DateTime {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        let ticks = input.get::<i64>()? as u64;
        check(ticks <= MAX_TICKS, "invalid ticks")?;
        Ok(Self(ticks))
    }
}
impl BiserEncode for DecimalBits {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        Decimal::try_from(*self)?;
        for word in self.0 {
            (word as i32).write(out)?;
        }
        Ok(())
    }
}
impl BiserDecode for DecimalBits {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        let mut words = [0; 4];
        for word in &mut words {
            *word = input.get::<i32>()? as u32;
        }
        let result = Self(words);
        Decimal::try_from(result)?;
        Ok(result)
    }
}
impl BiserEncode for Decimal {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        DecimalBits::try_from(*self)?.write(out)
    }
}
impl BiserDecode for Decimal {
    fn read(input: &mut Decoder<'_>) -> Result<Self> {
        Self::try_from(input.get::<DecimalBits>()?)
    }
}
