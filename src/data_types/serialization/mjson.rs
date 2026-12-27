mod input;
mod output;
use crate::exceptions::DBreezeErrorCode as Code;
use crate::{
    Result, check, invalid,
    utils::{
        BytesProcessing,
        biser::{JsonDecoder, json::number_text},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::ser::{CharEscape, CompactFormatter, Formatter};
use std::any::{Any, TypeId};
use std::io::Write;

/// System.Text.Json escaping for the default DBreeze.Net8 MJSON options.
#[derive(Default)]
struct NetJson {
    depth: usize,
}
impl NetJson {
    // At depth 64 the .NET writer can close the empty container, but it
    // refuses to enter another converter, even for a scalar child.
    fn child(&self) -> Result<()> {
        check(self.depth < 64, "MJSON write depth exceeds 64")
    }
}
impl Formatter for NetJson {
    fn begin_array<W: Write + ?Sized>(&mut self, w: &mut W) -> Result<()> {
        self.depth += 1;
        CompactFormatter.begin_array(w)
    }
    fn end_array<W: Write + ?Sized>(&mut self, w: &mut W) -> Result<()> {
        self.depth -= 1;
        CompactFormatter.end_array(w)
    }
    fn begin_array_value<W: Write + ?Sized>(&mut self, w: &mut W, first: bool) -> Result<()> {
        self.child()?;
        CompactFormatter.begin_array_value(w, first)
    }
    fn begin_object<W: Write + ?Sized>(&mut self, w: &mut W) -> Result<()> {
        self.depth += 1;
        CompactFormatter.begin_object(w)
    }
    fn end_object<W: Write + ?Sized>(&mut self, w: &mut W) -> Result<()> {
        self.depth -= 1;
        CompactFormatter.end_object(w)
    }
    fn begin_object_key<W: Write + ?Sized>(&mut self, w: &mut W, first: bool) -> Result<()> {
        self.child()?;
        CompactFormatter.begin_object_key(w, first)
    }
    fn write_string_fragment<W: Write + ?Sized>(&mut self, w: &mut W, s: &str) -> Result<()> {
        let mut start = 0;
        for (i, c) in s.char_indices() {
            if (' '..='~').contains(&c) && !matches!(c, '&' | '\'' | '+' | '<' | '>' | '\u{60}') {
                continue;
            }
            w.write_all(&s.as_bytes()[start..i])?;
            for unit in c.encode_utf16(&mut [0u16; 2]) {
                write!(w, "\\u{unit:04X}")?;
            }
            start = i + c.len_utf8();
        }
        w.write_all(&s.as_bytes()[start..])
    }
    fn write_char_escape<W: Write + ?Sized>(&mut self, w: &mut W, c: CharEscape) -> Result<()> {
        match c {
            CharEscape::Quote => w.write_all(br"\u0022"),
            CharEscape::AsciiControl(x) => write!(w, "\\u{x:04X}"),
            other => CompactFormatter.write_char_escape(w, other),
        }
    }
    fn write_f32<W: Write + ?Sized>(&mut self, w: &mut W, x: f32) -> Result<()> {
        w.write_all(number_text(x)?.as_bytes())
    }
    fn write_f64<W: Write + ?Sized>(&mut self, w: &mut W, x: f64) -> Result<()> {
        w.write_all(number_text(x)?.as_bytes())
    }
    fn write_byte_array<W: Write + ?Sized>(&mut self, w: &mut W, bytes: &[u8]) -> Result<()> {
        write!(w, "\"{}\"", BytesProcessing::to_base64(bytes))
    }
}
// Check JSON container depth, including members skipped as unknown during
// deserialization. serde_json validates the grammar and matching delimiters.
fn depth_limit(text: &[u8]) -> Result<()> {
    const LIMIT: usize = 64;
    if text.len() <= 2 * LIMIT {
        return Ok(());
    }
    let mut quoted = false;
    let mut escape = false;
    let mut depth = 0usize;
    for &b in text {
        if escape {
            escape = false;
            continue;
        }
        match b {
            b'\\' if quoted => escape = true,
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                depth += 1;
                check(depth <= LIMIT, "MJSON depth exceeds 64")?;
            }
            b']' | b'}' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

pub struct JsonSerializator;
impl JsonSerializator {
    /// Serialize a nullable CLR string, including isolated UTF-16 units.
    pub fn serialize_mjson_string(value: Option<&[u16]>) -> Result<String> {
        Self::serialize_mjson(&value.map(String::from_utf16_lossy))
    }

    /// The direct API parses null or empty text differently from an empty
    /// DbMJSON wrapper. JSON null itself remains a four-character input.
    pub fn deserialize_mjson_net8<T: DeserializeOwned + 'static>(
        text: Option<&[u16]>,
    ) -> Result<T> {
        let read = || {
            let s = text.ok_or(crate::utils::FieldError::ArgumentNull)?;
            let s = String::from_utf16(s).map_err(|_| crate::utils::FieldError::Argument)?;
            Self::read(&s)
        };
        read().map_err(|e| Code::MJsonDeserialization.wrap(e))
    }

    pub fn serialize_mjson<T: Serialize + 'static>(value: &T) -> Result<String> {
        Self::write(value).map_err(|e| Code::MJsonSerialization.wrap(e))
    }
    fn write<T: Serialize + 'static>(value: &T) -> Result<String> {
        let any = value as &dyn Any;
        if let Some(bytes) = any.downcast_ref::<Vec<u8>>() {
            return Ok(format!("\"{}\"", BytesProcessing::to_base64(bytes)));
        }
        if let Some(bytes) = any.downcast_ref::<Option<Vec<u8>>>() {
            return Ok(bytes.as_deref().map_or_else(
                || "null".to_owned(),
                |b| format!("\"{}\"", BytesProcessing::to_base64(b)),
            ));
        }
        let mut buf = Vec::new();
        value
            .serialize(output::Checked(
                &mut serde_json::Serializer::with_formatter(&mut buf, NetJson::default()),
            ))
            .map_err(std::io::Error::other)?;
        String::from_utf8(buf).map_err(|_| invalid("invalid MJSON UTF-8"))
    }
    pub fn deserialize_mjson<T: DeserializeOwned + 'static>(text: &str) -> Result<T> {
        Self::read(text).map_err(|e| Code::MJsonDeserialization.wrap(e))
    }
    fn read<T: DeserializeOwned + 'static>(text: &str) -> Result<T> {
        let nullable = TypeId::of::<T>() == TypeId::of::<Option<Vec<u8>>>();
        if nullable || TypeId::of::<T>() == TypeId::of::<Vec<u8>>() {
            let mut reader = JsonDecoder::strict(text, Default::default());
            let value: Box<dyn Any> = if nullable {
                Box::new(reader.get::<Option<Vec<u8>>>()?)
            } else {
                Box::new(reader.get::<Vec<u8>>()?)
            };
            reader.finish()?;
            return value
                .downcast::<T>()
                .map(|v| *v)
                .map_err(|_| invalid("MJSON byte array type"));
        }
        depth_limit(text.as_bytes())?;
        let mut reader = serde_json::Deserializer::from_str(text);
        let value = T::deserialize(input::Input(&mut reader))?;
        reader.end()?;
        Ok(value)
    }
}
