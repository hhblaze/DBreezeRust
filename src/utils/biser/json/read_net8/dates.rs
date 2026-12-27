//! Invariant calendar used by the Biser.JsonDecoder compatibility cursor.
//! A round-trip date with an explicit zone is exposed as UTC ticks.
use super::super::{DateTimeStyle, time};
use super::{FieldError, Net8JsonDecode, Net8JsonDecoder, Result, keys};
use crate::{
    data_types::DateTime,
    utils::calendar::{months, year_start},
};

const EPOCH: u64 = 621_355_968_000_000_000;

#[derive(Clone, Copy, Default)]
pub(super) struct Calendar {
    today: Option<u64>,
    minimum_offset: i64,
    maximum_offset: i64,
}
impl Calendar {
    fn today(self) -> u64 {
        self.today.unwrap_or_else(|| {
            let now = std::time::SystemTime::now();
            let origin = std::time::UNIX_EPOCH;
            let seconds = match now.duration_since(origin) {
                Ok(d) => d.as_secs() as i128,
                Err(e) => -(e.duration().as_secs() as i128),
            };
            (EPOCH as i128 + seconds * time::SECOND as i128).clamp(0, time::MAX as i128) as u64
                / time::DAY
        })
    }
}
impl Net8JsonDecoder<'_> {
    /// Reproduce the reference machine's local date and offsets at the
    /// start and end of the DateTime range. Offsets are minutes east of
    /// UTC. By default, partial dates use today's UTC date and offsets
    /// are zero. The context also applies to DateTime dictionary keys.
    pub fn set_date_context(
        &mut self,
        today: Option<DateTime>,
        minimum_offset_minutes: i16,
        maximum_offset_minutes: i16,
    ) -> Result<()> {
        let offset = |v: i16| -> Result<i64> {
            if !(-840..=840).contains(&v) {
                return Err(FieldError::ArgumentOutOfRange.into());
            }
            Ok(i64::from(v) * 60 * time::SECOND as i64)
        };
        if today.is_some_and(|date| date.0 > time::MAX) {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        self.calendar = Calendar {
            today: today.map(|date| date.0 / time::DAY),
            minimum_offset: offset(minimum_offset_minutes)?,
            maximum_offset: offset(maximum_offset_minutes)?,
        };
        Ok(())
    }
}

fn number(token: &str, max: usize) -> Option<u64> {
    if token.is_empty() || token.len() > max || !token.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}
fn year(token: &str) -> Option<u64> {
    let y = number(token, 4)?;
    // GregorianCalendar.TwoDigitYearMax in the pinned invariant runtime.
    Some(if token.len() <= 2 {
        if y <= 49 { 2000 + y } else { 1900 + y }
    } else {
        y
    })
}

fn name_index(token: &str, names: &[&str]) -> Option<usize> {
    names
        .iter()
        .position(|name| name.eq_ignore_ascii_case(token) || name[..3].eq_ignore_ascii_case(token))
}

fn month_name(token: &str) -> Option<u64> {
    let i = name_index(
        token,
        &[
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ],
    )?;
    Some(i as u64 + 1)
}

fn day(year: u64, month: u64, day: u64) -> Option<u64> {
    if year == 0 || !(1..=12).contains(&month) {
        return None;
    }
    let lengths = months(year);
    let idx = (month - 1) as usize;
    if day == 0 || day > lengths[idx] {
        return None;
    }
    Some(year_start(year) + lengths[..idx].iter().sum::<u64>() + day - 1)
}

fn tokens(s: &str) -> impl Iterator<Item = &str> {
    s.split(['-', '/', '.', ' ', ',', '\t'])
        .filter(|p| !p.is_empty())
}

