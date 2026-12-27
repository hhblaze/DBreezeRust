//! Invariant System.TimeSpan.Parse as used by Biser.JsonDecoder.
use super::super::{TimeSpan, time};
use super::{FieldError, Net8JsonDecode, Net8JsonDecoder, Result};

#[derive(Clone, Copy, Default)]
struct Part {
    amount: u64,
    width: usize,
}

impl Part {
    fn fraction(self) -> Result<u64> {
        if self.width <= 7 {
            return Ok(self.amount * 10u64.pow(7 - self.width as u32));
        }
        // Beyond seven places, the parser accepts only fractions
        // starting with at least one zero. Half ticks round up.
        if self.width <= 9 && self.amount >= 10u64.pow(self.width as u32 - 1) {
            return Err(FieldError::Overflow.into());
        }
        if self.width > 16 {
            return Ok(0);
        }
        let base = 10u64.pow(self.width as u32 - 7);
        Ok((self.amount + base / 2) / base)
    }
}

fn duration(text: &str) -> Result<TimeSpan> {
    let s = text.trim();
    let mut rest = s.strip_prefix('-').unwrap_or(s);
    let negative = rest.len() != s.len();
    let mut values = [Part::default(); 5];
    let mut separators = [""; 6];
    let mut count = 0;
    // The CLR tokenizes before matching a time pattern. Even the
    // sixth numeric field can cause Overflow ahead of Format.
    loop {
        let begin = rest
            .bytes()
            .position(|c| c.is_ascii_digit())
            .unwrap_or(rest.len());
        separators[count] = &rest[..begin];
        rest = &rest[begin..];
        if rest.is_empty() {
            break;
        }
        let mut amount = 0;
        let mut width = 0;
        for c in rest.bytes().take_while(u8::is_ascii_digit) {
            amount = amount * 10 + u64::from(c - b'0');
            if amount > 0x0fff_ffff {
                return Err(FieldError::Overflow.into());
            }
            width += 1;
        }
        *values.get_mut(count).ok_or(FieldError::Format)? = Part { amount, width };
        rest = &rest[width..];
        count += 1;
    }
    if !separators[0].is_empty() || count == 0 || !separators[count].is_empty() {
        return Err(FieldError::Format.into());
    }
    let [a, b, c, d, _] = values.map(|v| v.amount);
    let (days, h, m, sec, frac) = match &separators[1..count] {
        [] => (a, 0, 0, 0, 0),
        [":"] => (0, a, b, 0, 0),
        [":", ":"] if a <= 23 => (0, a, b, c, 0),
        ["." | ":", ":"] => (a, b, c, 0, 0),
        [":", ":."] => (0, a, b, 0, values[2].fraction()?),
        ["." | ":", ":", ":"] => (a, b, c, d, 0),
        [":", ":", "."] => (0, a, b, c, values[3].fraction()?),
        ["." | ":", ":", ":."] => (a, b, c, 0, values[3].fraction()?),
        ["." | ":", ":", ":", "."] => (a, b, c, d, values[4].fraction()?),
        _ => return Err(FieldError::Format.into()),
    };
    if h > 23 || m > 59 || sec > 59 {
        return Err(FieldError::Overflow.into());
    }
    let ticks = i128::from(days) * i128::from(time::DAY)
        + i128::from((h * 3600 + m * 60 + sec) * time::SECOND + frac);
    Ok(TimeSpan(
        i64::try_from(if negative { -ticks } else { ticks }).map_err(|_| FieldError::Overflow)?,
    ))
}

impl Net8JsonDecode for TimeSpan {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        if d.check_null() {
            return Ok(Self(0));
        }
        duration(&d.get::<String>()?)
    }
}
