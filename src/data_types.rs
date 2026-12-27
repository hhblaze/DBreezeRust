//! Ordered DBreeze encodings. Values carry no type tag on disk.
use crate::{Result, array, check, invalid};
use std::borrow::Cow;
pub trait Encode {
    fn encode(&self) -> Result<Vec<u8>>;
    /// Optional allocation-free encoding for non-null keys and values.
    /// Return Some only when these bytes are exactly the result of both
    /// encode_value() and (for Key types) encode_optional_key(). None
    /// requests the usual conversions, including their null/error behavior.
    fn borrowed_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Option<&'a [u8]> {
        None
    }
    /// Full DBreeze value conversion. A null record is distinct from an
    /// empty byte string and from the fixed-width low-level null encoding.
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        self.encode().map(Some)
    }
    /// Bytes used in a .NET object array. Boxing a present `Nullable<T>`
    /// exposes the underlying T and omits the nullable field marker.
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        self.encode_value()
    }
    /// Borrow the encoded component of an object array when possible.
    /// Must agree with encode_boxed(), including nulls and errors.
    /// None signals a null object. An object whose converted byte array
    /// is null contributes an empty slice to the concatenation.
    fn boxed_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Option<Cow<'a, [u8]>>> {
        self.encode_boxed().map(|bytes| bytes.map(Cow::Owned))
    }
}
pub trait Decode: Sized {
    fn decode(bytes: &[u8]) -> Result<Self>;

