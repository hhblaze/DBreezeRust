use super::*;
pub(crate) const SECOND: u64 = 10_000_000;
pub(crate) const DAY: u64 = 86_400 * SECOND;
const EPOCH: u64 = 621_355_968_000_000_000;
pub(crate) const MAX: u64 = 3_155_378_975_999_999_999;
const PAST_END: u64 = MAX + 1 - EPOCH;

/// Numeric Biser JSON uses a signed tick delta rendered as unsigned digits.
/// Only whole negative milliseconds and the old rounded maximum are recoverable.
pub(super) fn numeric_date(raw: u64, valid_wrapper: bool) -> Option<DateTime> {
    if raw < PAST_END {
        return Some(DateTime(EPOCH + raw / 10_000 * 10_000));
    }
    if !valid_wrapper {
        return None;
    }
    if raw == PAST_END {
        return Some(DateTime(MAX + 1 - 10_000));
    }
    let delta = raw as i64;
    (delta < 0 && delta >= -(EPOCH as i64) && delta % 10_000 == 0)
        .then(|| DateTime((EPOCH as i64 + delta) as u64))
}

/// Signed .NET ticks, including the full TimeSpan.MinValue range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeSpan(pub i64);

pub(crate) fn clock(buf: &mut String, n: u64, iso: bool) {
    let seconds = n % DAY / SECOND;
    write!(
        buf,
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
    .unwrap();
    let fraction = n % SECOND;
    if fraction != 0 || iso {
        write!(buf, ".{fraction:07}").unwrap();
    }
}
pub(crate) fn decimal(s: &str) -> Result<u64> {
    check(
        !s.is_empty() && s.as_bytes().iter().all(u8::is_ascii_digit),
        "bad time digits",
    )?;
    s.parse().map_err(|_| invalid("time field overflow"))
}
pub(crate) fn clock_ticks(s: &str) -> Result<u64> {
    let (main, fraction) = if let Some((main, f)) = s.split_once('.') {
        check(f.len() <= 7, "too many fractional digits")?;
        (main, decimal(f)? * 10u64.pow(7 - f.len() as u32))
    } else {
        (s, 0)
    };
    check(
        main.is_ascii()
            && main.len() == 8
            && main.as_bytes()[2] == b':'
            && main.as_bytes()[5] == b':',
        "invalid time",
    )?;
    let (h, m, sec) = (
        decimal(&main[..2])?,
        decimal(&main[3..5])?,
        decimal(&main[6..])?,
    );
    check(h < 24 && m < 60 && sec < 60, "time out of range")?;
    Ok(((h * 60 + m) * 60 + sec) * SECOND + fraction)
}
impl TimeSpan {
    pub(crate) fn write_constant(self, buf: &mut String) {
        let n = self.0.unsigned_abs();
        if self.0 < 0 {
            buf.push('-')
        }
        if n >= DAY {
            write!(buf, "{}.", n / DAY).unwrap()
        }
        clock(buf, n, false);
    }
    pub(crate) fn parse_constant(text: &str) -> Result<Self> {
        let negative = text.starts_with('-');
        let s = text.strip_prefix('-').unwrap_or(text);
        let (days, rest) = match s.split_once('.') {
            Some((first, r)) if !first.contains(':') => (decimal(first)?, r),
            _ => (0, s),
        };
        let ticks = days as i128 * DAY as i128 + clock_ticks(rest)? as i128;
        let ticks = if negative { -ticks } else { ticks };
        Ok(Self(
            i64::try_from(ticks).map_err(|_| invalid("TimeSpan overflow"))?,
        ))
    }
}
impl JsonEncode for TimeSpan {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        let buf = &mut out.0.buf;
        buf.push('"');
        self.write_constant(buf);
        buf.push('"');
        Ok(())
    }
}
impl JsonDecode for TimeSpan {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        if d.check_null() {
            return Ok(Self(0));
        }
        Self::parse_constant(&d.string()?)
    }
}
use crate::utils::calendar::{date, months, year_start};
fn iso(buf: &mut String, ticks: u64) {
    let (year, month, day) = date(ticks / DAY);
    write!(buf, "\"{year:04}-{month:02}-{day:02}T").unwrap();
    clock(buf, ticks, true);
    buf.push_str("Z\"");
}
pub(crate) fn parse_iso(s: &str) -> Result<u64> {
    check(
        s.is_ascii()
            && s.len() >= 19
            && s.as_bytes()[4] == b'-'
            && s.as_bytes()[7] == b'-'
            && s.as_bytes()[10] == b'T',
        "invalid ISO date",
    )?;
    let (year, month, day) = (decimal(&s[..4])?, decimal(&s[5..7])?, decimal(&s[8..10])?);
    check(
        year != 0 && (1..=12).contains(&month),
        "invalid ISO year or month",
    )?;
    let m = months(year);
    let idx = (month - 1) as usize;
    check(day >= 1 && day <= m[idx], "invalid day")?;
    let days = year_start(year) + m[..idx].iter().sum::<u64>() + day - 1;
    let rest = &s[11..];
    let (time, offset) = if let Some(p) = rest.find(['+', '-']) {
        let zone = &rest[p + 1..];
        check(
            zone.len() == 5 && zone.as_bytes()[2] == b':',
            "bad UTC offset",
        )?;
        let h = decimal(&zone[..2])?;
        let m = decimal(&zone[3..])?;
        check(m < 60 && 60 * h + m <= 14 * 60, "UTC offset out of range")?;
        let shift = ((60 * h + m) * 60 * SECOND) as i64;
        (
            &rest[..p],
            if rest.as_bytes()[p] == b'-' {
                -shift
            } else {
                shift
            },
        )
    } else {
        (rest.strip_suffix('Z').unwrap_or(rest), 0)
    };
    let ticks = (days * DAY + clock_ticks(time)?) as i64 - offset;
    check((0..=MAX as i64).contains(&ticks), "ISO date out of range")?;
    Ok(ticks as u64)
}

impl JsonEncode for DateTime {
    fn omit_property(&self) -> bool {
        self.0 == 0
    }
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        check(self.0 <= MAX, "invalid DateTime ticks")?;
        let format = out.0.settings.date_format;
        let buf = &mut out.0.buf;
        match format {
            DateTimeStyle::Iso | DateTimeStyle::Javascript => iso(buf, self.0),
            DateTimeStyle::Default | DateTimeStyle::EpochTime => {
                let delta = self.0 as i64 - EPOCH as i64;
                let wire = (delta - delta % 10_000) as u64;
                if format == DateTimeStyle::Default {
                    write!(buf, "\"\\/Date({wire})\\/\"").unwrap();
                } else {
                    write!(buf, "{wire}").unwrap();
                }
            }
        }
        Ok(())
    }
}
impl JsonDecode for DateTime {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        let wire = match d.settings.date_format {
            DateTimeStyle::Iso | DateTimeStyle::Javascript => {
                return parse_iso(&d.string()?).map(Self);
            }
            DateTimeStyle::EpochTime => decimal(d.number()?)?,
            DateTimeStyle::Default => {
                let text = d.string()?;
                let inside = text
                    .strip_prefix("/Date(")
                    .and_then(|s| s.strip_suffix(")/"))
                    .ok_or_else(|| invalid("invalid Biser date"))?;
                decimal(inside)?
            }
        };
        numeric_date(wire, true).ok_or_else(|| invalid("Biser date out of range"))
    }
}
