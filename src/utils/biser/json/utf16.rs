//! In-memory System.String can contain unpaired UTF-16 surrogates. Keep
//! the normal UTF-8 representation plus the original value and byte offset
//! for each replacement that was *not* a literal U+FFFD.
use super::super::Utf16Unit;
use super::*;

/// JSON received as .NET UTF-16 units, before any UTF-8 transcoding.
pub struct Utf16Json {
    text: String,
    unpaired: Vec<(usize, u16)>,
}

impl Utf16Json {
    pub fn new(input: &[u16]) -> Self {
        let mut text = String::with_capacity(input.len());
        let mut unpaired = Vec::new();
        for c in char::decode_utf16(input.iter().copied()) {
            match c {
                Ok(c) => text.push(c),
                Err(e) => {
                    unpaired.push((text.len(), e.unpaired_surrogate()));
                    text.push(char::REPLACEMENT_CHARACTER);
                }
            }
        }
        Self { text, unpaired }
    }

    /// Read raw controls and escaped strings from Biser 1.144.
    /// Use Utf16Unit or Utf16String to recover unpaired units in values.
    /// String and object keys use the UTF-8 representation.
    pub fn decoder(&self, settings: JsonSettings) -> JsonDecoder<'_> {
        JsonDecoder::with_units(&self.text, settings, &self.unpaired)
    }
}

/// A .NET string value, including any unpaired UTF-16 surrogates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Utf16String(pub Vec<u16>);

// Formatting and unescaping literal Biser strings only insert/remove ASCII.
// Thus every U+FFFD in the source is still present in the same order, but
// may have moved. Check the original offset before replacing it.
fn restore_units(text: &str, original: &str, start: usize, unpaired: &[(usize, u16)]) -> Vec<u16> {
    let mut result = Vec::with_capacity(text.len());
    let mut replacements = original.match_indices(char::REPLACEMENT_CHARACTER);
    let mut pending = unpaired.iter().peekable();
    for unit in text.encode_utf16() {
        if unit == 0xfffd
            && let Some(&&(offset, raw)) = pending.peek()
            && let Some((i, _)) = replacements.next()
            && i + start == offset
        {
            result.push(raw);
            pending.next();
        } else {
            result.push(unit);
        }
    }
    result
}

impl JsonEncoder {
    /// Return the original UTF-16 units that .NET GetJSON would return.
    pub fn get_json_utf16(&self) -> Vec<u16> {
        self.get_json_utf16_with_style(self.settings.json_string_format)
    }
    pub fn get_json_utf16_with_style(&self, style: JsonStringStyle) -> Vec<u16> {
        if style == JsonStringStyle::Prettify {
            restore_units(&pretty(&self.buf), &self.buf, 0, &self.unpaired)
        } else {
            let mut result = restore_units(&self.buf, &self.buf, 0, &self.unpaired);
            result.push(b'}'.into());
            result
        }
    }

    /// Exact UTF-16 output using the DBreeze.Net8 1.144 formatter.
    pub fn get_json_utf16_net8(&self, style: JsonStringStyle) -> Vec<u16> {
        self.get_json_utf16_with_style(style)
    }

    fn unpaired_unit(&mut self, unit: u16) {
        self.unpaired.push((self.buf.len(), unit));
        self.buf.push(char::REPLACEMENT_CHARACTER);
    }
}

impl JsonEncoder {
    pub(super) fn quote_units(&mut self, units: &[u16]) {
        let Utf16Json { text, unpaired } = Utf16Json::new(units);
        let mut start = 0;
        self.buf.push('"');
        for (i, unit) in unpaired {
            self.quote_part(&text[start..i]);
            self.unpaired_unit(unit);
            start = i + char::REPLACEMENT_CHARACTER.len_utf8();
        }
        self.quote_part(&text[start..]);
        self.buf.push('"');
    }
}
impl JsonEncode for Utf16String {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        out.0.quote_units(&self.0);
        Ok(())
    }
}
impl JsonDecode for Utf16String {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        let start = d.position();
        let s = d.string()?;
        let (original, unpaired) = d.source_units(start);
        if s.contains(char::REPLACEMENT_CHARACTER) && original.contains("\\u") {
            let raw = restore_units(original, original, start, unpaired);
            return Net8JsonDecoder::from_utf16(Some(&raw)).get();
        }
        Ok(Self(restore_units(&s, original, start, unpaired)))
    }
}
impl JsonEncode for Utf16Unit {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        if let Some(c) = char::from_u32(self.0.into()) {
            c.write_json(out)
        } else {
            out.0.buf.push('"');
            out.0.unpaired_unit(self.0);
            out.0.buf.push('"');
            Ok(())
        }
    }
}
impl JsonDecode for Utf16Unit {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        let start = d.position();
        let s = d.string()?;
        if s.starts_with(char::REPLACEMENT_CHARACTER) {
            let (original, unpaired) = d.source_units(start);
            if original.contains("\\u") {
                let raw = restore_units(original, original, start, unpaired);
                return Net8JsonDecoder::from_utf16(Some(&raw)).get();
            }
            if let Some(&(i, unit)) = unpaired.first()
                && original.find(char::REPLACEMENT_CHARACTER) == Some(i - start)
            {
                return Ok(Self(unit));
            }
        }
        Self::first(&s)
    }
}