fn full_date(s: &str, iso: bool) -> Option<u64> {
    let mut parts = tokens(s);
    let first = parts.next()?;
    let weekday = name_index(
        first,
        &[
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ],
    );
    let a = if weekday.is_some() {
        parts.next()?
    } else {
        first
    };
    let (b, c) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let first_year = a.len() >= 3 && number(a, 4).is_some();
    let days = if iso {
        if !first_year || weekday.is_some() {
            return None;
        }
        day(year(a)?, number(b, 2)?, number(c, 2)?)?
    } else if let Some(month) = month_name(a) {
        day(year(c)?, month, number(b, 2)?).or_else(|| day(year(b)?, month, number(c, 2)?))?
    } else if first_year {
        day(
            year(a)?,
            number(b, 2).or_else(|| month_name(b))?,
            number(c, 2)?,
        )?
    } else if let Some(month) = month_name(b) {
        day(year(c)?, month, number(a, 2)?).or_else(|| day(year(a)?, month, number(c, 2)?))?
    } else if b.len() >= 3 {
        day(year(b)?, number(a, 2)?, number(c, 2)?)?
    } else {
        day(year(c)?, number(a, 2)?, number(b, 2)?)?
    };
    if weekday.is_some_and(|i| i as u64 != days % 7) {
        return None;
    }
    Some(days)
}

fn current_year(calendar: Calendar) -> u64 {
    crate::utils::calendar::date(calendar.today()).0
}

fn short_date(s: &str, calendar: Calendar, named_zone: bool) -> Option<u64> {
    let mut parts = tokens(s);
    let (a, b) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    if named_zone
        && (s.contains(['-', '/'])
            || month_name(a).is_some()
            || month_name(b).is_some()
            || a.len() > 2
            || b.len() > 2)
    {
        return None;
    }
    if let Some(month) = month_name(a) {
        if b.len() > 2 {
            return day(year(b)?, month, 1);
        }
        day(current_year(calendar), month, number(b, 2)?)
    } else if let Some(month) = month_name(b) {
        day(year(a)?, month, 1)
    } else if a.len() > 2 {
        day(year(a)?, number(b, 2)?, 1)
    } else if b.len() > 2 {
        day(year(b)?, number(a, 2)?, 1)
    } else {
        day(current_year(calendar), number(a, 2)?, number(b, 2)?)
    }
}

// DateTime.Parse may assign the tokens before AM/PM either to the
// clock or to the calendar. Month names have priority over a clock.
fn marked_time(s: &str, pm: bool, calendar: Calendar) -> Option<(u64, u64)> {
    let mut parts = tokens(s);
    let a = parts.next()?;
    let b = parts.next();
    let c = parts.next();
    let midnight = if pm { time::DAY / 2 } else { 0 };
    if b.is_none() {
        return Some((calendar.today(), clock(s, false, Some(pm))?));
    }
    let b = b?;
    if parts.next().is_none() {
        if month_name(a).is_some() || month_name(b).is_some() {
            if let Some(c) = c {
                let month = month_name(a).or_else(|| month_name(b))?;
                let n = if month_name(a).is_some() { b } else { a };
                let days = day(year(c)?, month, number(n, 2).unwrap_or_default())
                    .or_else(|| day(year(n)?, month, number(c, 2)?))?;
                return Some((days, midnight));
            }
            if b.len() >= 3 && number(b, 4).is_some() {
                return Some((short_date(s, calendar, false)?, midnight));
            }
            return None;
        }
        if a.len() > 2 || b.len() > 2 {
            if c.is_none() && b.len() >= 3 {
                return Some((short_date(s, calendar, false)?, midnight));
            }
            return Some((full_date(s, false)?, midnight));
        }
        if !s.contains(['-', '/']) {
            let text = format!("{a}:{b}:{}", c.unwrap_or("0"));
            return Some((calendar.today(), clock(&text, false, Some(pm))?));
        }
    }
    if let Some((date, hour)) = s.rsplit_once(char::is_whitespace)
        && let Some(days) = full_date(date, false).or_else(|| short_date(date, calendar, false))
    {
        return Some((days, clock(hour, false, Some(pm))?));
    }
    Some((full_date(s, false)?, midnight))
}

