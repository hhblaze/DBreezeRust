//! DBreeze.Net8 JSON writer with shared settings and anonymous scalar
//! writes. A style override affects only the current read. For
//! standard JSON use JsonEncoder::strict instead.
use super::*;
use crate::data_types::DateTimeOffset;
use std::{cell::Cell, rc::Rc};

/// A .NET wall clock with its effective local offset. Both modes use
/// ToUniversalTime for Default, EpochTime and Javascript. Only the ISO
/// round-trip format distinguishes Local and Unspecified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonDate {
    Local(DateTimeOffset),
    Unspecified(DateTimeOffset),
}
impl JsonDate {
    fn wall(self) -> DateTimeOffset {
        match self {
            Self::Local(w) | Self::Unspecified(w) => w,
        }
    }
}
impl JsonEncode for JsonDate {
    fn omit_property(&self) -> bool {
        self.wall().local.0 == 0
    }
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        use time::{MAX, SECOND};
        let DateTimeOffset {
            local,
            offset_minutes,
        } = self.wall();
        check(
            offset_minutes.unsigned_abs() <= 840 && local.0 <= MAX,
            "invalid local date or offset",
        )?;
        if out.0.settings.date_format != DateTimeStyle::Iso {
            let utc = (local.0 as i64 - i64::from(offset_minutes) * (60 * SECOND) as i64)
                .clamp(0, MAX as i64);
            return DateTime(utc as u64).write_json(out);
        }
        local.write_json(JsonValue(out.0))?;
        let buf = &mut out.0.buf;
        // The ordinary UTC writer always ends an ISO value with Z".
        buf.truncate(buf.len() - 2);
        if matches!(self, Self::Local(_)) {
            let magnitude = offset_minutes.unsigned_abs();
            let sign = if offset_minutes < 0 { '-' } else { '+' };
            write!(buf, "{sign}{:02}:{:02}", magnitude / 60, magnitude % 60).unwrap();
        }
        buf.push('"');
        Ok(())
    }
}

/// IJsonEncoder writes only the properties of the current object.
pub trait Net8JsonEncode {
    fn encode_properties(&self, out: &mut Net8JsonEncoder) -> Result<()>;
}

