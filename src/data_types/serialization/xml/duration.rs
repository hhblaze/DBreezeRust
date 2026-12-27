//! The canonical day/time subset of xsd:duration emitted by .NET TimeSpan.
use crate::{
    Result, check, invalid,
    utils::biser::json::time::{DAY, SECOND, TimeSpan, decimal},
};
use std::fmt::Write;

pub(super) fn format(value: TimeSpan) -> Result<String> {
    let ticks = value.0.unsigned_abs();
    let mut s = if value.0 < 0 { "-P" } else { "P" }.to_owned();
    if ticks >= DAY {
        write!(s, "{}D", ticks / DAY).unwrap()
    }
    let seconds = ticks % DAY / SECOND;
    let fraction = ticks % SECOND;
    if ticks == 0 || !ticks.is_multiple_of(DAY) {
        s.push('T');
        let (h, m, sec) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        if h > 0 {
            write!(s, "{h}H").unwrap()
        }
        if m > 0 {
            write!(s, "{m}M").unwrap()
        }
        if ticks == 0 || sec != 0 || fraction != 0 {
            write!(s, "{sec}").unwrap();
            if fraction != 0 {
                write!(s, ".{fraction:07}").unwrap();
                while s.ends_with('0') {
                    s.pop();
                }
            }
            s.push('S');
        }
    }
    Ok(s)
}
fn take(s: &mut &str, suffix: char) -> Result<Option<u64>> {
    if let Some((part, rest)) = s.split_once(suffix) {
        *s = rest;
        decimal(part).map(Some)
    } else {
        Ok(None)
    }
}
pub(super) fn parse(text: &str) -> Result<TimeSpan> {
    let negative = text.starts_with('-');
    let mut rest = text
        .strip_prefix('-')
        .unwrap_or(text)
        .strip_prefix('P')
        .ok_or_else(|| invalid("missing duration prefix"))?;
    let days = take(&mut rest, 'D')?;
    let mut ticks = days.unwrap_or(0) as i128 * DAY as i128;
    if let Some(mut time) = rest.strip_prefix('T') {
        check(!time.is_empty(), "empty duration time")?;
        let hours = take(&mut time, 'H')?.unwrap_or(0);
        let minutes = take(&mut time, 'M')?.unwrap_or(0);
        ticks += (hours as i128 * 3600 + minutes as i128 * 60) * SECOND as i128;
        if !time.is_empty() {
            let sec = time
                .strip_suffix('S')
                .ok_or_else(|| invalid("invalid duration suffix"))?;
            let integer = if let Some((integer, f)) = sec.split_once('.') {
                check(f.len() <= 7, "invalid duration fraction")?;
                ticks += (decimal(f)? * 10u64.pow(7 - f.len() as u32)) as i128;
                integer
            } else {
                sec
            };
            ticks += decimal(integer)? as i128 * SECOND as i128;
        }
    } else {
        check(days.is_some() && rest.is_empty(), "invalid duration")?;
    }
    let signed = if negative { -ticks } else { ticks };
    i64::try_from(signed)
        .map(TimeSpan)
        .map_err(|_| invalid("duration overflow"))
}