    /// Decode the head of a merged scan. When decoding changes a key's
    /// representation, replace the buffer with the bytes of the decoded
    /// key. Canonical codecs can use the original bytes for ordering.
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        Self::decode(bytes)
    }
}
/// Conversion for stand-alone keys. Components of object indexes use
/// `Encode::encode_boxed` instead, just like .NET object arrays.
pub trait Key: Encode {
    /// Whether this key compares equal to a freshly decoded copy under
    /// the CLR's default collection comparer. Reference types can opt out
    /// of address reuse when a dictionary or set is replaced.
    fn matches_reloaded_key(&self) -> bool {
        true
    }
    /// True exactly when encode_optional_key would return None. Lets point
    /// lookups handle a null key without allocating or encoding it twice.
    fn is_null_key(&self) -> bool {
        false
    }
    /// CLR key conversion may yield a null array for a text wrapper whose
    /// value is null. A null result is not a usable table key.
    fn encode_optional_key(&self) -> Result<Option<Vec<u8>>> {
        if self.is_null_key() {
            Ok(None)
        } else {
            self.encode_key().map(Some)
        }
    }
    fn encode_key(&self) -> Result<Vec<u8>> {
        self.encode()
    }
    /// Borrow the ordered key for a lookup. The result must have the
    /// same bytes or error as encode_key(). Custom key types work as is.
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        self.encode_key().map(Cow::Owned)
    }
}
impl<T: Encode + ?Sized> Encode for &T {
    fn encode(&self) -> Result<Vec<u8>> {
        (*self).encode()
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        (*self).encode_value()
    }
    fn borrowed_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Option<&'a [u8]> {
        T::borrowed_bytes(*self, scratch)
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        (*self).encode_boxed()
    }
    fn boxed_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Option<Cow<'a, [u8]>>> {
        T::boxed_bytes(*self, scratch)
    }
}
impl<T: Key + ?Sized> Key for &T {
    fn matches_reloaded_key(&self) -> bool {
        T::matches_reloaded_key(*self)
    }
    fn is_null_key(&self) -> bool {
        T::is_null_key(*self)
    }
    fn encode_optional_key(&self) -> Result<Option<Vec<u8>>> {
        T::encode_optional_key(*self)
    }
    fn encode_key(&self) -> Result<Vec<u8>> {
        T::encode_key(*self)
    }
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        T::key_bytes(*self, scratch)
    }
}
// Only for built-ins whose standalone key and boxed encodings coincide.
macro_rules! boxed_key {
    () => {
        fn boxed_bytes<'a>(
            &'a self,
            scratch: &'a mut [u8; 16],
        ) -> crate::Result<Option<std::borrow::Cow<'a, [u8]>>> {
            self.key_bytes(scratch).map(Some)
        }
    };
}
macro_rules! boxed_nullable {
    () => {
        fn boxed_bytes<'a>(
            &'a self,
            scratch: &'a mut [u8; 16],
        ) -> crate::Result<Option<std::borrow::Cow<'a, [u8]>>> {
            match self {
                Some(v) => v.boxed_bytes(scratch),
                None => Ok(None),
            }
        }
    };
}
// Only infallible built-ins that always borrow in key_bytes().
macro_rules! borrowed_key {
    () => {
        fn borrowed_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Option<&'a [u8]> {
            match self.key_bytes(scratch) {
                Ok(Cow::Borrowed(bytes)) => Some(bytes),
                _ => None,
            }
        }
    };
}
macro_rules! integer {
 ($($t:ty => $flip:expr),*) => {$(
 impl Encode for $t{boxed_key!();borrowed_key!();fn encode(&self)->Result<Vec<u8>>{Ok((*self ^ $flip).to_be_bytes().to_vec())}}
 impl Decode for $t{fn decode(b:&[u8])->Result<Self>{Ok(<$t>::from_be_bytes(array(b)?) ^ $flip)}}
 impl Key for $t{
    fn key_bytes<'a>(&'a self,scratch:&'a mut [u8;16])->Result<Cow<'a,[u8]>>{
        let bytes=(*self ^ $flip).to_be_bytes();
        scratch[..bytes.len()].copy_from_slice(&bytes);
        Ok(Cow::Borrowed(&scratch[..bytes.len()]))
    }
 }
 )*}
}
integer!(i8=>i8::MIN,i16=>i16::MIN,i32=>i32::MIN,i64=>i64::MIN,u8=>0,u16=>0,u32=>0,u64=>0);
impl Encode for bool {
    fn boxed_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Option<Cow<'a, [u8]>>> {
        scratch[0] = u8::from(*self);
        Ok(Some(Cow::Borrowed(&scratch[..1])))
    }
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(vec![*self as u8])
    }
}
impl Decode for bool {
    fn decode(b: &[u8]) -> Result<Self> {
        match b {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(invalid("invalid boolean")),
        }
    }
}
impl Key for bool {
    fn encode_key(&self) -> Result<Vec<u8>> {
        use crate::exceptions::{DBreezeErrorCode, DBreezeException};
        Err(
            DBreezeException::throw(DBreezeErrorCode::UnsupportedType, "System.Boolean", None)?
                .into(),
        )
    }
}
impl Encode for Option<bool> {
    boxed_nullable!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(vec![self.map_or(2, u8::from)])
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(Encode::encode).transpose()
    }
}
impl Decode for Option<bool> {
    fn decode(b: &[u8]) -> Result<Self> {
        if b == [2] {
            Ok(None)
        } else {
            bool::decode(b).map(Some)
        }
    }
}
/// A separately allocated CLR byte[] used as a dictionary or set key.
/// Even an empty instance differs from the shared `Array.Empty<byte>()`.
/// Use a plain empty byte slice for the shared instance.
#[derive(Clone, Copy, Debug)]
pub struct Net8ArrayKey<'a>(pub &'a [u8]);
impl Encode for Net8ArrayKey<'_> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.0.encode()
    }
}
impl Key for Net8ArrayKey<'_> {
    fn matches_reloaded_key(&self) -> bool {
        false
    }
    fn key_bytes<'a>(&'a self, _: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(self.0))
    }
}
impl Encode for [u8] {
    boxed_key!();
    borrowed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.to_vec())
    }
}
impl Key for [u8] {
    fn matches_reloaded_key(&self) -> bool {
        self.is_empty()
    }
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(self))
    }
}
impl<const N: usize> Encode for [u8; N] {
    boxed_key!();
    borrowed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.to_vec())
    }
}
impl<const N: usize> Key for [u8; N] {
    fn matches_reloaded_key(&self) -> bool {
        self.is_empty()
    }
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(self))
    }
}
impl<const N: usize> Decode for [u8; N] {
    fn decode(b: &[u8]) -> Result<Self> {
        array(b)
    }
}
impl Encode for Vec<u8> {
    boxed_key!();
    borrowed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.clone())
    }
}
impl Decode for Vec<u8> {
    fn decode(b: &[u8]) -> Result<Self> {
        Ok(b.to_vec())
    }
}
impl Key for Vec<u8> {
    fn matches_reloaded_key(&self) -> bool {
        self.is_empty()
    }
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(self))
    }
}
impl Encode for str {
    boxed_key!();
    borrowed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.as_bytes().to_vec())
    }
}
impl Encode for String {
    boxed_key!();
    borrowed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        self.as_str().encode()
    }
}
impl Decode for String {
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        let key = Self::decode(bytes)?;
        if key.as_bytes() != bytes.as_slice() {
            bytes.clear();
            bytes.extend_from_slice(key.as_bytes());
        }
        Ok(key)
    }
    fn decode(b: &[u8]) -> Result<Self> {
        // DBreeze uses Encoding.UTF8's replacement fallback for stored values.
        Ok(String::from_utf8_lossy(b).into_owned())
    }
}

