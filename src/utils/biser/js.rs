//! The JavaScript wire format uses ZigZag integers, UTF-16 code units,
//! tagged IEEE doubles and UTC milliseconds from the Unix epoch.
use super::{Decoder, Encoder, MAX_TICKS, Net8Decoder, Result, array, check, invalid};
use crate::data_types::{DateTime, Decimal, DecimalBits};
use crate::utils::FieldError;
const EPOCH: i64 = 621_355_968_000_000_000;
const LAST_MS: i64 = (MAX_TICKS as i64 - EPOCH) / 10_000;
const JS_INTEGER_LIMIT: u64 = 999_999_999_999_999;

fn from_millis(ms: i64) -> Option<DateTime> {
    // Older writers could round the last fraction of 9999 into year 10000.
    if !(-EPOCH / 10_000..=LAST_MS + 1).contains(&ms) {
        return None;
    }
    Some(DateTime((EPOCH + ms.min(LAST_MS) * 10_000) as u64))
}

/// Write the object's fields without its nullable object marker.
pub trait JsEncode {
    fn write_js(&self, out: &mut Encoder) -> Result<()>;
}
impl Encoder {
    pub fn js_add_object(&mut self, value: Option<&dyn JsEncode>) -> Result<&mut Self> {
        let start = self.bytes.len();
        self.bytes.push(u8::from(value.is_none()));
        if let Some(obj) = value {
            obj.write_js(self)
                .inspect_err(|_| self.bytes.truncate(start))?;
        }
        Ok(self)
    }
    pub fn js_add_decimal(&mut self, value: Decimal) -> Result<&mut Self> {
        self.js_add_decimal_bits(value.try_into()?)
    }
    pub fn js_add_decimal_bits(&mut self, words: DecimalBits) -> Result<&mut Self> {
        let value = Decimal::try_from(words)?;
        let bits = value.coefficient.unsigned_abs();
        // Decimal.ToDouble combines two unsigned limbs before applying the scale.
        let magnitude = bits as u64 as f64 + (bits >> 64) as f64 * 18446744073709551616.0;
        let scale = 10u128.pow(value.scale.into()) as f64;
        Ok(self.js_add_double(
            if words.0[3] >> 31 != 0 {
                -magnitude
            } else {
                magnitude
            } / scale,
        ))
    }
    pub fn js_add_long(&mut self, n: i64) -> Result<&mut Self> {
        check(
            n.unsigned_abs() <= JS_INTEGER_LIMIT,
            "integer out of Biser JS range",
        )?;
        self.add(n)
    }
    /// Reject unsigned integers outside the documented JS range.
    pub fn js_add_ulong(&mut self, n: u64) -> Result<&mut Self> {
        check(n <= JS_INTEGER_LIMIT, "integer out of Biser JS range")?;
        self.add(n as i64)
    }
    /// DBreeze.Net8 1.144 validates the unsigned value before converting to i64.
    pub fn js_add_ulong_net8(&mut self, n: u64) -> Result<&mut Self> {
        self.js_add_ulong(n)
    }
    pub fn js_add_double(&mut self, v: f64) -> &mut Self {
        self.bytes.push(0);
        self.bytes.extend(v.to_le_bytes());
        self
    }
    pub fn js_add_date(&mut self, utc: DateTime) -> Result<&mut Self> {
        check(utc.0 <= MAX_TICKS, "invalid ticks")?;
        let ms = ((utc.0 as i64 - EPOCH) as f64 / 10_000.).round_ties_even() as i64;
        self.js_add_long(ms.min(LAST_MS))
    }
    /// Convert a wall-clock DateTime using its resolved UTC offset. As in
    /// ToUniversalTime, dates outside the DateTime range saturate at an end.
    /// The caller resolves the offset at this instant, including any DST rule.
    pub fn js_add_date_with_offset(
        &mut self,
        local: DateTime,
        offset_minutes: i16,
    ) -> Result<&mut Self> {
        if local.0 > MAX_TICKS || offset_minutes.unsigned_abs() > 840 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        let ticks =
            (local.0 as i64 - i64::from(offset_minutes) * 600_000_000).clamp(0, MAX_TICKS as i64);
        self.js_add_date(DateTime(ticks as u64))
    }
    /// JSAdd(string) enumerates a non-null CLR string without normalization.
    pub fn js_add_string_net8(&mut self, units: Option<&[u16]>) -> Result<&mut Self> {
        self.js_add_utf16(units.ok_or(FieldError::NullReference)?.iter().copied())
    }
    pub fn js_add_string(&mut self, v: &str) -> Result<&mut Self> {
        self.js_add_utf16(v.encode_utf16())
    }
    /// JSAdd(string) with the original System.String code units. No
    /// Unicode normalization or replacement is applied by the JS format.
    pub fn js_add_utf16(&mut self, units: impl IntoIterator<Item = u16>) -> Result<&mut Self> {
        self.add_collection(Some(units), |out, c| {
            out.js_add_long(c.into())?;
            Ok(())
        })
    }
    pub fn js_add_byte_array(&mut self, v: Option<&[u8]>) -> Result<&mut Self> {
        let bytes = v.unwrap_or_default();
        check(bytes.len() <= i32::MAX as usize, "oversized Biser JS bytes")?;
        self.js_add_long(bytes.len() as i64)?;
        self.bytes.extend(bytes);
        Ok(self)
    }
}
impl Decoder<'_> {
    pub fn js_get_long(&mut self) -> Result<i64> {
        self.get()
    }
    pub fn js_get_double(&mut self) -> Result<f64> {
        let b = self.take(9)?;
        let bytes = array(&b[1..])?;
        match b[0] {
            0 => Ok(f64::from_le_bytes(bytes)),
            1 => Ok(f64::from_be_bytes(bytes)),
            _ => Err(invalid("invalid Biser JS byte order")),
        }
    }
    pub fn js_get_date(&mut self) -> Result<DateTime> {
        from_millis(self.js_get_long()?).ok_or_else(|| invalid("invalid Biser JS date"))
    }
    /// JSGetString casts each signed long to System.Char in an unchecked
    /// context. Preserve the low 16 bits even for noncanonical values.
    pub fn js_get_utf16(&mut self) -> Result<Option<Vec<u16>>> {
        self.get_collection(|d| Ok(d.js_get_long()? as u16))
    }
    /// Require well-formed UTF-16. On failure retry with js_get_utf16
    /// to inspect the exact code units without losing the next field.
    pub fn js_get_string(&mut self) -> Result<Option<String>> {
        let mut cursor = Decoder::new(self.bytes);
        let units = cursor.get_collection(|d| {
            u16::try_from(d.js_get_long()?).map_err(|_| invalid("invalid Biser JS character"))
        })?;
        let value = units
            .map(|u| String::from_utf16(&u).map_err(|_| invalid("invalid Biser JS UTF-16")))
            .transpose()?;
        self.bytes = cursor.bytes;
        Ok(value)
    }
    pub fn js_get_byte_array(&mut self) -> Result<Option<Vec<u8>>> {
        let n = self.js_get_long()?;
        check(
            (0..=i32::MAX as i64).contains(&n),
            "invalid Biser JS byte length",
        )?;
        if n == 0 {
            Ok(None)
        } else {
            Ok(Some(self.take(n as usize)?.to_vec()))
        }
    }
}