/// GetJSON exposes the current state without closing the writer.
/// Raw values and empty property names may produce text that is invalid according to standard JSON.
pub struct Net8JsonEncoder {
    settings: Rc<Cell<JsonSettings>>,
    out: JsonEncoder,
    separator: bool,
}
impl Default for Net8JsonEncoder {
    fn default() -> Self {
        Self::new()
    }
}
impl Net8JsonEncoder {
    pub fn new() -> Self {
        Self::with_settings(Rc::default())
    }
    pub fn with_settings(settings: Rc<Cell<JsonSettings>>) -> Self {
        Self {
            out: Self::builder(settings.get()),
            settings,
            separator: false,
        }
    }
    fn builder(settings: JsonSettings) -> JsonEncoder {
        JsonEncoder {
            allow_special: true,
            ..JsonEncoder::with_settings(settings)
        }
    }
    pub fn from_object(
        item: Option<&dyn Net8JsonEncode>,
        settings: Rc<Cell<JsonSettings>>,
    ) -> Result<Self> {
        let mut writer = Self::with_settings(settings);
        if let Some(obj) = item {
            obj.encode_properties(&mut writer)?;
        }
        Ok(writer)
    }
    /// Use the optional 1.144 control escape format for subsequent writes.
    pub fn set_escape_control_characters(&mut self, enabled: bool) {
        self.out.set_escape_control_characters(enabled);
    }
    fn property(&mut self, write_name: impl FnOnce(&mut JsonEncoder)) {
        if self.separator {
            self.out.buf.push(',');
        }
        write_name(&mut self.out);
        self.out.buf.push(':');
        self.separator = true;
    }
    fn begin(&mut self, name: Option<&str>, absent: bool) -> bool {
        if let Some(key) = name.filter(|key| !key.is_empty()) {
            if absent {
                return false;
            }
            self.property(|out| out.quote(key));
        }
        true
    }
    fn raw(&mut self, value: impl JsonEncode) -> Result<&mut Self> {
        self.out.settings = self.settings.get();
        value.write_json(JsonValue(&mut self.out))?;
        Ok(self)
    }
    /// Add a scalar property. Empty names select the anonymous overload.
    pub fn add(&mut self, name: &str, value: impl JsonEncode) -> Result<&mut Self> {
        if self.begin(Some(name), value.omit_property()) {
            self.raw(value)?;
        }
        Ok(self)
    }
    /// Preserve all UTF-16 units in the property name and the value.
    pub fn add_utf16(&mut self, name: Option<&[u16]>, value: impl JsonEncode) -> Result<&mut Self> {
        if let Some(key) = name.filter(|key| !key.is_empty()) {
            if value.omit_property() {
                return Ok(self);
            }
            self.property(|out| out.quote_units(key));
        }
        self.raw(value)
    }
    /// Anonymous writes add no separators of their own.
    pub fn push(&mut self, value: impl JsonEncode) -> Result<&mut Self> {
        self.raw(value)
    }
    fn container(
        &mut self,
        array: bool,
        write: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<&mut Self> {
        check(self.out.depth < LIMIT, "JSON nesting limit")?;
        self.out.buf.push(if array { '[' } else { '{' });
        self.separator = false;
        self.out.depth += 1;
        let result = write(self);
        self.out.depth -= 1;
        result?;
        self.out.buf.push(if array { ']' } else { '}' });
        self.separator = true;
        Ok(self)
    }
    /// Pass None for the property name when writing an array element.
    pub fn add_object(
        &mut self,
        name: Option<&str>,
        item: Option<&dyn Net8JsonEncode>,
    ) -> Result<&mut Self> {
        if !self.begin(name, item.is_none()) {
            return Ok(self);
        }
        match item {
            Some(obj) => self.container(false, |w| obj.encode_properties(w)),
            None => self.raw(None::<u8>),
        }
    }
    /// The callback writes each element, including any nulls.
    pub fn add_list<I: IntoIterator>(
        &mut self,
        name: Option<&str>,
        items: Option<I>,
        mut emit: impl FnMut(&mut Self, I::Item) -> Result<()>,
    ) -> Result<&mut Self> {
        let Some(items) = items else {
            if self.begin(name, true) {
                self.separator = true;
                self.raw(None::<u8>)?;
            }
            return Ok(self);
        };
        // A failed iteration must not publish the name, separator, or
        // partial payload. Restore UTF-16 metadata together with the text.
        let mut field = ListWrite::new(self);
        field.writer.begin(name, false);
        field.writer.container(true, |out| {
            for item in items {
                if out.separator {
                    out.out.buf.push(',');
                    out.separator = false;
                }
                emit(out, item)?;
                out.separator = true;
            }
            Ok(())
        })?;
        field.complete = true;
        drop(field);
        Ok(self)
    }
    /// The source is opened once for both named and anonymous arrays.
    pub fn add_enumerable<I: IntoIterator>(
        &mut self,
        name: Option<&str>,
        mut source: impl FnMut() -> I,
        emit: impl FnMut(&mut Self, I::Item) -> Result<()>,
    ) -> Result<&mut Self> {
        self.add_list(name, Some(source()), emit)
    }
    /// Keys must already have been converted to their CLR string form.
    pub fn add_dictionary<K: AsRef<str>, V, I: IntoIterator<Item = (K, V)>>(
        &mut self,
        name: Option<&str>,
        items: Option<I>,
        mut emit: impl FnMut(&mut Self, V) -> Result<()>,
    ) -> Result<&mut Self> {
        if !self.begin(name, items.is_none()) {
            return Ok(self);
        }
        let Some(items) = items else {
            self.separator = true;
            return self.raw(None::<u8>);
        };
        self.container(false, |out| {
            for (key, value) in items {
                out.property(|e| e.quote(key.as_ref()));
                emit(out, value)?;
                out.separator = true;
            }
            Ok(())
        })
    }
    pub fn get_json_utf16(&mut self) -> Vec<u16> {
        self.get_json_utf16_with_style(self.settings.get().json_string_format)
    }
    pub fn get_json(&mut self) -> String {
        self.get_json_with_style(self.settings.get().json_string_format)
    }
    pub fn get_json_with_style(&mut self, style: JsonStringStyle) -> String {
        self.out.get_json_net8(style)
    }
    pub fn get_json_utf16_with_style(&mut self, style: JsonStringStyle) -> Vec<u16> {
        self.out.get_json_utf16_net8(style)
    }
}

// Also restore the parent on unwinding from a one-shot iterator.
struct ListWrite<'a> {
    writer: &'a mut Net8JsonEncoder,
    length: usize,
    units: usize,
    depth: usize,
    separator: bool,
    complete: bool,
}

impl<'a> ListWrite<'a> {
    fn new(writer: &'a mut Net8JsonEncoder) -> Self {
        Self {
            length: writer.out.buf.len(),
            units: writer.out.unpaired.len(),
            depth: writer.out.depth,
            separator: writer.separator,
            writer,
            complete: false,
        }
    }
}

impl Drop for ListWrite<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.writer.out.buf.truncate(self.length);
            self.writer.out.unpaired.truncate(self.units);
            self.writer.out.depth = self.depth;
            self.writer.separator = self.separator;
        }
    }
}
