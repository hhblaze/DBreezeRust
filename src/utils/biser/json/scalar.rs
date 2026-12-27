use super::*;

macro_rules! integer {
    ($($t:ty),*) => {$(
        impl JsonEncode for $t{
            fn write_json(&self,out:JsonValue<'_>)->Result<()> {
                write!(out.0.buf,"{}",self).unwrap();
                Ok(())
            }
        }
        impl JsonDecode for $t{
            fn read_json(d:&mut JsonDecoder<'_>)->Result<Self>{
                d.number()?.parse().map_err(|_|invalid("JSON integer out of range"))
            }
        }
    )*}
}
integer!(i8, u8, i16, u16, i32, u32, i64, u64);
impl JsonEncode for bool {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        out.0.buf.push_str(if *self { "true" } else { "false" });
        Ok(())
    }
}
impl JsonEncode for str {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        out.0.quote(self);
        Ok(())
    }
}
impl JsonEncode for String {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        self.as_str().write_json(out)
    }
}
impl JsonDecode for String {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        Ok(d.string()?.into_owned())
    }
}
impl JsonEncode for char {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        check(self.len_utf16() == 1, ".NET char requires one UTF-16 unit")?;
        self.encode_utf8(&mut [0; 4]).write_json(out)
    }
}
impl JsonDecode for char {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        let s = d.string()?;
        let mut chars = s.chars();
        let c = chars.next().ok_or_else(|| invalid("empty JSON char"))?;
        check(
            chars.next().is_none() && c.len_utf16() == 1,
            "bad JSON char",
        )?;
        Ok(c)
    }
}
// The shortest Rust representation rounds a midpoint up in magnitude,
// while the .NET formatter prefers the even decimal digit. An exact tie
// at p fractional places has reduced binary denominator 2^(p+1).
// Casting a Single to Double preserves its exact binary value.
fn midpoint(x: f64, places: i32) -> bool {
    let bits = x.abs().to_bits();
    let exponent = (bits >> 52) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let mantissa = if exponent == 0 {
        fraction
    } else {
        fraction | (1u64 << 52)
    };
    mantissa != 0 && 1075 - exponent.max(1) - mantissa.trailing_zeros() as i32 == places + 1
}

// Invariant .NET G switches at exponent -5 or the round-trip precision.
// Biser uses lowercase "r" for double and default "G" for single.
macro_rules! real {
    ($t:ty,$precision:expr,$e:expr) => {
        impl JsonEncode for $t {
            fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
                if !self.is_finite() {
                    check(out.0.allow_special, "non-finite JSON number")?;
                    out.0.buf.push_str(if self.is_nan(){"NaN"}else if self.is_sign_negative(){"-Infinity"}else{"Infinity"});
                    return Ok(())
                }
                let repr = format!("{self:e}");
                let (mut mantissa, exponent) = repr.split_once('e').unwrap();
                let exp = exponent.parse::<i32>().unwrap();
                let digits = mantissa.split_once('.').map_or(0, |(_, s)| s.len());
                let places = digits as i32 - exp;
                let even;
                if midpoint(f64::from(*self), places)
                    && mantissa.as_bytes()[mantissa.len() - 1] & 1 != 0
                {
                    even = format!("{self:.digits$e}");
                    // At powers of two the previous representable value may
                    // be closer. Never shorten outside the round-trip range.
                    if even.parse::<$t>() == Ok(*self) {
                        mantissa = even.split_once('e').unwrap().0;
                        if (-4..$precision).contains(&exp) && places >= 0 {
                            let width = places as usize;
                            write!(out.0.buf, "{self:.width$}").unwrap();
                            return Ok(());
                        }
                    }
                }
                if (-4..$precision).contains(&exp) {
                    write!(out.0.buf, "{self}").unwrap();
                } else {
                    write!(out.0.buf, "{mantissa}{}{exp:+03}", $e).unwrap();
                }
                Ok(())
            }
        }
        impl JsonDecode for $t {
            fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
                let v = d
                    .number()?
                    .parse::<$t>()
                    .map_err(|_| invalid("invalid JSON float"))?;
                check(v.is_finite(), "JSON float overflow")?;
                Ok(v)
            }
        }
    };
}
real!(f32, 9, 'E');
real!(f64, 17, 'e');