/// Internal names and recovery records must never be repaired into a
/// different identifier by substituting U+FFFD.
pub(crate) fn strict_string(bytes: &[u8]) -> Result<String> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| invalid("invalid UTF-8"))
}

#[test]
fn string_values_replace_malformed_utf8_but_metadata_rejects_it() {
    for bytes in [
        &[0xff][..],
        &[0xed, 0xa0, 0x80],
        &[0xf0, 0x9f, 0x90],
        b"a\xffb",
    ] {
        assert_eq!(
            String::decode(bytes).unwrap(),
            DbUtf8::from_bytes(bytes).get()
        );
        assert!(strict_string(bytes).is_err());
    }
    assert_eq!(strict_string("🐝".as_bytes()).unwrap(), "🐝");
}
impl Key for str {
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(self.as_bytes()))
    }
}
impl Key for String {
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(self.as_bytes()))
    }
}
mod registry;
pub use registry::{Net8DataTypesConvertor, RegistryField};
mod convert_back;
pub use convert_back::FromDbValue;
mod enums;
mod nullable_keys;
pub use enums::{DbEnum, EnumInteger, EnumProperty, EnumValue, NamedEnum};
mod clr_text;
pub use crate::utils::biser::{Utf16String, Utf16Unit};
pub use clr_text::{DbText, DbTextEncoding};
mod text;
pub use text::{DataTypesConvertor, DbAscii, DbObject, DbUnicode, DbUtf8};
mod custom;
pub use custom::{Net8CustomSerializator, Net8DbCustomSerializer};
mod serialization;
pub use serialization::{
    CustomSerializator, DateOnly, DateTimeOffset, DbByteArray, DbCustomSerializer, DbDateTime,
    DbMJson, DbXml, JsonSerializator, TimeOnly, XmlAttributes, XmlElement, XmlNeighbourSelection64,
    XmlSerializator, XmlValue,
};
impl Encode for char {
    boxed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        check(self.len_utf16() == 1, ".NET char requires one UTF-16 unit")?;
        Ok((*self as u16).to_le_bytes().to_vec())
    }
}
impl Decode for char {
    fn decode(b: &[u8]) -> Result<Self> {
        char::from_u32(u16::from_le_bytes(array(b)?) as u32).ok_or_else(|| invalid("invalid char"))
    }
}
impl Key for char {
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        check(self.len_utf16() == 1, ".NET char requires one UTF-16 unit")?;
        scratch[..2].copy_from_slice(&(*self as u16).to_le_bytes());
        Ok(Cow::Borrowed(&scratch[..2]))
    }
}
/// Bytes in Guid.ToByteArray() order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid(pub [u8; 16]);
impl Encode for Guid {
    boxed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        self.0.encode()
    }
}
impl Decode for Guid {
    fn decode(b: &[u8]) -> Result<Self> {
        Ok(Self(array(b)?))
    }
}
impl Key for Guid {
    fn key_bytes<'a>(&'a self, _scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(&self.0))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime(pub u64);
impl Encode for DateTime {
    boxed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        check(self.0 <= 3155378975999999999, "invalid ticks")?;
        self.0.encode()
    }
}
impl Decode for DateTime {
    fn decode(b: &[u8]) -> Result<Self> {
        let t = Self(u64::decode(b)?);
        check(t.0 <= 3155378975999999999, "invalid ticks")?;
        Ok(t)
    }
}
impl Key for DateTime {
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        check(self.0 <= 3155378975999999999, "invalid ticks")?;
        self.0.key_bytes(scratch)
    }
}
// The longest encoded input uses 15 significant digits and a three-digit
// decimal exponent. A stored mantissa can have up to 17 digits and the
// untrusted exponent can occupy five digits. Both fit in 32 stack bytes.
fn float_text(buffer: &mut [u8; 32], args: std::fmt::Arguments<'_>) -> Result<usize> {
    use std::io::Write;
    let mut dst = &mut buffer[..];
    dst.write_fmt(args)?;
    Ok(32 - dst.len())
}

