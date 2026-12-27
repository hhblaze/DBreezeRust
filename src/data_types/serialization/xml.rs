mod duration;
use super::{DateOnly, DateTimeOffset, DbByteArray, DbDateTime, TimeOnly, scalars};
use crate::{
    Result, check, invalid,
    utils::{BytesProcessing, biser::json::number_text},
};
use crate::{
    data_types::{DateTime, Decimal, Guid},
    utils::biser::{
        TimeSpan,
        json::{format_guid, parse_guid},
    },
};
pub use roxmltree::Node as XmlElement;

const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
const NS: &str = r#" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema""#;

fn valid_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c == '_' || c.is_alphabetic())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Ordered attributes of the current XML element. The writer validates
/// unqualified names, escapes attribute values and rejects duplicates.
pub struct XmlAttributes<'a> {
    out: &'a mut String,
    names: Vec<String>,
}
impl XmlAttributes<'_> {
    pub fn write(&mut self, name: &str, value: &str) -> Result<()> {
        check(
            valid_name(name) && name != "xmlns",
            "invalid XML attribute name",
        )?;
        check(
            !self.names.iter().any(|n| n == name),
            "duplicate XML attribute",
        )?;
        self.names.push(name.to_owned());
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        for ch in value.chars() {
            match ch {
                '\r' => self.out.push_str("&#xD;"),
                '\n' => self.out.push_str("&#xA;"),
                '\t' => self.out.push_str("&#x9;"),
                '"' => self.out.push_str("&quot;"),
                '&' => self.out.push_str("&amp;"),
                '<' => self.out.push_str("&lt;"),
                '>' => self.out.push_str("&gt;"),
                '\u{fffe}' | '\u{ffff}' | '\0'..='\u{1f}' => {
                    return Err(invalid("invalid XML attribute text"));
                }
                _ => self.out.push(ch),
            }
        }
        self.out.push('"');
        Ok(())
    }
}

/// Implement this for DTOs using XmlSerializator::element with the exact
/// XML member names and order expected by the .NET XmlSerializer.
pub trait XmlValue: Sized {
    const ROOT: &'static str;
    const COMPLEX: bool = true;
    /// Mark a nonempty whitespace-only string at the document root.
    fn preserve_root_whitespace(&self) -> bool {
        false
    }
    fn write_attributes(&self, _attrs: &mut XmlAttributes<'_>) -> Result<()> {
        Ok(())
    }
    fn write_content(&self, out: &mut String) -> Result<()>;
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self>;
    fn nil(&self) -> bool {
        false
    }
}
/// Static XML helpers. The net8.0 reference exposes the type with
/// no public constructor. Rust provides associated functions for DbXml.
///
/// ```compile_fail
/// let _instance = dbreeze::data_types::XmlSerializator {};
/// ```
pub struct XmlSerializator {
    _private: (),
}
impl XmlSerializator {
    pub fn serialize_xml<T: XmlValue>(value: &T) -> Result<String> {
        check(!value.nil(), "null XML root")?;
        let mut out = String::new();
        Self::write_tag(T::ROOT, value, true, &mut out)?;
        Ok(out)
    }
    pub fn deserialize_xml<T: XmlValue>(text: &str) -> Result<T> {
        // Normalize literal carriage returns before processing entities.
        // A CR immediately before a reference must not survive as CR.
        let normalized;
        let text = if text.contains('\r') {
            normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            &normalized
        } else {
            text
        };
        let doc = roxmltree::Document::parse(text).map_err(|_| invalid("invalid DBreeze XML"))?;
        let root = doc.root_element();
        check(
            root.has_tag_name(T::ROOT) && root.tag_name().namespace().is_none(),
            "unexpected XML root",
        )?;
        T::read_element(root)
    }
    pub fn element<T: XmlValue>(name: &str, value: &T, out: &mut String) -> Result<()> {
        Self::write_tag(name, value, false, out)
    }
    fn write_tag<T: XmlValue>(name: &str, value: &T, root: bool, out: &mut String) -> Result<()> {
        check(valid_name(name), "invalid XML name")?;
        out.push('<');
        out.push_str(name);
        if root && T::COMPLEX {
            out.push_str(NS);
        }
        if root && value.preserve_root_whitespace() {
            out.push_str(" xml:space=\"preserve\"");
        }
        if value.nil() {
            out.push_str(" xsi:nil=\"true\" />");
            return Ok(());
        }
        value.write_attributes(&mut XmlAttributes {
            out,
            names: Vec::new(),
        })?;
        out.push('>');
        let start = out.len();
        value.write_content(out)?;
        if out.len() == start {
            out.pop();
            out.push_str(" />");
        } else {
            out.push_str("</");
            out.push_str(name);
            out.push('>');
        }
        Ok(())
    }
}
fn text(node: XmlElement<'_, '_>) -> Result<String> {
    let mut result = String::new();
    for child in node.children() {
        check(!child.is_element(), "unexpected XML element")?;
        if child.is_text() {
            result.push_str(child.text().unwrap_or_default());
        }
    }
    Ok(result)
}
impl XmlValue for String {
    const ROOT: &'static str = "string";
    const COMPLEX: bool = false;
    fn preserve_root_whitespace(&self) -> bool {
        !self.is_empty() && self.trim().is_empty()
    }
    fn write_content(&self, out: &mut String) -> Result<()> {
        for c in self.chars() {
            match c {
                '\r' => out.push_str("&#xD;"),
                '\n' | '\t' => out.push(c),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '&' => out.push_str("&amp;"),
                '\u{fffe}' | '\u{ffff}' | '\0'..='\u{1f}' => {
                    return Err(invalid("invalid XML character"));
                }
                _ => out.push(c),
            }
        }
        Ok(())
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        // XmlSerializer's primitive string reader fails on comments,
        // processing instructions and child elements inside the value.
        check(
            node.children().all(|n| n.is_text()),
            "unexpected XML string node",
        )?;
        text(node)
    }
}
impl<T: XmlValue> XmlValue for Option<T> {
    const ROOT: &'static str = T::ROOT;
    const COMPLEX: bool = T::COMPLEX;
    fn preserve_root_whitespace(&self) -> bool {
        self.as_ref()
            .is_some_and(XmlValue::preserve_root_whitespace)
    }
    fn write_attributes(&self, attrs: &mut XmlAttributes<'_>) -> Result<()> {
        if let Some(v) = self {
            v.write_attributes(attrs)?;
        }
        Ok(())
    }
    fn nil(&self) -> bool {
        self.is_none()
    }
    fn write_content(&self, out: &mut String) -> Result<()> {
        if let Some(v) = self {
            v.write_content(out)?;
        }
        Ok(())
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        match node.attribute((XSI, "nil")).map(str::trim) {
            Some("true" | "1") => Ok(None),
            Some("false" | "0") | None => T::read_element(node).map(Some),
            _ => Err(invalid("invalid xsi:nil")),
        }
    }
}

