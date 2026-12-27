//! Invariant Convert.ChangeType for Biser JSON dictionary keys.
//! The property name is a string, not a JSON scalar token. Internal
//! whitespace is significant. A char key must contain one UTF-16 unit.
use super::{FieldError, Net8JsonDecoder, Result, Utf16String, dates, numbers};
use crate::{
    data_types::{DateTime, Decimal, DecimalBits, Guid},
    utils::biser::{TimeSpan, Utf16Unit},
};

pub trait Net8JsonKey: Sized {
    fn from_property_name(name: Utf16String) -> Result<Self>;
    /// Override this to use the date context of the dictionary reader.
    fn from_property_name_in(name: Utf16String, _decoder: &Net8JsonDecoder<'_>) -> Result<Self> {
        Self::from_property_name(name)
    }
}

impl Net8JsonDecoder<'_> {
    /// Convert names after consuming the colon. On failure the cursor
    /// stays immediately before that property's value.
    pub fn get_dictionary_net8<K: Net8JsonKey>(
        &mut self,
        check_null: bool,
        mut visit: impl FnMut(K, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        self.get_dictionary_utf16(check_null, |name, d| {
            visit(K::from_property_name_in(name, d)?, d)
        })
    }
}
impl Net8JsonKey for Utf16String {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        Ok(name)
    }
}
impl Net8JsonKey for String {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        Ok(String::from_utf16_lossy(&name.0))
    }
}
impl Net8JsonKey for Utf16Unit {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        match name.0.as_slice() {
            [unit] => Ok(Self(*unit)),
            _ => Err(FieldError::Format.into()),
        }
    }
}
impl Net8JsonKey for bool {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        let s = String::from_property_name(name)?;
        let word = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if word.eq_ignore_ascii_case("true") {
            Ok(true)
        } else if word.eq_ignore_ascii_case("false") {
            Ok(false)
        } else {
            Err(FieldError::Format.into())
        }
    }
}
impl Net8JsonKey for DateTime {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        dates::parse_datetime(
            String::from_property_name(name)?.trim(),
            dates::Calendar::default(),
        )
    }
    fn from_property_name_in(name: Utf16String, decoder: &Net8JsonDecoder<'_>) -> Result<Self> {
        dates::parse_datetime(String::from_property_name(name)?.trim(), decoder.calendar)
    }
}
impl<T> Net8JsonKey for Option<T> {
    fn from_property_name(_: Utf16String) -> Result<Self> {
        Err(FieldError::InvalidCast.into())
    }
}
macro_rules! unsupported {
    ($($t:ty),*) => {$(
        impl Net8JsonKey for $t{
            fn from_property_name(_:Utf16String)->Result<Self>{Err(FieldError::InvalidCast.into())}
        }
    )*}
}
unsupported!(Guid, TimeSpan, Vec<u8>);

fn white(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ')
}
fn trim(s: &str) -> &str {
    s.trim_end_matches('\0').trim_matches(white)
}
fn integer<T: std::str::FromStr>(s: &str, unsigned: bool) -> Result<T> {
    let token = trim(s);
    let digits = token.strip_prefix(['+', '-']).unwrap_or(token);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(FieldError::Format.into());
    }
    let text = if unsigned && token.starts_with('-') {
        if digits.bytes().any(|c| c != b'0') {
            return Err(FieldError::Overflow.into());
        }
        digits
    } else {
        token
    };
    text.parse().map_err(|_| FieldError::Overflow.into())
}
pub(super) fn uint64(s: &str) -> Result<u64> {
    integer(s, true)
}
macro_rules! integer {
    ($($t:ty),*) => {$(
        impl Net8JsonKey for $t{
            fn from_property_name(name:Utf16String)->Result<Self>{
                integer(&String::from_property_name(name)?,<$t>::MIN==0)
            }
        }
    )*}
}
integer!(i8, u8, i16, u16, i32, u32, i64, u64);

// Invariant NumberStyles.Float|AllowThousands and NumberStyles.Number
// both allow repeated group separators after a digit in the integer part.
fn ungroup(s: &str) -> Result<std::borrow::Cow<'_, str>> {
    if !s.contains(',') {
        return Ok(s.into());
    }
    let mut digit = false;
    for c in s.bytes() {
        match c {
            b'0'..=b'9' => digit = true,
            b',' if !digit => return Err(FieldError::Format.into()),
            b'.' | b'e' | b'E' => break,
            _ => {}
        }
    }
    let (_, fraction) = s.split_once(['.', 'E', 'e']).unwrap_or((s, ""));
    if fraction.contains(',') {
        return Err(FieldError::Format.into());
    }
    Ok(s.replace(',', "").into())
}
macro_rules! float {
    ($t:ty,$nan:expr) => {
        impl Net8JsonKey for $t {
            fn from_property_name(name: Utf16String) -> Result<Self> {
                let s = String::from_property_name(name)?;
                let word = s.trim().strip_prefix(['+', '-']).unwrap_or(s.trim());
                if word.eq_ignore_ascii_case("nan") {
                    return Ok(<$t>::from_bits($nan));
                }
                if word.eq_ignore_ascii_case("infinity") {
                    return Ok(if s.trim().starts_with('-') {
                        <$t>::NEG_INFINITY
                    } else {
                        <$t>::INFINITY
                    });
                }
                let s = ungroup(trim(&s))?;
                if !s
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
                {
                    return Err(FieldError::Format.into());
                }
                s.parse().map_err(|_| FieldError::Format.into())
            }
        }
    };
}
float!(f32, 0xffc00000);
float!(f64, 0xfff8000000000000);

impl Net8JsonKey for DecimalBits {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        let s = String::from_property_name(name)?;
        let token = trim(&s);
        let token = if let Some(value) = token.strip_suffix(['+', '-']) {
            if value.starts_with(['+', '-']) {
                return Err(FieldError::Format.into());
            }
            std::borrow::Cow::Owned(format!(
                "{}{}",
                &token[value.len()..],
                value.trim_end_matches(white)
            ))
        } else {
            std::borrow::Cow::Borrowed(token)
        };
        let body = token.strip_prefix(['+', '-']).unwrap_or(&token);
        if !body.bytes().all(|b| matches!(b, b'0'..=b'9' | b',' | b'.')) {
            return Err(FieldError::Format.into());
        }
        numbers::decimal(&ungroup(&token)?)
    }
}
impl Net8JsonKey for Decimal {
    fn from_property_name(name: Utf16String) -> Result<Self> {
        Self::try_from(DecimalBits::from_property_name(name)?)
    }
}
