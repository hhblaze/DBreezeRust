use dbreeze::{
    Decode, Encode, Result,
    data_types::{DbMJson, DbXml, JsonSerializator as Json, Utf16String},
    exceptions::DBreezeException,
    utils::FieldError,
};
mod clr_raw;
use clr_raw::Raw;
fn bytes(v: Option<&[u8]>) -> String {
    use std::fmt::Write;
    let Some(b) = v else { return "-".into() };
    let mut res = String::with_capacity(b.len() * 2 + 1);
    res.push('+');
    for n in b {
        write!(res, "{n:02X}").unwrap();
    }
    res
}
fn wire(v: &str) -> String {
    bytes(Some(v.as_bytes()))
}
impl Raw for String {
    fn raw(self) -> Option<Vec<u8>> {
        Utf16String(self.encode_utf16().collect()).raw()
    }
}
fn raw(v: impl Raw) -> String {
    bytes(v.raw().as_deref())
}
fn check(read: impl FnOnce() -> Result<String>) -> String {
    use std::error::Error;
    match read() {
        Ok(v) => v,
        Err(e) if DBreezeException::from_io(&e).is_some() => {
            let cause = DBreezeException::from_io(&e)
                .unwrap()
                .source()
                .and_then(|e| e.downcast_ref::<std::io::Error>())
                .and_then(FieldError::from_io);
            if cause == Some(FieldError::ArgumentNull) {
                "db/null".into()
            } else {
                "db/error".into()
            }
        }
        Err(e) => FieldError::from_io(&e)
            .unwrap_or_else(|| panic!("{e:?}"))
            .exception_name()
            .into(),
    }
}
fn string_value(label: &str, value: Option<&[u16]>) {
    let json = check(|| {
        let w = DbMJson::from_utf16(value)?;
        let text = Json::serialize_mjson_string(value)?;
        assert_eq!(text, w.serialized_object());
        Ok(format!(
            "{} {} {} {}",
            wire(&text),
            bytes(Some(&w.encode()?)),
            raw(w.get_net8()?),
            raw(Json::deserialize_mjson::<Option<String>>(&text)?)
        ))
    });
    let xml = check(|| {
        let w = DbXml::from_utf16(value)?;
        Ok(format!(
            "{} {} {}",
            wire(w.serialized_object()),
            bytes(Some(&w.encode()?)),
            raw(w.get_net8()?)
        ))
    });
    println!("json-string {label} {json}");
    println!("xml-string {label} {xml}");
}
macro_rules! value {
    ($label:literal,$t:ty,$v:expr) => {{
        let value: $t = $v;
        let json = check(|| {
            let w = DbMJson::new(value.clone())?;
            let text = Json::serialize_mjson(&value)?;
            assert_eq!(text, w.serialized_object());
            Ok(format!(
                "{} {} {} {}",
                wire(&text),
                bytes(Some(&w.encode()?)),
                raw(w.get_net8()?),
                raw(Json::deserialize_mjson::<$t>(&text)?)
            ))
        });
        let xml = check(|| {
            let w = DbXml::new_net8(value)?;
            Ok(format!(
                "{} {} {}",
                wire(w.serialized_object()),
                bytes(Some(&w.encode()?)),
                raw(w.get_net8()?)
            ))
        });
        println!("json-value {} {json}", $label);
        println!("xml-value {} {xml}", $label);
    }};
}
fn load_all(b: Option<&[u8]>) -> Result<()> {
    macro_rules! load {
        ($label:literal,$t:ty) => {{
            let j = b
                .map(DbMJson::<$t>::decode)
                .transpose()?
                .unwrap_or_default();
            let x = b.map(DbXml::<$t>::decode).transpose()?.unwrap_or_default();
            let json = check(|| Ok(raw(j.get_net8()?)));
            let xml = check(|| Ok(raw(x.get_net8()?)));
            let s = b.map(|_| j.serialized_object().encode_utf16().collect::<Vec<_>>());
            let parse = check(|| Ok(raw(Json::deserialize_mjson_net8::<$t>(s.as_deref())?)));
            println!(
                "json-load {} {} {json} {parse}",
                $label,
                wire(j.serialized_object())
            );
            println!("xml-load {} {} {xml}", $label, wire(x.serialized_object()));
        }};
    }
    load!("int", i32);
    load!("optional", Option<i32>);
    load!("str", Option<String>);
    load!("bytes", Option<Vec<u8>>);
    load!("bool", bool);
    load!("double", f64);
    Ok(())
}
fn main() -> Result<()> {
    for i in 0..=u16::MAX {
        string_value(&i.to_string(), Some(&[i]));
    }
    string_value("mixed", None);
    for s in [
        "", "  ", "\t \n", "\r\n ", "a\nb", "a\rb", "a\r\nb", "\"'<&>", "Я🐝",
    ] {
        string_value("mixed", Some(&s.encode_utf16().collect::<Vec<_>>()));
    }
    string_value("mixed", Some(&[0xd800, 0xd800, 0xdc00]));
    string_value("mixed", Some(&[0xdc00, 0xd800]));
    string_value("mixed", Some(&"\\uDFFF".encode_utf16().collect::<Vec<_>>()));
    for i in [i32::MIN, -1, 0, 1, 7, 128, i32::MAX] {
        value!("int", i32, i);
        value!("optional", Option<i32>, Some(i));
        value!("uint", u32, i as u32);
        value!("long", i64, i as i64);
        value!("ulong", u64, i as u64);
        value!("bool", bool, i != 0);
    }
    value!("optional", Option<i32>, None);
    value!("bytes", Option<Vec<u8>>, None);
    for n in 0..128 {
        value!(
            "bytes",
            Option<Vec<u8>>,
            Some((0..n).map(|i| 255 - i).collect())
        );
    }
    for d in [
        f64::MIN,
        -1e20,
        -1.25,
        -0.0,
        0.0,
        f64::from_bits(1),
        1.1,
        1e-5,
        1e30,
        f64::MAX,
        -f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
    ] {
        value!("double", f64, d);
        value!("float", f32, d as f32);
    }
    for b in [
        None,
        Some(&[255][..]),
        Some(&[34, 255, 34]),
        Some(&[0, 1]),
        Some(&[0xEF, 0xBB, 0xBF, 49]),
    ] {
        load_all(b)?;
    }
    for s in [
        "",
        " ",
        "\t \n",
        "null",
        "true",
        "false",
        "0",
        "-0",
        "1",
        "1.5",
        "3e2",
        "-2147483648",
        "2147483648",
        "1 2",
        "[]",
        "{}",
        "\"\"",
        "\"=\"",
        "\"AA==\"",
        "\"A A==\"",
        "\"\\uD800\"",
        "\"\\uD83D\\uDC1D\"",
        "\"Я\"",
        "\"ab\\n\"",
        "\"\\x00\"",
        "\"1\"",
        "\"1\"x",
        "<string />",
        "<string>élan</string>",
        "<string>&#32;</string>",
        "<string> <![CDATA[ ]]></string>",
        "<string>&#xD;</string>",
        "<string> <!--! -->a</string>",
        "<string>1</string>",
        "<string xml:space=\"preserve\">  </string>",
        "<string xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:nil=\"true\" />",
        "<int> +41 </int>",
        "<int>-0</int>",
        "<int/>",
        "<int>1.5</int>",
        "<boolean>1</boolean>",
        "<base64Binary>AA==</base64Binary>",
        "<base64Binary />",
        "<x/>",
        "<not-closed>",
    ] {
        load_all(Some(s.as_bytes()))?;
    }
    let tokens = [
        "",
        " ",
        "  ",
        "\t",
        "\n",
        "\r",
        "\r\n",
        "x",
        "🌱",
        "&#32;",
        "&#x20;",
        "&#9;",
        "&#x9;",
        "&#10;",
        "&#xA;",
        "&#13;",
        "&#xD;",
        "&#97;",
        "&#x61;",
        "&amp;",
        "<![CDATA[]]>",
        "<![CDATA[ ]]>",
        "<![CDATA[y]]>",
        "<!--note-->",
        "<?p t?>",
        "<t/>",
    ];
    for preserve in [false, true] {
        let prefix = if preserve {
            "<string xml:space=\"preserve\">"
        } else {
            "<string>"
        };
        for (i, a) in tokens.iter().enumerate() {
            for (j, b) in tokens.iter().enumerate() {
                for (k, c) in ["", " ", "z", "<![CDATA[ ]]>"].iter().enumerate() {
                    let text = format!("{prefix}{a}{b}{c}</string>");
                    let x = DbXml::<Option<String>>::decode(text.as_bytes())?;
                    println!(
                        "xml-content {} {i} {j} {k} {}",
                        u8::from(preserve),
                        check(|| Ok(raw(x.get_net8()?)))
                    );
                }
            }
        }
    }
    for s in [
        None,
        Some(&[][..]),
        Some(&[0xd800]),
        Some(&[34, 0xd800, 34]),
        Some(&[34, 0xd800, 0xdc00, 34]),
        Some(&[34, 0xdfff, 34]),
    ] {
        println!(
            "json-direct {}",
            check(|| Ok(raw(Json::deserialize_mjson_net8::<Option<String>>(s)?)))
        );
    }
    Ok(())
}