fn regular_time(
    s: &str,
    pm: Option<bool>,
    named_zone: bool,
    calendar: Calendar,
) -> Option<(u64, u64)> {
    if let Some(colon) = s.find(':') {
        let Some(split) = s[..colon].rfind(char::is_whitespace) else {
            return Some((calendar.today(), clock(s, false, pm)?));
        };
        let date = s[..split].trim_end();
        let body = s[split..].trim_start();
        if let Some(days) = full_date(date, false) {
            return Some((days, clock(body, false, pm)?));
        }
        // With an incomplete named date and a two-field time, the
        // earlier number can become the hour, shifting the minutes.
        let mut fields = tokens(date);
        let (a, b) = (fields.next()?, fields.next()?);
        if fields.next().is_some() {
            return None;
        }
        let h = if month_name(a).is_some() {
            b
        } else {
            month_name(b)?;
            a
        };
        let (minute, other) = body.split_once(':')?;
        number(other, 2)?;
        return Some((
            calendar.today(),
            clock(&format!("{h}:{minute}"), false, pm)?,
        ));
    }
    if let Some(pm) = pm {
        return marked_time(s, pm, calendar);
    }
    let days = full_date(s, false).or_else(|| short_date(s, calendar, named_zone))?;
    Some((days, 0))
}

fn offset(s: &str) -> Option<i64> {
    let body = &s[1..];
    let (h, m) = if let Some((h, m)) = body.split_once(':') {
        (number(h, 2)?, number(m, 2)?)
    } else if (3..=4).contains(&body.len()) {
        (
            number(&body[..body.len() - 2], 2)?,
            number(&body[body.len() - 2..], 2)?,
        )
    } else {
        (number(body, 2)?, 0)
    };
    if m >= 60 || h * 60 + m > 14 * 60 {
        return None;
    }
    let ticks = ((h * 60 + m) * 60 * time::SECOND) as i64;
    Some(if s.starts_with('-') { -ticks } else { ticks })
}

fn strip_suffix<'a>(s: &'a str, token: &str) -> Option<&'a str> {
    let (body, tail) = s.split_at(s.len().checked_sub(token.len())?);
    tail.eq_ignore_ascii_case(token).then(|| body.trim_end())
}

// Seven fractional digits give 100 ns ticks. The next digit can
// round the clock forward into the following day.
fn clock(s: &str, iso: bool, pm: Option<bool>) -> Option<u64> {
    let (main, fraction) = if let Some((main, f)) = s.split_once(['.', ',']) {
        if main.matches(':').count() != 2 || f.is_empty() || !f.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let n = f.len().min(7);
        let value = number(&f[..n], 7)? * 10u64.pow(7 - n as u32);
        (
            main,
            value + u64::from(f.as_bytes().get(7).is_some_and(|&b| b >= b'5')),
        )
    } else {
        (s, 0)
    };
    let unit = |p: &str| {
        if iso && p.len() != 2 {
            None
        } else {
            number(p, 2)
        }
    };
    let mut parts = main.split(':');
    let mut h = unit(parts.next()?)?;
    let m = match parts.next() {
        Some(token) => unit(token)?,
        None if pm.is_some() => 0,
        None => return None,
    };
    let sec = if let Some(token) = parts.next() {
        unit(token)?
    } else {
        0
    };
    if parts.next().is_some() || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    match pm {
        Some(true) if h < 12 => h += 12,
        Some(false) if h == 12 => h = 0,
        Some(false) if h > 12 => return None,
        _ => {}
    }
    Some((h * 3600 + m * 60 + sec) * time::SECOND + fraction)
}