// TemporalXml<T> uses the invariant round-trip format. Old empty elements
// contain no recoverable date or time and represent the minimum value.
impl XmlValue for DateOnly {
    const ROOT: &'static str = "DateOnly";
    fn write_content(&self, out: &mut String) -> Result<()> {
        self.write_date(out)
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        let raw = text(node)?;
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        Self::parse_date(&raw)
    }
}
impl XmlValue for TimeOnly {
    const ROOT: &'static str = "TimeOnly";
    fn write_content(&self, out: &mut String) -> Result<()> {
        self.write_time(out, true)
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        let raw = text(node)?;
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        check(raw.len() == 16, "invalid TimeOnly XML width")?;
        crate::utils::biser::json::time::clock_ticks(&raw).map(Self)
    }
}

macro_rules! atom {
    ($t:ty,$root:literal,$render:expr) => {
        impl XmlValue for $t {
            const ROOT: &'static str = $root;
            const COMPLEX: bool = false;
            fn write_content(&self, out: &mut String) -> Result<()> {
                out.push_str(&($render)(*self)?);
                Ok(())
            }
            fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
                let value = text(node)?;
                let raw = match (Self::ROOT, value.trim()) {
                    ("boolean", "1") => "true",
                    ("boolean", "0") => "false",
                    (_, v) => v,
                };
                raw.parse().map_err(|_| invalid("invalid XML scalar"))
            }
        }
    };
}
fn decimal<T: ToString>(v: T) -> Result<String> {
    Ok(v.to_string())
}
atom!(bool, "boolean", decimal);
atom!(i8, "byte", decimal);
atom!(u8, "unsignedByte", decimal);
atom!(i16, "short", decimal);
atom!(u16, "unsignedShort", decimal);
atom!(i32, "int", decimal);
atom!(u32, "unsignedInt", decimal);
atom!(i64, "long", decimal);
atom!(u64, "unsignedLong", decimal);
fn real<T: crate::utils::biser::JsonEncode + Into<f64> + Copy>(v: T) -> Result<String> {
    let f = v.into();
    if f.is_finite() {
        return number_text(v);
    }
    Ok(if f.is_nan() {
        "NaN"
    } else if f.is_sign_negative() {
        "-INF"
    } else {
        "INF"
    }
    .to_owned())
}
macro_rules! float {
    ($t:ty,$root:literal) => {
        impl XmlValue for $t {
            const ROOT: &'static str = $root;
            const COMPLEX: bool = false;
            fn write_content(&self, out: &mut String) -> Result<()> {
                out.push_str(&real(*self)?);
                Ok(())
            }
            fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
                let value = text(node)?;
                let n = value
                    .trim()
                    .parse::<Self>()
                    .map_err(|_| invalid("invalid XML number"))?;
                // .NET canonicalizes NaN to a negative quiet NaN.
                Ok(if n.is_nan() {
                    Self::NAN.copysign(-1.0)
                } else {
                    n
                })
            }
        }
    };
}
float!(f32, "float");
float!(f64, "double");
impl XmlValue for Vec<u8> {
    const ROOT: &'static str = "base64Binary";
    const COMPLEX: bool = false;
    fn write_content(&self, out: &mut String) -> Result<()> {
        out.push_str(&BytesProcessing::to_base64(self));
        Ok(())
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        crate::utils::biser::json::decode_base64(&text(node)?)
    }
}