macro_rules! real {
    ($t:ty,$precision:expr,$bias:expr,$max:expr,$header:expr,$len:expr,$factor:expr,$write:ident,$error:ident) => {
        fn $write(n: $t, field: &mut [u8]) -> Result<()> {
            if !n.is_finite() {
                return Err(crate::utils::FieldError::$error.into());
            }
            let mut text = [0; 32];
            let length = float_text(&mut text, format_args!("{:.*e}", $precision, n.abs()))?;
            let s = std::str::from_utf8(&text[..length]).map_err(|_| invalid("bad float"))?;
            let (mant, exp) = s.split_once('e').ok_or_else(|| invalid("bad float"))?;
            let exp: i32 = exp.parse().map_err(|_| invalid("bad exponent"))?;
            let mut m = mant
                .bytes()
                .filter(u8::is_ascii_digit)
                .fold(0u64, |m, d| m * 10 + (d - b'0') as u64)
                * $factor;
            let service = if n >= 0.0 {
                (1 << ($header * 8 - 1)) + $bias + exp
            } else {
                m = !m;
                $max - exp
            };
            field[..$header].copy_from_slice(&(service as u16).to_be_bytes()[2 - $header..]);
            field[$header..].copy_from_slice(&m.to_be_bytes()[8 - $len..]);
            Ok(())
        }
        impl Encode for $t {
            boxed_key!();
            fn encode(&self) -> Result<Vec<u8>> {
                let mut field = [0; $header + $len];
                $write(*self, &mut field)?;
                Ok(field.to_vec())
            }
        }
        impl Key for $t {
            fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
                let bytes = &mut scratch[..$header + $len];
                $write(*self, bytes)?;
                Ok(Cow::Borrowed(bytes))
            }
        }
        impl Decode for $t {
            fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
                // Several mantissas can decode to the same value. The
                // reference queue uses the value's normalized representation.
                let key = Self::decode(bytes)?;
                $write(key, bytes)?;
                Ok(key)
            }
            fn decode(b: &[u8]) -> Result<Self> {
                check(b.len() == $header + $len, "bad float width")?;
                let negative = b[0] & 128 == 0;
                let service = b[..$header].iter().fold(0i32, |v, &x| v * 256 + x as i32);
                let exp = if negative {
                    $max - service
                } else {
                    service - (1 << ($header * 8 - 1)) - $bias
                };
                let m = b[$header..].iter().fold(0u64, |v, &x| {
                    v * 256 + (if negative { !x } else { x }) as u64
                });
                // The public decoder normalizes double by the actual
                // number of digits. Single pads to at least seven.
                if m == 0 {
                    return Ok(if negative && $len == 3 { -0.0 } else { 0.0 });
                }
                // Rounding to 15 significant digits puts the stored finite
                // double endpoints just beyond IEEE range. Only these two
                // encodings must round-trip as keys in DBreeze 1.144.
                if $len == 7 && exp == $max && m == 1_797_693_134_862_320 {
                    return Ok(if negative { <$t>::MIN } else { <$t>::MAX });
                }
                let width = m.ilog10() as i32;
                let shift = if $len == 3 { width.max(6) } else { width };
                let mut text = [0; 32];
                let length = float_text(&mut text, format_args!("{}e{}", m, exp - shift))?;
                let n = std::str::from_utf8(&text[..length])
                    .map_err(|_| invalid("bad float"))?
                    .parse::<$t>()
                    .map_err(|_| invalid("bad float"))?;
                Ok(if negative { -n } else { n })
            }
        }
    };
}
real!(f32, 6, 45, 38, 1, 3, 1, write_single, ArgumentOutOfRange);
real!(f64, 14, 324, 308, 2, 7, 10, write_double, Argument);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    pub coefficient: i128,
    pub scale: u8,
}
impl Encode for Decimal {
    boxed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.encode_signed(self.coefficient < 0)?.to_vec())
    }
}
// The .NET 8 writer uses (byte)(Math.Log10((double)coefficient) + 1).
// Its Decimal -> Double conversion and libm rounding can move the switch
// below a power of ten. These are the first coefficients for digit counts
// 1..=29 in the pinned DLL. Reproduce via DecimalFields.Thresholds and
// compare on each target before changing this file format.
const DECIMAL_DIGITS: [u128; 29] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
    10_000_000_000,
    100_000_000_000,
    1_000_000_000_000,
    10_000_000_000_000,
    100_000_000_000_000,
    999_999_999_999_998,
    9_999_999_999_999_939,
    99_999_999_999_999_593,
    999_999_999_999_995_969,
    9_999_999_999_999_960_576,
    99_999_999_999_999_598_080,
    999_999_999_999_995_871_489,
    9_999_999_999_999_959_105_665,
    99_999_999_999_999_597_346_833,
    999_999_999_999_995_889_581_952,
    9_999_999_999_999_959_030_038_400,
    99_999_999_999_999_583_857_935_617,
    999_999_999_999_995_958_838_429_184,
    9_999_999_999_999_958_901_189_509_377,
];
impl Decimal {
    fn encode_signed(&self, neg: bool) -> Result<[u8; 15]> {
        let mut m = self.coefficient.unsigned_abs();
        check(m < 1 << 96 && self.scale <= 28, "invalid Decimal")?;
        let digits = DECIMAL_DIGITS.partition_point(|&limit| limit <= m) as u8;
        let mut exp = 29 + digits - self.scale;
        let mut last = 0;
        if digits == 29 {
            last = (m % 10) as u8;
            m /= 10;
        } else {
            m *= 10u128.pow((28 - digits) as u32);
        }
        if neg {
            exp = (!exp) & 63;
            m = !m;
            last = !last;
        }
        let mut b = [0; 15];
        b[0] = exp | if neg { 0 } else { 128 } | if (digits > self.scale) != neg { 64 } else { 0 };
        b[1..13].copy_from_slice(&m.to_be_bytes()[4..]);
        b[13] = (last << 3) | (self.scale >> 3);
        b[14] = (self.scale << 5) | digits;
        Ok(b)
    }
}
impl Decode for Decimal {
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        let key = Self::decode(bytes)?;
        // System.Decimal retains the sign of zero, unlike the coefficient.
        let field = key.encode_signed(bytes[0] & 128 == 0)?;
        bytes.copy_from_slice(&field);
        Ok(key)
    }
    fn decode(b: &[u8]) -> Result<Self> {
        check(b.len() == 15, "invalid Decimal width")?;
        let neg = b[0] & 128 == 0;
        let digits = b[14] & 31;
        // The reference masks two scale bits here and ignores bit 2.
        // Counts 30 and 31 leave the 96-bit coefficient unchanged.
        let scale = ((b[13] & 3) << 3) | (b[14] >> 5);
        let mut m = b[1..13]
            .iter()
            .fold(0i128, |m, &x| m * 256 + (if neg { !x } else { x }) as i128);
        if digits == 29 {
            m = m * 10 + ((if neg { !b[13] } else { b[13] }) >> 3) as i128;
        } else if digits < 28 {
            m /= 10i128.pow((28 - digits) as u32);
        }
        // The reference builds a decimal before applying the scale.
        if m >= 1 << 96 {
            return Err(crate::utils::FieldError::Overflow.into());
        }
        if scale > 28 {
            return Err(crate::utils::FieldError::Argument.into());
        }
        Ok(Self {
            coefficient: if neg { -m } else { m },
            scale,
        })
    }
}
impl Key for Decimal {
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        scratch[..15].copy_from_slice(&self.encode_signed(self.coefficient < 0)?);
        Ok(Cow::Borrowed(&scratch[..15]))
    }
}
/// Four words in System.Decimal.GetBits order. Preserves negative zero,
/// which cannot be expressed as a signed integer coefficient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecimalBits(pub [u32; 4]);

