//! Scalar conversion for the public BytesProcessing functions.
//! Row decoding deliberately keeps strict length and marker validation.
use super::BytesProcessing;
use crate::{
    Decode, Encode, Result,
    data_types::{DateTime, Decimal},
    invalid,
};

/// Reference exception classes for absent or truncated field inputs,
/// invalid decimal flags and unsupported non-finite floating point values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldError {
    NullReference,
    InvalidCast,
    InvalidOperation,
    ObjectDisposed,
    IndexOutOfRange,
    ArgumentNull,
    ArgumentOutOfRange,
    Overflow,
    Argument,
    Format,
    FixedSizeAscii,
    FixedSizeUtf8,
}
impl FieldError {
    pub fn from_io(error: &std::io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
    pub fn exception_name(self) -> &'static str {
        match self {
            Self::NullReference => "NullReferenceException",
            Self::InvalidCast => "InvalidCastException",
            Self::InvalidOperation => "InvalidOperationException",
            Self::ObjectDisposed => "ObjectDisposedException",
            Self::IndexOutOfRange => "IndexOutOfRangeException",
            Self::ArgumentNull => "ArgumentNullException",
            Self::ArgumentOutOfRange => "ArgumentOutOfRangeException",
            Self::Overflow => "OverflowException",
            Self::Argument => "ArgumentException",
            Self::Format => "FormatException",
            Self::FixedSizeAscii | Self::FixedSizeUtf8 => "Exception",
        }
    }
}
impl std::fmt::Display for FieldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::FixedSizeAscii => "Fixed Size must be minimum 1",
            Self::FixedSizeUtf8 => "Fixed Size must be minimum 4 for UTF-8 text",
            _ => self.exception_name(),
        })
    }
}
impl std::error::Error for FieldError {}
impl From<FieldError> for std::io::Error {
    fn from(error: FieldError) -> Self {
        Self::new(std::io::ErrorKind::InvalidData, error)
    }
}

/// Equivalent of a scalar BytesProcessing.To_* conversion.
pub trait FromDbBytes: Sized {
    fn from_db_bytes(bytes: &[u8]) -> Result<Self>;
    /// Also accepts a null CLR array. For nullable fields use `Option<T>`
    /// as the receiver independently of this input's nullability.
    fn from_optional_db_bytes(bytes: Option<&[u8]>) -> Result<Self> {
        Self::from_db_bytes(bytes.ok_or(FieldError::NullReference)?)
    }
}

macro_rules! field {
    ($t:ty,$width:literal $(,$null:ident)?) => {
        impl FromDbBytes for $t {
            fn from_db_bytes(bytes: &[u8]) -> Result<Self> {
                Self::decode(
                    bytes
                        .get(..$width)
                        .ok_or(FieldError::IndexOutOfRange)?,
                )
            }
            $(fn from_optional_db_bytes(bytes:Option<&[u8]>)->Result<Self>{
                // DBreeze uses AsSpan for these types, turning null into
                // an empty span before reading the first byte.
                Self::from_db_bytes(bytes.ok_or(FieldError::$null)?)
            })?
        }
        optional!($t, $width);
    };
}
macro_rules! optional {
    ($t:ty,$width:literal) => {
        impl FromDbBytes for Option<$t> {
            fn from_optional_db_bytes(bytes: Option<&[u8]>) -> Result<Self> {
                bytes.map_or(Ok(None), Self::from_db_bytes)
            }
            fn from_db_bytes(bytes: &[u8]) -> Result<Self> {
                if bytes.len() != $width + 1 || bytes[0] == 0 {
                    return Ok(None);
                }
                <$t>::from_db_bytes(&bytes[1..]).map(Some)
            }
        }
    };
}

field!(u8, 1);
field!(i8, 1, IndexOutOfRange);
field!(u16, 2);
field!(i16, 2);
field!(u32, 4);
field!(i32, 4);
field!(u64, 8);
field!(i64, 8);
field!(f32, 4, IndexOutOfRange);
field!(f64, 9, IndexOutOfRange);
field!(Decimal, 15);
field!(crate::data_types::DecimalBits, 15);
impl FromDbBytes for DateTime {
    fn from_db_bytes(bytes: &[u8]) -> Result<Self> {
        let ticks = u64::from_db_bytes(bytes)?;
        if ticks > 3155378975999999999 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        Ok(DateTime(ticks))
    }
}
optional!(DateTime, 8);

impl FromDbBytes for bool {
    fn from_db_bytes(bytes: &[u8]) -> Result<Self> {
        bytes
            .first()
            .map(|b| *b == 1)
            .ok_or_else(|| FieldError::IndexOutOfRange.into())
    }
}
impl FromDbBytes for Option<bool> {
    fn from_optional_db_bytes(bytes: Option<&[u8]>) -> Result<Self> {
        bytes.map_or(Ok(None), Self::from_db_bytes)
    }
    fn from_db_bytes(bytes: &[u8]) -> Result<Self> {
        match bytes {
            [2] => Ok(None),
            [b] => Ok(Some(*b == 1)),
            _ => Ok(None),
        }
    }
}
impl FromDbBytes for char {
    fn from_optional_db_bytes(bytes: Option<&[u8]>) -> Result<Self> {
        Self::from_db_bytes(bytes.ok_or(FieldError::ArgumentNull)?)
    }
    fn from_db_bytes(bytes: &[u8]) -> Result<Self> {
        let unit = BytesProcessing::first_utf16_unit(bytes)?;
        char::from_u32(u32::from(unit))
            .ok_or_else(|| invalid("surrogate requires first_utf16_unit"))
    }
}
optional!(char, 2);