macro_rules! list {
    ($t:ty,$root:literal) => {
        impl XmlValue for Vec<$t> {
            const ROOT: &'static str = $root;
            fn write_content(&self, out: &mut String) -> Result<()> {
                for item in self {
                    XmlSerializator::element(<$t>::ROOT, item, out)?;
                }
                Ok(())
            }
            fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
                let mut values = Vec::new();
                for n in node.children() {
                    if matches!($root, "ArrayOfDateOnly" | "ArrayOfTimeOnly") {
                        // TemporalXml.Read expects unqualified items and only
                        // XML whitespace, comments or instructions between them.
                        if n.is_text() {
                            check(
                                n.text()
                                    .unwrap_or_default()
                                    .trim_matches([' ', '\t', '\r', '\n'])
                                    .is_empty(),
                                "unexpected XML calendar list text",
                            )?;
                        } else if n.is_element() {
                            check(
                                n.tag_name().namespace().is_none(),
                                "unexpected XML calendar namespace",
                            )?;
                        }
                    }
                    if n.is_element() {
                        check(n.has_tag_name(<$t>::ROOT), "unexpected XML list item")?;
                        values.push(<$t>::read_element(n)?);
                    }
                }
                Ok(values)
            }
        }
    };
}
macro_rules! text_atom {
    ($t:ty,$root:literal,$render:expr,$parse:expr) => {
        impl XmlValue for $t {
            const ROOT: &'static str = $root;
            const COMPLEX: bool = false;
            fn write_content(&self, out: &mut String) -> Result<()> {
                out.push_str(&($render)(*self)?);
                Ok(())
            }
            fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
                ($parse)(text(node)?.trim())
            }
        }
    };
}
text_atom!(
    char,
    "char",
    |c: char| -> Result<String> {
        check(c.len_utf16() == 1, ".NET char requires one UTF-16 unit")?;
        Ok((c as u32).to_string())
    },
    |s: &str| {
        s.parse::<u16>()
            .ok()
            .and_then(|v| char::from_u32(v as u32))
            .ok_or_else(|| invalid("invalid XML char"))
    }
);
text_atom!(
    Guid,
    "guid",
    |v| -> Result<String> {
        let mut s = String::with_capacity(36);
        format_guid(v, &mut s);
        Ok(s)
    },
    parse_guid
);
text_atom!(DateTime, "dateTime", scalars::iso, scalars::parse_wall);
text_atom!(
    DbDateTime,
    "dateTime",
    DbDateTime::format,
    DbDateTime::parse
);
text_atom!(
    DateTimeOffset,
    "dateTimeOffset",
    |v: DateTimeOffset| v.format(true),
    DateTimeOffset::parse
);
text_atom!(TimeSpan, "TimeSpan", duration::format, duration::parse);
text_atom!(Decimal, "decimal", number_text, |s: &str| {
    check(!s.contains(['e', 'E']), "unexpected XML exponent")?;
    scalars::parse_decimal(s)
});
impl XmlValue for DbByteArray {
    const ROOT: &'static str = "base64Binary";
    const COMPLEX: bool = false;
    fn write_content(&self, out: &mut String) -> Result<()> {
        self.0.write_content(out)
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        Vec::<u8>::read_element(node).map(Self)
    }
}