impl TryFrom<Decimal> for DecimalBits {
    type Error = std::io::Error;
    fn try_from(value: Decimal) -> Result<Self> {
        let m = value.coefficient.unsigned_abs();
        check(m < 1 << 96 && value.scale <= 28, "invalid Decimal")?;
        let flags = (u32::from(value.coefficient < 0) << 31) | (u32::from(value.scale) << 16);
        Ok(Self([m as u32, (m >> 32) as u32, (m >> 64) as u32, flags]))
    }
}
impl TryFrom<DecimalBits> for Decimal {
    type Error = std::io::Error;
    fn try_from(raw: DecimalBits) -> Result<Self> {
        let [lo, mid, hi, flags] = raw.0;
        let scale = (flags >> 16) as u8;
        check(
            flags & 0x7f00ffff == 0 && scale <= 28,
            "invalid Decimal flags",
        )?;
        let m = i128::from(lo) | (i128::from(mid) << 32) | (i128::from(hi) << 64);
        Ok(Self {
            coefficient: if flags >> 31 != 0 { -m } else { m },
            scale,
        })
    }
}
impl DecimalBits {
    /// Check a raw 15-byte decimal key against the pinned DBreeze.Net8
    /// encoder. Scan keys as `Vec<u8>` to detect older encodings without
    /// rewriting the table. Invalid widths or decimal payloads return Err.
    /// A mismatch by itself does not identify which writer produced the key.
    pub fn is_canonical_key(bytes: &[u8]) -> Result<bool> {
        Ok(Self::decode(bytes)?.field()?.as_slice() == bytes)
    }