fn parse(s: &str, calendar: Calendar, boundary_offset: bool) -> Option<DateTime> {
    if !s.is_ascii() {
        return None;
    }
    let mut s = s.trim_end_matches('\0').trim();
    let mut shift = None;
    let mut named_zone = false;
    if let Some(body) = strip_suffix(s, "Z").or_else(|| strip_suffix(s, "GMT")) {
        s = body;
        named_zone = true;
    } else if let Some(index) = s.rfind(['+', '-']) {
        let before = &s[..index];
        if before.contains(':') || before.ends_with(char::is_whitespace) {
            shift = Some(offset(&s[index..])?);
            s = before.trim_end();
        }
    }
    let pm = if let Some(body) = strip_suffix(s, "AM") {
        s = body;
        Some(false)
    } else if let Some(body) = strip_suffix(s, "PM") {
        s = body;
        Some(true)
    } else {
        None
    };
    let iso_index = s
        .char_indices()
        .find(|&(i, c)| {
            matches!(c, 'T' | 't') && s[..i].trim_end().ends_with(|c: char| c.is_ascii_digit())
        })
        .map(|(i, _)| i);
    let (days, ticks) = if let Some(index) = iso_index {
        if pm.is_some() {
            return None;
        }
        (
            full_date(s[..index].trim_end(), true)?,
            clock(s[index + 1..].trim_start(), true, None)?,
        )
    } else {
        regular_time(s, pm, named_zone, calendar)?
    };
    let local = days * time::DAY + ticks;
    if local > time::MAX {
        return None;
    }
    let Some(offset) = shift else {
        return Some(DateTime(local));
    };
    let mut utc = local as i64 - offset;
    // In 1.144 an explicit ISO offset at a calendar endpoint preserves the
    // UTC instant even when converting it to the local timezone would overflow.
    if boundary_offset {
        let local_offset = if utc < 0 {
            calendar.minimum_offset
        } else {
            calendar.maximum_offset
        };
        if (0..=time::MAX as i64).contains(&utc)
            || (0..=time::MAX as i64).contains(&(utc + local_offset))
        {
            return Some(DateTime(utc.clamp(0, time::MAX as i64) as u64));
        }
        return None;
    }
    // RoundtripKind converts an explicit offset to local time first.
    // On the first day a negative local clock wraps by one day.
    // The final ToUniversalTime may clamp at either endpoint.
    if local < time::DAY && utc + calendar.minimum_offset < 0 {
        utc += time::DAY as i64;
    }
    if utc + calendar.maximum_offset > time::MAX as i64 {
        return None;
    }
    Some(DateTime(utc.clamp(0, time::MAX as i64) as u64))
}

pub(super) fn parse_datetime(s: &str, calendar: Calendar) -> Result<DateTime> {
    if let Ok(ticks) = time::parse_iso(s)
        && (time::DAY..=time::MAX - time::DAY).contains(&ticks)
    {
        return Ok(DateTime(ticks));
    }
    parse(s, calendar, false).ok_or_else(|| FieldError::Format.into())
}
impl Net8JsonDecode for DateTime {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        let (raw, valid_wrapper) = match d.settings.get().date_format {
            DateTimeStyle::Iso | DateTimeStyle::Javascript => {
                let text = d.get::<String>()?;
                let boundary = text.len() >= 25
                    && text.is_ascii()
                    && matches!(text.as_bytes()[text.len() - 6], b'+' | b'-')
                    && text.as_bytes()[text.len() - 3] == b':'
                    && matches!(
                        &text[..10],
                        "0001-01-01" | "0001-01-02" | "9999-12-30" | "9999-12-31"
                    );
                if boundary {
                    return parse(&text, d.calendar, true).ok_or_else(|| FieldError::Format.into());
                }
                return parse_datetime(text.trim(), d.calendar);
            }
            DateTimeStyle::Default => {
                let units = d.units()?;
                if units.len() <= 8 {
                    return Err(FieldError::Format.into());
                }
                let digits = String::from_utf16_lossy(&units[6..units.len() - 2]);
                (
                    keys::uint64(&digits)?,
                    units[..6].iter().copied().eq("/Date(".encode_utf16())
                        && units[units.len() - 2..]
                            .iter()
                            .copied()
                            .eq(")/".encode_utf16()),
                )
            }
            DateTimeStyle::EpochTime => (keys::uint64(&d.token()?)?, true),
        };
        time::numeric_date(raw, valid_wrapper).ok_or_else(|| FieldError::ArgumentOutOfRange.into())
    }
}
