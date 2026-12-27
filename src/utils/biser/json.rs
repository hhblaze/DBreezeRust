//! DBreeze Biser JSON. The default dialect matches the DBreeze .NET 8
//! encoder, including literal control characters. Use strict mode for
//! standard JSON, with a matching strict reader.
use crate::{
    Result, check,
    data_types::{DateTime, Decimal, Guid},
    invalid,
};
use std::{
    borrow::Cow,
    fmt::{Display, Write},
    str::FromStr,
};

mod read_net8;
pub use read_net8::{Net8JsonDecode, Net8JsonDecoder, Net8JsonKey};
mod net8;
pub use net8::{JsonDate, Net8JsonEncode, Net8JsonEncoder};
mod decode;
mod scalar;
mod utf16;
pub(crate) use scalar::{decode_base64, format_guid, parse_guid};
pub use utf16::{Utf16Json, Utf16String};

pub(crate) fn number_text<T: JsonEncode>(value: T) -> Result<String> {
    let mut out = JsonEncoder::new();
    out.buf.clear();
    value.write_json(JsonValue(&mut out))?;
    out.buf.make_ascii_uppercase();
    Ok(out.buf)
}
pub(crate) mod time;
pub use decode::{JsonDecode, JsonDecoder};
pub use time::TimeSpan;

const LIMIT: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateTimeStyle {
    #[default]
    Default,
    Iso,
    EpochTime,
    Javascript,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JsonStringStyle {
    #[default]
    Default,
    Prettify,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JsonSettings {
    pub date_format: DateTimeStyle,
    pub json_string_format: JsonStringStyle,
}

/// Write a single value. Implement this trait using JsonValue::object for
/// a user-defined record. Nulls in lists and dictionaries are explicit.
pub trait JsonEncode {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()>;
    fn omit_property(&self) -> bool {
        false
    }
}
impl<T: JsonEncode + ?Sized> JsonEncode for &T {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        (*self).write_json(out)
    }
    fn omit_property(&self) -> bool {
        (*self).omit_property()
    }
}
impl<T: JsonEncode> JsonEncode for Option<T> {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        match self {
            Some(v) => v.write_json(out),
            None => {
                out.0.buf.push_str("null");
                Ok(())
            }
        }
    }
    fn omit_property(&self) -> bool {
        self.as_ref().is_none_or(JsonEncode::omit_property)
    }
}

/// A single-use slot in the output. Child structures share the parent buffer.
pub struct JsonValue<'a>(&'a mut JsonEncoder);
impl JsonValue<'_> {
    pub fn object(self, emit: impl FnOnce(&mut JsonEncoder) -> Result<()>) -> Result<()> {
        self.0.container(false, emit)
    }
    pub fn array(self, emit: impl FnOnce(&mut JsonEncoder) -> Result<()>) -> Result<()> {
        self.0.container(true, emit)
    }
    pub fn list<T: JsonEncode>(self, items: impl IntoIterator<Item = T>) -> Result<()> {
        self.array(|e| {
            for v in items {
                e.push(v)?;
            }
            Ok(())
        })
    }
    pub fn dictionary<K: Display, V: JsonEncode>(
        self,
        items: impl IntoIterator<Item = (K, V)>,
    ) -> Result<()> {
        self.object(|e| {
            for (key, v) in items {
                e.entry(Some(&key.to_string()), |w| v.write_json(w))?;
            }
            Ok(())
        })
    }
}