macro_rules! lists{
    ($($t:ty=>$root:literal),+$(,)?)=>{$(
        list!($t,$root);
        list!(Option<$t>,$root);
    )+};
}
lists!(
    DateOnly=>"ArrayOfDateOnly", TimeOnly=>"ArrayOfTimeOnly",
    String=>"ArrayOfString",bool=>"ArrayOfBoolean",i8=>"ArrayOfByte",
    i16=>"ArrayOfShort",u16=>"ArrayOfUnsignedShort",
    i32=>"ArrayOfInt",u32=>"ArrayOfUnsignedInt",i64=>"ArrayOfLong",u64=>"ArrayOfUnsignedLong",
    f32=>"ArrayOfFloat",f64=>"ArrayOfDouble",char=>"ArrayOfChar",
    Decimal=>"ArrayOfDecimal", Guid=>"ArrayOfGuid", DateTime=>"ArrayOfDateTime",
    DbDateTime=>"ArrayOfDateTime", DateTimeOffset=>"ArrayOfDateTimeOffset",
    TimeSpan=>"ArrayOfTimeSpan",DbByteArray=>"ArrayOfBase64Binary",Vec<u8> =>"ArrayOfBase64Binary",
);
list!(Option<u8>, "ArrayOfUnsignedByte");

use crate::{
    LockMode, StorageMode,
    data_types::{EnumValue, NamedEnum},
    exceptions::DBreezeErrorCode,
    utils::biser::{
        Compression,
        json::{DateTimeStyle, JsonStringStyle},
    },
    vector::{NeighbourSelection, TurboQuantMode},
};

// XmlSerializer uses the case-sensitive identifier even for the simple
// root. Do not trim whitespace, accept numeric strings or discard flags.
fn enum_member<T: NamedEnum>(node: XmlElement<'_, '_>) -> Result<T> {
    let s = text(node)?;
    T::VARIANTS
        .iter()
        .copied()
        .find(|item| item.clr_name() == s)
        .ok_or_else(|| invalid("unknown XML enumeration member"))
}
impl<E: NamedEnum + XmlValue> XmlValue for EnumValue<E> {
    const ROOT: &'static str = E::ROOT;
    const COMPLEX: bool = E::COMPLEX;
    fn write_content(&self, out: &mut String) -> Result<()> {
        self.variant()
            .ok_or_else(|| invalid("undefined XML enumeration member"))?
            .write_content(out)
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        E::read_element(node).map(Self::from)
    }
}
macro_rules! xml_enums{
    ($($t:ty=>$root:literal, $list:literal);+ $(;)?)=>{$(
        impl XmlValue for $t{
            const ROOT:&'static str=$root;
            const COMPLEX:bool=false;
            fn write_content(&self,out:&mut String)->Result<()>{
                out.push_str(self.clr_name());
                Ok(())
            }
            fn read_element(node:XmlElement<'_, '_>)->Result<Self>{enum_member(node)}
        }
        lists!($t=>$list);
    )+}
}
xml_enums! {
    StorageMode=>"eStorage","ArrayOfEStorage";
    LockMode=>"eTransactionTablesLockTypes","ArrayOfETransactionTablesLockTypes";
    DBreezeErrorCode=>"eDBreezeExceptions","ArrayOfEDBreezeExceptions";
    Compression=>"eCompressionMethod","ArrayOfECompressionMethod";
    DateTimeStyle=>"DateTimeStyle","ArrayOfDateTimeStyle";
    JsonStringStyle=>"JsonStringStyle","ArrayOfJsonStringStyle";
    TurboQuantMode=>"eTurboQuantMode","ArrayOfETurboQuantMode";
    NeighbourSelection=>"eNeighbourSelectionHeuristicOfSingle","ArrayOfENeighbourSelectionHeuristicOfSingle";
}

/// XML representation of the nested enum on `VectorTableParameters<double>`.
/// Bare NeighbourSelection uses the `VectorTableParameters<float>` XML name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XmlNeighbourSelection64(pub NeighbourSelection);
impl XmlValue for XmlNeighbourSelection64 {
    const ROOT: &'static str = "eNeighbourSelectionHeuristicOfDouble";
    const COMPLEX: bool = false;
    fn write_content(&self, out: &mut String) -> Result<()> {
        self.0.write_content(out)
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        enum_member(node).map(Self)
    }
}
lists!(XmlNeighbourSelection64=>"ArrayOfENeighbourSelectionHeuristicOfDouble");
