use super::{FieldError, Net8JsonDecode, Net8JsonDecoder, Result};
use crate::data_types::{Decimal, DecimalBits};
use std::num::IntErrorKind;

impl<T: Net8JsonDecode> Net8JsonDecode for Option<T> {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        if d.check_null() {
            Ok(None)
        } else {
            d.get().map(Some)
        }
    }
}
impl Net8JsonDecode for bool {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        Ok(d.token()?.eq_ignore_ascii_case("true"))
    }
}
macro_rules! integer{
    ($($t:ty),*)=>{$(
        impl Net8JsonDecode for $t{
            fn read_json_net8(d:&mut Net8JsonDecoder<'_>)->Result<Self>{
                let token=d.token()?;
                let s=token.trim_end_matches('\0');
                let abs=s.strip_prefix(['+','-']).unwrap_or(s);
                if abs.is_empty()||!abs.bytes().all(|c|c.is_ascii_digit()){
                    return Err(FieldError::Format.into())
                }
                if <$t>::MIN==0&&s.starts_with('-'){
                    if abs.bytes().all(|c|c==b'0'){return Ok(0)}
                    return Err(FieldError::Overflow.into())
                }
                s.parse::<$t>().map_err(|e|match e.kind(){
                    IntErrorKind::PosOverflow|IntErrorKind::NegOverflow=>FieldError::Overflow.into(),
                    _=>FieldError::Format.into(),
                })
            }
        }
    )*}
}
integer!(i8, u8, i16, u16, i32, u32, i64, u64);

// Invariant NumberStyles.Any accepts parentheses and a trailing sign.
// A comma is already a delimiter in the Biser reader.
fn unsigned_number(s: &str) -> Result<(bool, &str)> {
    let s = s.trim_end_matches('\0');
    let parens = s.starts_with('(') && s.ends_with(')');
    let mut value = if parens { &s[1..s.len() - 1] } else { s };
    let mut sign = parens;
    let mut negative = parens;
    let mut currency = false;
    for _ in 0..2 {
        if !currency && (value.starts_with('¤') || value.ends_with('¤')) {
            value = value
                .strip_prefix('¤')
                .or_else(|| value.strip_suffix('¤'))
                .unwrap();
            currency = true;
        } else if !sign && (value.starts_with(['-', '+']) || value.ends_with(['-', '+'])) {
            negative = value.starts_with('-') || value.ends_with('-');
            value = value
                .strip_prefix(['-', '+'])
                .or_else(|| value.strip_suffix(['-', '+']))
                .unwrap();
            sign = true;
        } else {
            break;
        }
    }
    if value.is_empty() || value.starts_with(['+', '-']) {
        return Err(FieldError::Format.into());
    }
    Ok((negative, value))
}

macro_rules! real {
    ($t:ty,$nan:expr) => {
        impl Net8JsonDecode for $t {
            fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
                let token = d.token()?;
                let (negative, value) = unsigned_number(&token)?;
                let symbol = token.strip_prefix(['+', '-']).unwrap_or(&token);
                if symbol.eq_ignore_ascii_case("nan") {
                    return Ok(<$t>::from_bits($nan));
                }
                let magnitude = if symbol.eq_ignore_ascii_case("infinity") {
                    <$t>::INFINITY
                } else {
                    if value
                        .bytes()
                        .any(|b| !matches!(b, b'0'..=b'9' | b'.' | b'+' | b'-' | b'e' | b'E'))
                    {
                        return Err(FieldError::Format.into());
                    }
                    value.parse::<$t>().map_err(|_| FieldError::Format)?
                };
                Ok(if negative { -magnitude } else { magnitude })
            }
        }
    };
}
real!(f32, 0xffc00000);
real!(f64, 0xfff8000000000000);

fn exponent(s: &str) -> Result<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return Err(FieldError::Format.into());
    }
    let magnitude = digits.bytes().fold(0_i64, |n, c| {
        (n * 10 + i64::from(c - b'0')).min(i32::MAX as i64)
    });
    Ok(if s.starts_with('-') {
        -magnitude
    } else {
        magnitude
    })
}
pub(super) fn decimal(token: &str) -> Result<DecimalBits> {
    let (negative, value) = unsigned_number(token)?;
    let (mantissa, exp) = match value.split_once(['e', 'E']) {
        Some((m, e)) => (m, exponent(e)?),
        None => (value, 0),
    };
    let (whole, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut digits = whole.bytes().chain(frac.bytes()).collect::<Vec<_>>();
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(FieldError::Format.into());
    }
    let scale = frac.len() as i64 - exp;
    let first = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    let sign = u32::from(negative) << 31;
    if first == digits.len() {
        return Ok(DecimalBits([
            0,
            0,
            0,
            sign | ((scale.clamp(0, 28) as u32) << 16),
        ]));
    }
    let significant = digits.len() - first;
    if significant as i64 - scale > 29 {
        return Err(FieldError::Overflow.into());
    }
    if scale < 0 {
        digits.resize(digits.len() + (-scale) as usize, b'0');
    }
    let digits = &digits[first..];
    let scale = scale.max(0);
    // Always round from the original digits. If rounding crosses the
    // 96-bit limit, reduce precision once more without double rounding.
    let mut remove = (scale - 28).max(digits.len() as i64 - 29).max(0);
    while remove <= scale {
        let keep = digits.len().saturating_sub(remove as usize);
        let mut n = digits[..keep]
            .iter()
            .fold(0u128, |n, &b| n * 10 + u128::from(b - b'0'));
        if remove > 0 && remove as usize <= digits.len() {
            let half = digits[keep];
            if half > b'5'
                || (half == b'5' && (n & 1 != 0 || digits[keep + 1..].iter().any(|&b| b != b'0')))
            {
                n += 1;
            }
        }
        if n < 1 << 96 {
            return Ok(DecimalBits([
                n as u32,
                (n >> 32) as u32,
                (n >> 64) as u32,
                sign | (((scale - remove) as u32) << 16),
            ]));
        }
        remove += 1;
    }
    Err(FieldError::Overflow.into())
}
impl Net8JsonDecode for DecimalBits {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        decimal(&d.token()?)
    }
}
impl Net8JsonDecode for Decimal {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        Self::try_from(d.get::<DecimalBits>()?)
    }
}