impl JsonEncode for crate::data_types::DecimalBits {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        Decimal::try_from(*self)?.write_json(out)
    }
}
impl JsonEncode for Decimal {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        let n = self.coefficient.unsigned_abs();
        let scale = self.scale as usize;
        check(n < 1 << 96 && scale <= 28, "invalid Decimal")?;
        if self.coefficient < 0 {
            out.0.buf.push('-');
        }
        if scale == 0 {
            write!(out.0.buf, "{n}").unwrap();
        } else {
            let base = 10u128.pow(scale as u32);
            write!(out.0.buf, "{}.{:0scale$}", n / base, n % base).unwrap();
        }
        Ok(())
    }
}
impl JsonDecode for Decimal {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        let value = d.number()?;
        let (mant, exp) = match value.split_once(['e', 'E']) {
            Some((m, e)) => (
                m,
                e.parse::<i32>()
                    .map_err(|_| invalid("invalid Decimal exponent"))?,
            ),
            None => (value, 0),
        };
        let decimals = mant.split_once('.').map_or(0, |(_, frac)| frac.len());
        let mut scale = decimals as i64 - exp as i64;
        let mut coefficient = 0i128;
        for b in mant.bytes().filter(u8::is_ascii_digit) {
            coefficient = coefficient
                .checked_mul(10)
                .and_then(|n| n.checked_add((b - b'0') as i128))
                .ok_or_else(|| invalid("Decimal overflow"))?;
        }
        if coefficient == 0 {
            scale = scale.clamp(0, 28);
        }
        while (scale > 28 || coefficient >= 1 << 96) && scale > 0 && coefficient % 10 == 0 {
            coefficient /= 10;
            scale -= 1;
        }
        if scale < 0 {
            check(scale >= -28, "Decimal exponent overflow")?;
            coefficient = coefficient
                .checked_mul(10i128.pow((-scale) as u32))
                .ok_or_else(|| invalid("Decimal overflow"))?;
            scale = 0;
        }
        check(scale <= 28 && coefficient < 1 << 96, "Decimal overflow")?;
        if value.starts_with('-') {
            coefficient = -coefficient;
        }
        Ok(Self {
            coefficient,
            scale: scale as u8,
        })
    }
}

const ORDER: [usize; 16] = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
pub(crate) fn format_guid(guid: Guid, out: &mut String) {
    for (i, p) in ORDER.into_iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-')
        }
        write!(out, "{:02x}", guid.0[p]).unwrap();
    }
}
impl JsonEncode for Guid {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        out.0.buf.push('"');
        format_guid(*self, &mut out.0.buf);
        out.0.buf.push('"');
        Ok(())
    }
}
impl JsonDecode for Guid {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        parse_guid(&d.string()?)
    }
}
pub(crate) fn parse_guid(text: &str) -> Result<Guid> {
    let s = text
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(text);
    check(s.is_ascii() && matches!(s.len(), 32 | 36), "bad GUID width")?;
    let mut b = [0; 16];
    let mut pos = 0;
    for (i, p) in ORDER.into_iter().enumerate() {
        if s.len() == 36 && matches!(i, 4 | 6 | 8 | 10) {
            check(s.as_bytes()[pos] == b'-', "bad GUID separator")?;
            pos += 1;
        }
        let pair = &s[pos..pos + 2];
        check(
            pair.as_bytes().iter().all(u8::is_ascii_hexdigit),
            "bad GUID digits",
        )?;
        b[p] = u8::from_str_radix(pair, 16).map_err(|_| invalid("bad GUID digits"))?;
        pos += 2;
    }
    Ok(Guid(b))
}

impl JsonEncode for [u8] {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        let buf = &mut out.0.buf;
        buf.push('"');
        crate::utils::bytes::write_base64(self, buf);
        buf.push('"');
        Ok(())
    }
}
impl<const N: usize> JsonEncode for [u8; N] {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        self.as_slice().write_json(out)
    }
}
impl JsonEncode for Vec<u8> {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        self.as_slice().write_json(out)
    }
}
impl JsonDecode for Vec<u8> {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        decode_base64(&d.string()?)
    }
}

pub(crate) fn decode_base64(encoded: &str) -> Result<Vec<u8>> {
    base64(encoded, true)
}
// Convert.FromBase64String ignores unused low bits of the final unit.
pub(super) fn base64(encoded: &str, canonical: bool) -> Result<Vec<u8>> {
    let mut decoded = Vec::with_capacity(encoded.len() / 4 * 3);
    let mut word = 0u32;
    let mut n = 0;
    let mut padding = 0;
    for b in encoded
        .bytes()
        .filter(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
    {
        if padding > 0 {
            check(
                b == b'=' && n == 3 && padding == 1,
                "data after base64 padding",
            )?;
        }
        let bits = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' if n >= 2 => {
                padding += 1;
                0
            }
            _ => return Err(invalid("invalid base64")),
        };
        word = (word << 6) | bits as u32;
        n += 1;
        if n == 4 {
            check(
                !canonical
                    || padding == 0
                    || (padding == 1 && word & 0xff == 0)
                    || (padding == 2 && word & 0xffff == 0),
                "invalid base64 tail",
            )?;
            decoded.extend_from_slice(&word.to_be_bytes()[1..4 - padding]);
            n = 0;
            word = 0;
        }
    }
    check(n == 0, "truncated base64")?;
    Ok(decoded)
}