pub struct JsonEncoder {
    buf: String,
    unpaired: Vec<(usize, u16)>,
    settings: JsonSettings,
    strict: bool,
    escape_controls: bool,
    allow_special: bool,
    array: bool,
    depth: usize,
    start: usize,
}
impl Default for JsonEncoder {
    fn default() -> Self {
        Self::new()
    }
}
impl JsonEncoder {
    pub fn new() -> Self {
        Self::with_settings(JsonSettings::default())
    }
    pub fn with_settings(settings: JsonSettings) -> Self {
        Self {
            buf: String::from("{"),
            unpaired: Vec::new(),
            settings,
            strict: false,
            escape_controls: false,
            allow_special: false,
            array: false,
            depth: 1,
            start: 1,
        }
    }
    /// Escape control characters, as required by standard JSON.
    pub fn strict(settings: JsonSettings) -> Self {
        Self {
            strict: true,
            ..Self::with_settings(settings)
        }
    }
    pub fn from_object<T: JsonEncode>(value: T, settings: JsonSettings) -> Result<Self> {
        let mut out = Self::with_settings(settings);
        if !value.omit_property() {
            out.buf.clear();
            out.depth = 0;
            value.write_json(JsonValue(&mut out))?;
            check(
                out.buf.starts_with('{') && out.buf.ends_with('}'),
                "expected JSON object",
            )?;
            out.buf.pop();
            out.depth = 1;
        }
        Ok(out)
    }
    /// Match DBreeze.Biser.Json.EscapeControlCharacters for subsequent
    /// writes. The default wire format preserves literal control characters.
    pub fn set_escape_control_characters(&mut self, enabled: bool) {
        self.escape_controls = enabled;
    }
    fn quote(&mut self, s: &str) {
        self.buf.push('"');
        self.quote_part(s);
        self.buf.push('"');
    }
    fn quote_part(&mut self, s: &str) {
        let mut start = 0;
        for (i, b) in s.bytes().enumerate() {
            if b == b'"' || b == b'\\' || ((self.strict || self.escape_controls) && b < 32) {
                self.buf.push_str(&s[start..i]);
                start = i + 1;
                self.buf.push('\\');
                match b {
                    0..=31 if self.escape_controls => write!(self.buf, "u{b:04X}").unwrap(),
                    b'\r' => self.buf.push('r'),
                    b'\n' => self.buf.push('n'),
                    b'\t' => self.buf.push('t'),
                    8 => self.buf.push('b'),
                    12 => self.buf.push('f'),
                    0..=31 => write!(self.buf, "u{b:04x}").unwrap(),
                    x => self.buf.push(x as char),
                }
            }
        }
        self.buf.push_str(&s[start..]);
    }
    fn container(&mut self, array: bool, emit: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        check(self.depth < LIMIT, "JSON nesting limit")?;
        let outer = (self.array, self.start);
        self.buf.push(if array { '[' } else { '{' });
        self.array = array;
        self.start = self.buf.len();
        self.depth += 1;
        let result = emit(self);
        self.depth -= 1;
        (self.array, self.start) = outer;
        result?;
        self.buf.push(if array { ']' } else { '}' });
        Ok(())
    }
    fn entry(
        &mut self,
        name: Option<&str>,
        write: impl FnOnce(JsonValue<'_>) -> Result<()>,
    ) -> Result<&mut Self> {
        check(
            self.array == name.is_none(),
            "JSON field in array or unnamed value in object",
        )?;
        let checkpoint = self.buf.len();
        let count = self.unpaired.len();
        if self.buf.len() > self.start {
            self.buf.push(',');
        }
        if let Some(key) = name {
            self.quote(key);
            self.buf.push(':');
        }
        let start = self.buf.len();
        if let Err(e) =
            write(JsonValue(self)).and_then(|_| check(self.buf.len() > start, "missing JSON value"))
        {
            self.buf.truncate(checkpoint);
            self.unpaired.truncate(count);
            return Err(e);
        }
        Ok(self)
    }
    pub fn add(&mut self, name: &str, value: impl JsonEncode) -> Result<&mut Self> {
        check(!self.array, "expected JSON array item")?;
        if value.omit_property() {
            return Ok(self);
        }
        self.entry(Some(name), |w| value.write_json(w))
    }
    pub fn push(&mut self, value: impl JsonEncode) -> Result<&mut Self> {
        self.entry(None, |w| value.write_json(w))
    }
    pub fn add_object(
        &mut self,
        name: &str,
        emit: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<&mut Self> {
        self.entry(Some(name), |w| w.object(emit))
    }
    pub fn push_object(&mut self, emit: impl FnOnce(&mut Self) -> Result<()>) -> Result<&mut Self> {
        self.entry(None, |w| w.object(emit))
    }
    pub fn add_array(
        &mut self,
        name: &str,
        emit: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<&mut Self> {
        self.entry(Some(name), |w| w.array(emit))
    }
    pub fn push_array(&mut self, emit: impl FnOnce(&mut Self) -> Result<()>) -> Result<&mut Self> {
        self.entry(None, |w| w.array(emit))
    }
    pub fn add_list<T: JsonEncode>(
        &mut self,
        name: &str,
        items: impl IntoIterator<Item = T>,
    ) -> Result<&mut Self> {
        self.entry(Some(name), |w| w.list(items))
    }
    pub fn push_list<T: JsonEncode>(
        &mut self,
        items: impl IntoIterator<Item = T>,
    ) -> Result<&mut Self> {
        self.entry(None, |w| w.list(items))
    }
    pub fn add_dictionary<K: Display, V: JsonEncode>(
        &mut self,
        name: &str,
        items: impl IntoIterator<Item = (K, V)>,
    ) -> Result<&mut Self> {
        self.entry(Some(name), |w| w.dictionary(items))
    }
    pub fn push_dictionary<K: Display, V: JsonEncode>(
        &mut self,
        items: impl IntoIterator<Item = (K, V)>,
    ) -> Result<&mut Self> {
        self.entry(None, |w| w.dictionary(items))
    }
    pub fn get_json(&self) -> String {
        self.get_json_with_style(self.settings.json_string_format)
    }
    pub fn get_json_with_style(&self, style: JsonStringStyle) -> String {
        if style == JsonStringStyle::Prettify {
            pretty(&self.buf)
        } else {
            let mut s = self.buf.clone();
            s.push('}');
            s
        }
    }
    /// DBreeze.Net8 1.144 keeps significant whitespace after escaped backslashes.
    pub fn get_json_net8(&self, style: JsonStringStyle) -> String {
        self.get_json_with_style(style)
    }
    pub fn finish(mut self) -> String {
        if self.settings.json_string_format == JsonStringStyle::Prettify {
            return pretty(&self.buf);
        }
        self.buf.push('}');
        self.buf
    }
}

// Biser places an opening bracket on its own line even after a property
// name. A quote after an even run of backslashes ends the string.
fn pretty(buf: &str) -> String {
    let mut result = String::with_capacity(buf.len());
    let mut indent = 0i32;
    let mut quoted = false;
    let mut prev = ',';
    let mut escaped = false;
    for c in buf.chars().chain(['}']) {
        if !quoted {
            if matches!(c, ' ' | '\t' | '\n' | '\r') {
                continue;
            }
            let line = match c {
                '{' | '[' => indent != 0,
                '}' | ']' => {
                    indent -= 1;
                    true
                }
                ',' => false,
                _ => matches!(prev, ',' | '[' | ']' | '{' | '}'),
            };
            if line {
                result.push('\n');
                result.extend(std::iter::repeat_n('\t', indent.max(0) as usize));
            }
            if matches!(c, '{' | '[') {
                indent += 1;
            }
        }
        result.push(c);
        if c == '"' && (!quoted || !escaped) {
            quoted = !quoted;
        }
        escaped = c == '\\' && quoted && !escaped;
        prev = c;
    }
    result
}