    fn field(self) -> Result<[u8; 15]> {
        Decimal::try_from(self)?.encode_signed(self.0[3] >> 31 != 0)
    }
}
impl Encode for DecimalBits {
    boxed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.field()?.to_vec())
    }
}
impl Decode for DecimalBits {
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        let key = Self::decode(bytes)?;
        bytes.copy_from_slice(&key.field()?);
        Ok(key)
    }
    fn decode(b: &[u8]) -> Result<Self> {
        let mut words = Self::try_from(Decimal::decode(b)?)?;
        if b[0] & 128 == 0 {
            words.0[3] |= 1 << 31
        }
        Ok(words)
    }
}
impl Key for DecimalBits {
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        scratch[..15].copy_from_slice(&self.field()?);
        Ok(Cow::Borrowed(&scratch[..15]))
    }
}
macro_rules! nullable {
    ($($t:ty => $width:expr),*) => {$(
        impl Encode for Option<$t> {
    boxed_nullable!();
            fn encode_boxed(&self)->Result<Option<Vec<u8>>>{
                self.as_ref().map(Encode::encode).transpose()
            }
            fn encode(&self) -> Result<Vec<u8>> {
                Ok(self.encode_value()?.unwrap_or_else(|| vec![0; $width+1]))
            }
            fn encode_value(&self) -> Result<Option<Vec<u8>>> {
                let Some(v) = self else { return Ok(None) };
                let mut bytes = Vec::with_capacity($width+1);
                bytes.push(1);
                // The built-in fixed-width types in nullable! share their
                // key encoding with their payload. bool uses a separate codec.
                bytes.extend_from_slice(&v.key_bytes(&mut [0;16])?);
                Ok(Some(bytes))
            }
        }
        impl Decode for Option<$t> {
            fn decode(b: &[u8]) -> Result<Self> {
                check(b.len() == $width+1, "nullable width")?;
                match b[0] {
                    0 => Ok(None),
                    1 => <$t>::decode(&b[1..]).map(Some),
                    _ => Err(invalid("nullable marker")),
                }
            }
        }
    )*}
}
nullable!(u8=>1,i8=>1,u16=>2,i16=>2,u32=>4,i32=>4,u64=>8,i64=>8,f32=>4,f64=>9,Decimal=>15,DateTime=>8,char=>2);
nullable!(DecimalBits=>15);
pub fn to_bytes(parts: &[&dyn Encode]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for part in parts {
        bytes.extend(part.encode()?);
    }
    Ok(bytes)
}
/// ToIndex(Int32/Byte, params object[]). A present nullable component
/// contributes only the underlying value, without a field marker.
pub fn to_index(index: impl TryInto<u8>, parts: &[&dyn Encode]) -> Result<Vec<u8>> {
    let index = index
        .try_into()
        .ok()
        .filter(|n| *n != 0)
        .ok_or_else(|| invalid("DBreezeIndex: 1-255 is an allowed index region!"))?;
    crate::utils::BytesProcessing::append_objects(&[index], parts)?
        .ok_or_else(|| crate::utils::FieldError::NullReference.into())
}
