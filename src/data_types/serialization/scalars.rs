//! Scalar representations shared by XmlSerializer and System.Text.Json.
//! Decimal tokens and offsets must pass through serde_json without a float
//! conversion or escaping the '+' in the ISO offset.
use crate::{
    Result, check,
    data_types::{DateTime, Decimal, Guid},
    invalid,
    utils::{
        biser::{
            JsonDecoder,
            json::{
                decode_base64, format_guid, number_text, parse_guid,
                time::{DAY, MAX, SECOND, TimeSpan, clock, clock_ticks, parse_iso},
            },
        },
        calendar::date,
    },
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::Error as _};
use serde_json::value::RawValue;
use std::fmt::Write;

/// A byte[] inside an array, dictionary or DTO. Ordinary nested `Vec<u8>`
/// represents `List<byte>`, which is an array of numbers in .NET JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbByteArray(pub Vec<u8>);
impl Serialize for DbByteArray {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.0)
    }
}
impl<'de> Deserialize<'de> for DbByteArray {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        decode_base64(&String::deserialize(d)?)
            .map(Self)
            .map_err(D::Error::custom)
    }
}

/// DateTime with an explicit UTC or Unspecified Kind. A bare DateTime in
/// XML or MJSON represents Unspecified, like new DateTime(ticks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbDateTime {
    pub value: DateTime,
    pub utc: bool,
}

/// Wall-clock ticks together with the original signed offset in minutes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTimeOffset {
    pub local: DateTime,
    pub offset_minutes: i16,
}

pub(super) fn iso(t: DateTime) -> Result<String> {
    check(t.0 <= MAX, "invalid DateTime ticks")?;
    let (year, month, day) = date(t.0 / DAY);
    let mut buf = format!("{year:04}-{month:02}-{day:02}T");
    clock(&mut buf, t.0, false);
    if !t.0.is_multiple_of(SECOND) {
        while buf.ends_with('0') {
            buf.pop();
        }
    }
    Ok(buf)
}

pub(super) fn parse_wall(s: &str) -> Result<DateTime> {
    check(
        s.as_bytes().last().is_some_and(u8::is_ascii_digit)
            && s.get(11..).is_some_and(|v| !v.contains(['+', '-'])),
        "expected date without timezone",
    )?;
    parse_iso(s).map(DateTime)
}
impl DbDateTime {
    pub(super) fn format(self) -> Result<String> {
        let mut buf = iso(self.value)?;
        if self.utc {
            buf.push('Z')
        }
        Ok(buf)
    }
    pub(super) fn parse(s: &str) -> Result<Self> {
        let plain = s.strip_suffix('Z');
        Ok(Self {
            value: parse_wall(plain.unwrap_or(s))?,
            utc: plain.is_some(),
        })
    }
}
impl DateTimeOffset {
    fn validate(self) -> Result<Self> {
        let delta = self.offset_minutes as i64 * (60 * SECOND) as i64;
        check(
            self.offset_minutes.unsigned_abs() <= 840
                && self.local.0 <= MAX
                && (0..=MAX as i64).contains(&(self.local.0 as i64 - delta)),
            "DateTimeOffset out of range",
        )?;
        Ok(self)
    }
    pub(super) fn format(self, xml: bool) -> Result<String> {
        let mut buf = iso(self.validate()?.local)?;
        let offset = self.offset_minutes.unsigned_abs();
        if xml && offset == 0 {
            buf.push('Z');
        } else {
            let sign = if self.offset_minutes < 0 { '-' } else { '+' };
            write!(buf, "{sign}{:02}:{:02}", offset / 60, offset % 60).unwrap();
        }
        Ok(buf)
    }
    pub(super) fn parse(s: &str) -> Result<Self> {
        if let Some(wall) = s.strip_suffix('Z') {
            return Ok(Self {
                local: parse_wall(wall)?,
                offset_minutes: 0,
            });
        }
        // The shared ISO parser checks the offset, tick range and dates.
        let utc = parse_iso(s)?;
        let wall = s
            .get(..s.len() - 6)
            .ok_or_else(|| invalid("missing UTC offset"))?;
        let local = parse_wall(wall)?;
        check(
            matches!(s.as_bytes()[wall.len()], b'+' | b'-'),
            "missing UTC offset",
        )?;
        let offset_minutes = ((local.0 as i64 - utc as i64) / (60 * SECOND) as i64) as i16;
        Self {
            local,
            offset_minutes,
        }
        .validate()
    }
}
pub(super) fn parse_decimal(raw: &str) -> Result<Decimal> {
    let mut reader = JsonDecoder::strict(raw, Default::default());
    let value = reader.get::<Decimal>()?;
    reader.finish()?;
    Ok(value)
}
impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let raw = number_text(*self).map_err(S::Error::custom)?;
        RawValue::from_string(raw)
            .map_err(S::Error::custom)?
            .serialize(s)
    }
}
impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let raw = Box::<RawValue>::deserialize(d)?;
        parse_decimal(raw.get()).map_err(D::Error::custom)
    }
}
impl Serialize for DateTimeOffset {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let text = self.format(false).map_err(S::Error::custom)?;
        RawValue::from_string(format!("\"{text}\""))
            .map_err(S::Error::custom)?
            .serialize(s)
    }
}
impl<'de> Deserialize<'de> for DateTimeOffset {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(D::Error::custom)
    }
}

