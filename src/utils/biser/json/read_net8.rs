//! The pinned JSON decoder walks System.String directly. This separate
//! cursor preserves its permissive grammar and its position after errors.
use super::{JsonSettings, Utf16String};
use crate::{Result, check, utils::FieldError};
use std::{borrow::Cow, cell::Cell, rc::Rc, str::FromStr};

mod dates;
mod duration;
mod keys;
pub use keys::Net8JsonKey;
mod numbers;
mod values;

pub trait Net8JsonDecode: Sized {
    fn read_json_net8(input: &mut Net8JsonDecoder<'_>) -> Result<Self>;
}

/// Compatibility reader for Biser JSON. The regular JsonDecoder is the
/// preferred reader for new data and JsonDecoder::strict for standard JSON.
pub struct Net8JsonDecoder<'a> {
    source: Cow<'a, [u16]>,
    pos: usize,
    calendar: dates::Calendar,
    settings: Rc<Cell<JsonSettings>>,
}
fn skip(c: u16) -> bool {
    matches!(c, 9 | 10 | 13 | 32)
}
fn delimiter(c: u16) -> bool {
    matches!(c, 44 | 93 | 125)
}
impl<'a> Net8JsonDecoder<'a> {
    pub fn new(input: Option<&str>) -> Self {
        Self::with_settings(input, Rc::default())
    }
    pub fn with_settings(input: Option<&str>, settings: Rc<Cell<JsonSettings>>) -> Self {
        Self {
            source: Cow::Owned(input.unwrap_or_default().encode_utf16().collect()),
            pos: 0,
            calendar: dates::Calendar::default(),
            settings,
        }
    }
    pub fn from_utf16(input: Option<&'a [u16]>) -> Self {
        Self::with_utf16_settings(input, Rc::default())
    }
    pub fn with_utf16_settings(input: Option<&'a [u16]>, settings: Rc<Cell<JsonSettings>>) -> Self {
        Self {
            source: Cow::Borrowed(input.unwrap_or_default()),
            pos: 0,
            calendar: dates::Calendar::default(),
            settings,
        }
    }
    /// Offset in UTF-16 code units, capped at the end of the input.
    pub fn position(&self) -> usize {
        self.pos
    }
    pub fn get<T: Net8JsonDecode>(&mut self) -> Result<T> {
        T::read_json_net8(self)
    }
    fn next_unit(&mut self) -> Option<u16> {
        let c = *self.source.get(self.pos)?;
        self.pos += 1;
        Some(c)
    }
    fn advance(&mut self, count: usize) {
        self.pos = self.pos.saturating_add(count).min(self.source.len());
    }
    fn significant(&mut self) -> Option<u16> {
        while let Some(c) = self.next_unit() {
            if !skip(c) && c != 44 {
                return Some(c);
            }
        }
        None
    }
    /// CheckNull tests only the initial lowercase n and skips the next
    /// three code units, then skips to a delimiter.
    pub fn check_null(&mut self) -> bool {
        let Some(c) = self.significant() else {
            return false;
        };
        if c != 110 {
            self.pos -= 1;
            return false;
        }
        self.advance(3);
        while let Some(c) = self.next_unit() {
            if delimiter(c) {
                self.pos -= 1;
                break;
            }
        }
        true
    }
    fn token(&mut self) -> Result<String> {
        if self.source.is_empty() {
            return Err(FieldError::NullReference.into());
        }
        let mut bytes = Vec::new();
        while let Some(c) = self.next_unit() {
            if skip(c) || (bytes.is_empty() && c == 44) {
                continue;
            }
            if delimiter(c) {
                self.pos -= 1;
                break;
            }
            bytes.push(c);
        }
        Ok(String::from_utf16_lossy(&bytes))
    }
    fn units(&mut self) -> Result<Vec<u16>> {
        if self.source.is_empty() {
            return Err(FieldError::NullReference.into());
        }
        let mut value = Vec::new();
        let mut opened = false;
        while let Some(c) = self.next_unit() {
            if opened {
                match c {
                    92 => {
                        let escaped = self.next_unit().ok_or(FieldError::IndexOutOfRange)?;
                        value.push(match escaped {
                            98 => 8,
                            102 => 12,
                            110 => 10,
                            114 => 13,
                            116 => 9,
                            117 => self.hex_escape().unwrap_or(escaped),
                            other => other,
                        });
                    }
                    34 => break,
                    _ => value.push(c),
                }
            } else if c == 125 {
                break;
            } else if c == 34 {
                opened = true;
            }
        }
        Ok(value)
    }
    fn hex_escape(&mut self) -> Option<u16> {
        let digits = self.source.get(self.pos..self.pos + 4)?;
        let mut unit = 0u16;
        for &c in digits {
            unit = unit * 16 + char::from_u32(u32::from(c))?.to_digit(16)? as u16;
        }
        self.advance(4);
        Some(unit)
    }

    fn skip_quoted(&mut self) {
        while let Some(c) = self.next_unit() {
            match c {
                92 => self.advance(1),
                34 => break,
                _ => {}
            }
        }
    }

    /// Ignore delimiters in quoted keys and values, including escaped quotes.
    pub fn skip_value(&mut self) {
        let Some(start) = self.significant() else {
            return;
        };
        match start {
            34 => self.skip_quoted(),
            110 => self.advance(3),
            91 | 123 => {
                let close = start + 2;
                let mut depth = 1usize;
                while let Some(c) = self.next_unit() {
                    if c == 34 {
                        self.skip_quoted();
                    } else if c == start {
                        depth += 1;
                    } else if c == close {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
            }
            _ => {
                self.pos -= 1;
                while let Some(c) = self.next_unit() {
                    if delimiter(c) {
                        self.pos -= 1;
                        break;
                    }
                }
            }
        }
    }

    fn visit(
        &mut self,
        open: u16,
        close: u16,
        check_null: bool,
        mut item: impl FnMut(&mut Self) -> Result<()>,
    ) -> Result<usize> {
        if check_null && self.check_null() {
            return Ok(0);
        }
        let mut count = 0;
        let mut started = false;
        while let Some(c) = self.significant() {
            if c == close {
                break;
            }
            if !started {
                started = c == open;
                continue;
            }
            self.pos -= 1;
            let before = self.pos;
            item(self)?;
            count += 1;
            check(self.pos > before, "Biser JSON callback consumed no input")?;
        }
        Ok(count)
    }
    /// The .NET iterator returns the number 1 for every element.
    pub fn get_list(
        &mut self,
        check_null: bool,
        mut visit: impl FnMut(i32, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        self.visit(91, 93, check_null, |d| visit(1, d))
    }
    pub fn get_dictionary_utf16(
        &mut self,
        check_null: bool,
        mut visit: impl FnMut(Utf16String, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        self.visit(123, 125, check_null, |d| {
            let key = Utf16String(d.units()?);
            while let Some(c) = d.next_unit() {
                if c == 58 {
                    break;
                }
            }
            visit(key, d)
        })
    }
    pub fn get_dictionary<K: FromStr>(
        &mut self,
        check_null: bool,
        mut visit: impl FnMut(K, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        self.get_dictionary_utf16(check_null, |key, d| {
            let key = String::from_utf16_lossy(&key.0)
                .parse()
                .map_err(|_| FieldError::Format)?;
            visit(key, d)
        })
    }
}