impl BytesProcessing {
    /// To_Char for a possibly null CLR array.
    pub fn first_utf16_unit_from_array(bytes: Option<&[u8]>) -> Result<u16> {
        Self::first_utf16_unit(bytes.ok_or(FieldError::ArgumentNull)?)
    }
    /// First .NET char from Encoding.Unicode.GetChars. Like .NET, replace
    /// an unmatched surrogate or a trailing odd byte with U+FFFD. A valid
    /// pair returns its high surrogate as a raw UTF-16 code unit.
    pub fn first_utf16_unit(bytes: &[u8]) -> Result<u16> {
        match *bytes {
            [] => Err(FieldError::IndexOutOfRange.into()),
            [_] => Ok(0xfffd),
            [a, b, ..] => {
                let v = u16::from_le_bytes([a, b]);
                match v {
                    0xd800..=0xdbff if matches!(bytes.get(3), Some(0xdc..=0xdf)) => Ok(v),
                    0xd800..=0xdfff => Ok(0xfffd),
                    _ => Ok(v),
                }
            }
        }
    }
    /// Encode a standalone .NET char, including a surrogate code unit.
    pub fn utf16_unit_bytes(unit: u16) -> [u8; 2] {
        if (0xd800..=0xdfff).contains(&unit) {
            0xfffdu16.to_le_bytes()
        } else {
            unit.to_le_bytes()
        }
    }
    /// Nullable .NET char as a presence marker and a single UTF-16 unit.
    /// Unpaired surrogates follow Encoding.Unicode replacement behavior.
    pub fn nullable_utf16_unit_bytes(unit: Option<u16>) -> [u8; 3] {
        let Some(unit) = unit else { return [0; 3] };
        let [lo, hi] = Self::utf16_unit_bytes(unit);
        [1, lo, hi]
    }
    /// ToBytes(object[]). Empty arrays produce null. A null element has
    /// no runtime type, so the reference rejects it.
    pub fn to_bytes(parts: &[&dyn Encode]) -> Result<Option<Vec<u8>>> {
        if parts.is_empty() {
            return Ok(None);
        }
        Self::required_objects(&[], parts)
    }
    /// ToBytes(object, params object[]). A null receiver produces null.
    pub fn to_bytes_with_first(
        first: &dyn Encode,
        parts: &[&dyn Encode],
    ) -> Result<Option<Vec<u8>>> {
        let mut scratch = [0; 16];
        let Some(bytes) = first.boxed_bytes(&mut scratch)? else {
            return Ok(None);
        };
        if parts.is_empty() {
            return Ok(Some(bytes.into_owned()));
        }
        Self::required_objects(&bytes, parts)
    }
    fn required_objects(buffer: &[u8], parts: &[&dyn Encode]) -> Result<Option<Vec<u8>>> {
        Self::append_objects(buffer, parts)?
            .map(Some)
            .ok_or_else(|| FieldError::NullReference.into())
    }
    /// Stop at the first null object. Index construction drops the index,
    /// while ToBytes and ToIndex reject the missing runtime type.
    pub(crate) fn append_objects(prefix: &[u8], parts: &[&dyn Encode]) -> Result<Option<Vec<u8>>> {
        if parts.is_empty() {
            return Ok(Some(prefix.to_vec()));
        }
        if prefix.is_empty() && parts.len() == 1 {
            return Ok(parts[0]
                .boxed_bytes(&mut [0; 16])?
                .map(std::borrow::Cow::into_owned));
        }
        // Convert once in argument order, before checking the total size.
        // A later null or serializer exception takes precedence over overflow.
        // Keep common keys on the stack. For longer lists keep every borrowed
        // slice alive, so repeated references never cause a large partial copy.
        const INLINE: usize = 8;
        let mut slots = [[0; 16]; INLINE];
        let mut small: [std::borrow::Cow<'_, [u8]>; INLINE] = Default::default();
        let mut more_slots = Vec::new();
        let mut more_fields = Vec::new();
        let n = parts.len();
        let (scratch, fields) = if n <= INLINE {
            (&mut slots[..n], &mut small[..n])
        } else {
            more_slots
                .try_reserve_exact(n)
                .map_err(|_| std::io::ErrorKind::OutOfMemory)?;
            more_fields
                .try_reserve_exact(n)
                .map_err(|_| std::io::ErrorKind::OutOfMemory)?;
            more_slots.resize(n, [0; 16]);
            more_fields.resize_with(n, Default::default);
            (&mut more_slots[..], &mut more_fields[..])
        };
        let mut total = prefix.len() as u64;
        for ((part, slot), field) in parts.iter().zip(scratch).zip(fields.iter_mut()) {
            let Some(bytes) = part.boxed_bytes(slot)? else {
                return Ok(None);
            };
            total = total
                .checked_add(bytes.len() as u64)
                .ok_or(FieldError::Overflow)?;
            *field = bytes;
        }
        let mut buffer = super::arrays::concat_buffer(total)?;
        buffer.extend_from_slice(prefix);
        for bytes in fields {
            buffer.extend_from_slice(bytes);
        }
        Ok(Some(buffer))
    }
}