macro_rules! json_string {
    ($ty:ty,$format:expr,$parse:expr) => {
        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                let text: Result<String> = ($format)(*self);
                s.serialize_str(&text.map_err(S::Error::custom)?)
            }
        }
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                let text = String::deserialize(d)?;
                ($parse)(&text).map_err(D::Error::custom)
            }
        }
    };
}
json_string!(
    Guid,
    |v| {
        let mut s = String::with_capacity(36);
        format_guid(v, &mut s);
        Ok(s)
    },
    |s: &str| -> Result<Guid> {
        check(
            s.len() == 36,
            "MJSON Guid requires the hyphenated representation",
        )?;
        parse_guid(s)
    }
);
json_string!(DateTime, iso, parse_wall);
json_string!(DbDateTime, DbDateTime::format, DbDateTime::parse);
json_string!(
    TimeSpan,
    |v: TimeSpan| {
        let mut s = String::new();
        v.write_constant(&mut s);
        Ok(s)
    },
    TimeSpan::parse_constant
);

/// Zero-based .NET DayNumber for MJSON and DBreeze.Net8 1.144 XML.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DateOnly(pub u32);

/// Ticks since midnight, in 100 ns units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeOnly(pub u64);
impl DateOnly {
    pub(super) fn write_date(self, out: &mut String) -> Result<()> {
        check(u64::from(self.0) <= MAX / DAY, "DateOnly out of range")?;
        let (year, month, day) = date(u64::from(self.0));
        write!(out, "{year:04}-{month:02}-{day:02}").unwrap();
        Ok(())
    }
    pub(super) fn parse_date(s: &str) -> Result<Self> {
        check(s.len() == 10, "invalid DateOnly width")?;
        let ticks = parse_iso(&format!("{s}T00:00:00"))?;
        Ok(DateOnly((ticks / DAY) as u32))
    }
}
impl TimeOnly {
    pub(super) fn write_time(self, out: &mut String, fixed_fraction: bool) -> Result<()> {
        check(self.0 < DAY, "TimeOnly out of range")?;
        clock(out, self.0, fixed_fraction);
        Ok(())
    }
}
json_string!(
    DateOnly,
    |v: DateOnly| -> Result<String> {
        let mut buf = String::with_capacity(10);
        v.write_date(&mut buf)?;
        Ok(buf)
    },
    DateOnly::parse_date
);
json_string!(
    TimeOnly,
    |v: TimeOnly| -> Result<String> {
        let mut buf = String::with_capacity(16);
        v.write_time(&mut buf, false)?;
        Ok(buf)
    },
    |s: &str| clock_ticks(s).map(TimeOnly)
);