impl Net8Decoder<'_> {
    /// Only omitted trailing integers decode to zero.
    pub fn js_get_long(&mut self) -> Result<i64> {
        self.get::<i64>()
    }

    /// JSGetBool defaults to true, unlike the ordinary binary GetBool.
    pub fn js_get_bool(&mut self) -> Result<bool> {
        Ok(self.inner.octet()?.is_none_or(|value| value == 1))
    }

    /// JSGetDouble treats any nonzero byte-order marker as big-endian.
    pub fn js_get_double(&mut self) -> Result<f64> {
        if !self.inner.bounded && self.inner.remaining() == 0 {
            return Ok(0.0);
        }
        let block = self.inner.block(9)?;
        let bytes = array(&block[1..])?;
        Ok(if block[0] == 0 {
            f64::from_le_bytes(bytes)
        } else {
            f64::from_be_bytes(bytes)
        })
    }

    /// The CLR DateTime returned by JSGetDate is in UTC.
    pub fn js_get_date(&mut self) -> Result<DateTime> {
        from_millis(self.js_get_long()?).ok_or_else(|| FieldError::ArgumentOutOfRange.into())
    }

    /// A zero length denotes null. Invalid lengths leave the payload intact.
    pub fn js_get_byte_array(&mut self) -> Result<Option<Vec<u8>>> {
        let n = self.js_get_long()?;
        if n == 0 {
            return Ok(None);
        }
        if !(1..=i32::MAX as i64).contains(&n) {
            return Err(FieldError::Format.into());
        }
        self.inner
            .block(n as usize)
            .map(|data| Some(data.into_owned()))
    }

    /// JSGetString in raw UTF-16 units. Do not iterate outside the
    /// collection frame when a malformed element crosses its boundary.
    pub fn js_get_utf16(&mut self) -> Result<Option<Vec<u16>>> {
        self.get_collection(false, |item| Ok(item.js_get_long()? as u16))
    }
}
