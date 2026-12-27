use dbreeze::{
    Result,
    data_types::{DateTime, DecimalBits, Guid},
    utils::{FieldError, biser::*},
};
use std::io::{BufWriter, Write};
mod json_samples;
use json_samples::{Group, settings, values};

const RAW: &[Option<&str>] = &[
    None,
    Some(""),
    Some(" "),
    Some(","),
    Some("]"),
    Some("}"),
    Some("null,true"),
    Some("nope,true"),
    Some("Null,true"),
    Some("1 2,true"),
    Some("t r u e,true"),
    Some("xyz,true"),
    Some("08,true"),
    Some("-0,true"),
    Some("+001,true"),
    Some("-1,true"),
    Some("2147483648,true"),
    Some("-9223372036854775809,true"),
    Some("18446744073709551616,true"),
    Some("0.1,true"),
    Some("-0.00,true"),
    Some("(1.5),true"),
    Some("1.5-,true"),
    Some("1e999,true"),
    Some("3e-999,true"),
    Some("NaN,true"),
    Some("Infinity,true"),
    Some("-Infinity,true"),
    Some("\"\",true"),
    Some("\"null\",true"),
    Some("\"🐝\",true"),
    Some("\"Zh==\",true"),
    Some("\"x\\"),
    Some("\"x\\n\",true"),
    Some("\"QQ==\",true"),
    Some("\"Zg==\",true"),
    Some("\"!\",true"),
    Some("\"01:02:03.4\",true"),
    Some("\"27\",true"),
    Some("\"00112233-4455-6677-8899-aabbccddeeff\",true"),
    Some("\"(00112233-4455-6677-8899-aabbccddeeff)\",true"),
    Some("\"\\/Date(0)\\/\",true"),
    Some("\"\\/Date(-10000)\\/\",true"),
    Some("\"bad\",true"),
    Some("79228162514264337593543950335.4,true"),
    Some("79228162514264337593543950335.5,true"),
    Some("5e-29,true"),
    Some("15e-29,true"),
    Some("25e-29,true"),
    Some("(123),true"),
    Some("1.,true"),
    Some(".5,true"),
];
fn extra(label: &str) -> &'static [&'static str] {
    match label {
        "DateTime" => &[
            "2024-02-29",
            "2023-02-29",
            "0001-01-01",
            "9999-12-31",
            "2024-01-01T12:34:56Z",
            "2024-01-01t12:34:56z",
            "2024-01-01T12:34",
            "2024-01-01 12:34:56",
            "2024-01-01T12:34:56.12345675Z",
            "2024-01-01T12:34:56.12345665Z",
            "2024-01-01T12:34:56.123456789Z",
            "2024-01-01T12:34:56.99999999Z",
            "2024-01-01T12:34:56+01:00",
            "2024-01-01T12:34:56.01-03:30",
            "2024-01-01T12:34:56+00:00",
            "2024-01-01T12:34:56+14:30",
            "2024-01-01T12:34:56-15:00",
            "2024-01-01T24:00:00",
            "2024-01-01T12:34:56Z ",
            " 2024-01-01T12:34:56 ",
            "02/29/2024",
            "2024/02/29",
            "01/02/2024 03:04:05",
            "12/31/9999 23:59:59",
            "2024-02-29T04:05:06.1Z",
            "2024-02-29T04:05:06.0000001Z",
            "not-a-date",
        ],
        "TimeSpan" => &[
            "0",
            "0:0",
            "1:2",
            "01:02",
            "1:2:3",
            "1:2:3.4",
            "01:02:03.1234567",
            "01:02:03.12345678",
            "1.02:03:04.05",
            "1:02:03:04.05",
            "1:02:03:04",
            "1:2:3:4",
            "1.2:3",
            "1.2:3:4",
            "24:00",
            "24:00:00",
            "24:00:00.1",
            "23:59:59",
            "1:60",
            "3:0:60",
            " -1:2:3 ",
            "01:02:.5",
            "0:0:0.00000001",
            "0:0:0.00000005",
            "0:0:0.99999999",
            "-0:0:0.1",
            "-10675199.02:48:05.4775808",
            "10675199.02:48:05.4775807",
            "10675199.02:48:05.4775808",
            "10675200",
            "2147483648",
            "-1",
            "12::34",
            "2:3.5",
            "+1",
            "1.5",
            "00:00:01.",
            "01:02:03 extra",
        ],
        "Guid" => &[
            "00112233445566778899aabbccddeeff",
            "{00112233445566778899aabbccddeeff}",
            "(00112233445566778899aabbccddeeff)",
            "{00112233-4455-6677-8899-aabbccddeeff}",
            " 00112233-4455-6677-8899-AABBCCDDEEFF ",
            "{0x00112233,0x4455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{ 0x1, 0x2 , 0x3 , {0x4,0x5,0x6,0x7,0x8,0x9,0xa,0xb} }",
            "{0x00112233,0x4455,0x6677,{0x888,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{0x100000000,0x4455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{0x1,0x14455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{0x0,0x0,0x0,{0x0,0x0,0x0,0x0,0x0,0x0,0x0,0x0}}",
        ],
        "Decimal" | "Double" | "Single" => &[
            "1.23456789012345678901234567895",
            "-0",
            "-000",
            "-0.0",
            "-5e-29",
            "-1e-99",
            "1e-2147483649",
            "2e30",
            "7.92281625142643375935439503354e28",
            "7.92281625142643375935439503355e28",
            "0.792281625142643375935439503355",
            "-0e-15",
            "+Infinity",
            "-Infinity",
            "(Infinity)",
            "Infinity-",
            "infinity",
            "-NaN",
            "+NaN",
            "(NaN)",
            "(1.0)",
            "1.5+",
            "¤15.00",
            "¤-32",
            "(-7.3)",
            "+1e+90",
            "1.2.3",
            "1e2+",
            "1-e3",
            "e2",
            "-",
            "-0.5",
            "+-1",
            "+.5",
            "1.e3",
            "1E-04",
            "0.00000000000000000000000000004",
            "0.00000000000000000000000000005",
            "0.00000000000000000000000000006",
            "1.23456789012345678901234567885",
        ],
        _ => &[],
    }
}
trait Bytes {
    fn bytes(self) -> Option<Vec<u8>>;
}
impl<T: Bytes> Bytes for Option<T> {
    fn bytes(self) -> Option<Vec<u8>> {
        self.and_then(Bytes::bytes)
    }
}
macro_rules! number{
    ($($t:ty),*)=>{$(
        impl Bytes for $t{
            fn bytes(self)->Option<Vec<u8>>{Some(self.to_le_bytes().to_vec())}
        }
    )*}
}
number!(i8, u8, i16, u16, i32, u32, i64, u64, f32, f64);
impl Bytes for bool {
    fn bytes(self) -> Option<Vec<u8>> {
        Some(vec![u8::from(self)])
    }
}
impl Bytes for DateTime {
    fn bytes(self) -> Option<Vec<u8>> {
        self.0.bytes()
    }
}
impl Bytes for TimeSpan {
    fn bytes(self) -> Option<Vec<u8>> {
        self.0.bytes()
    }
}
impl Bytes for Utf16Unit {
    fn bytes(self) -> Option<Vec<u8>> {
        self.0.bytes()
    }
}
impl Bytes for Guid {
    fn bytes(self) -> Option<Vec<u8>> {
        Some(self.0.to_vec())
    }
}
impl Bytes for Utf16String {
    fn bytes(self) -> Option<Vec<u8>> {
        Some(self.0.into_iter().flat_map(u16::to_le_bytes).collect())
    }
}
impl Bytes for DecimalBits {
    fn bytes(self) -> Option<Vec<u8>> {
        Some(self.0.into_iter().flat_map(u32::to_le_bytes).collect())
    }
}
impl Bytes for Vec<u8> {
    fn bytes(self) -> Option<Vec<u8>> {
        Some(self)
    }
}
fn read<T: Bytes>(
    group: &mut Group,
    mut d: Net8JsonDecoder<'_>,
    get: impl FnOnce(&mut Net8JsonDecoder<'_>) -> Result<T>,
) {
    let result = get(&mut d).map(Bytes::bytes);
    let status = match &result {
        Ok(None) => 0,
        Ok(Some(_)) => 1,
        Err(e) => match FieldError::from_io(e) {
            Some(FieldError::NullReference) => 2,
            Some(FieldError::IndexOutOfRange) => 3,
            Some(FieldError::Format) => 4,
            Some(FieldError::Overflow) => 5,
            Some(FieldError::ArgumentOutOfRange) => 6,
            Some(FieldError::Argument) => 7,
            Some(FieldError::InvalidCast) => 8,
            _ => panic!("{e:?}"),
        },
    };
    let next = match d.get::<bool>() {
        Ok(value) => u8::from(value),
        Err(e) if FieldError::from_io(&e) == Some(FieldError::NullReference) => 2,
        Err(e) => panic!("{e:?}"),
    };
    let mut record = vec![status, next];
    if let Ok(Some(value)) = result {
        record.extend(value);
    }
    group.record(&record);
}
fn probe<T: JsonEncode + Net8JsonDecode + Bytes>(
    out: &mut impl Write,
    label: &str,
    data: impl Fn(usize, u64) -> T,
) -> Result<()> {
    let mut group = Group::default();
    for &entry in RAW {
        read(&mut group, Net8JsonDecoder::new(entry), |d| d.get::<T>());
    }
    let kind = label.split('-').next().unwrap();
    for &value in extra(kind) {
        let s = if matches!(kind, "DateTime" | "Guid" | "TimeSpan") {
            format!("\"{value}\",true")
        } else {
            format!("{value},true")
        };
        read(
            &mut group,
            Net8JsonDecoder::with_settings(Some(&s), settings(1)),
            |d| d.get::<T>(),
        );
    }
    for (i, n) in values().enumerate() {
        let s = settings(i);
        s.set(JsonSettings {
            json_string_format: JsonStringStyle::Default,
            ..s.get()
        });
        let mut w = Net8JsonEncoder::with_settings(s.clone());
        let mut units = w.push(data(i, n))?.get_json_utf16();
        units.pop();
        units.extend(",true".encode_utf16());
        read(
            &mut group,
            Net8JsonDecoder::with_utf16_settings(Some(&units[1..]), s),
            |d| d.get::<T>(),
        );
    }
    group.flush(out, label)
}
fn dictionary_keys(group: &mut Group) {
    fn keys<T: Bytes + Net8JsonKey>(group: &mut Group, names: &[String]) {
        for key in names {
            let text = format!("{{\"{key}\":true}},false");
            read(group, Net8JsonDecoder::new(Some(&text)), |d| {
                let mut result = None;
                let n = d.get_dictionary_net8(false, |key: T, d| {
                    assert!(d.get::<bool>()?);
                    result = Some(key);
                    Ok(())
                })?;
                assert_eq!(n, 1);
                Ok(result)
            });
        }
    }
    let mut cases = vec![
        "",
        " ",
        "🌍",
        "Ж",
        "ß",
        "я",
        "A",
        "true",
        "false",
        "FALSE",
        " True ",
        "tRuE",
        "1",
        "0",
        "-0",
        "+0",
        "-1",
        "1 2",
        "01",
        " 01",
        "\t2\n",
        "+ 1",
        "1-",
        "1 +",
        "-",
        "--2",
        "-0.00",
        "0.1",
        ".5",
        "-.5",
        "1.",
        "1.5e+03",
        "1e-1",
        "1e999",
        "-1e999",
        "1,5",
        "1,0,2",
        "1,,2",
        "1,",
        "1,.2",
        "1,23.4",
        "1.2,3",
        ",1",
        "2.3.4",
        "1e1,2",
        "123,000.01-",
        "123  -",
        "(13)",
        "¤2",
        "NaN",
        "-NaN",
        "INF",
        "Infinity",
        "+Infinity",
        "-Infinity",
        "infinity",
        "9223372036854775808",
        "18446744073709551616",
        "-9223372036854775809",
        "79228162514264337593543950335.5",
        "-79228162514264337593543950336",
        "0.00000000000000000000000000005",
        "1.23456789012345678901234567895",
        "1\0",
        "\0",
        "\0true\0",
        " true\0",
        "1\0 ",
        " 123 ",
        "null",
        "01:02:03.4",
        "00112233-4455-6677-8899-aabbccddeeff",
        "0001-01-01",
        "2024-02-29",
        "2023-02-29",
        "2024-01-02T03:04:05.0070000Z",
        "12/31/1999",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let dates = [
        "",
        " ",
        "0001-01-01",
        "2024-02-29",
        "2023-02-29",
        "2024-01-02T03:04:05.0070000Z",
        "12/31/1999",
        "2024-01-01T00:00:00+02:00",
        "2024/03/04",
        "2050-06-07T08:09",
        "9999-12-31",
        "0000-01-01",
        "2024-12-32",
        "bad",
    ]
    .map(str::to_owned);
    for n in values() {
        cases.push((n as i64).to_string());
        cases.push(n.to_string());
    }
    keys::<bool>(group, &cases);
    keys::<u8>(group, &cases);
    keys::<i8>(group, &cases);
    keys::<i16>(group, &cases);
    keys::<i32>(group, &cases);
    keys::<i64>(group, &cases);
    keys::<u16>(group, &cases);
    keys::<u32>(group, &cases);
    keys::<u64>(group, &cases);
    keys::<f32>(group, &cases);
    keys::<f64>(group, &cases);
    keys::<DecimalBits>(group, &cases);
    keys::<Utf16Unit>(group, &cases);
    keys::<Utf16String>(group, &cases);
    keys::<Guid>(group, &cases);
    keys::<TimeSpan>(group, &cases);
    keys::<Vec<u8>>(group, &cases);
    keys::<Option<i32>>(group, &cases);
    keys::<DateTime>(group, &dates);
}
fn calendar(args: &[String]) -> Result<()> {
    let today = DateTime(args[1].parse().unwrap());
    let min = args[2].parse().unwrap();
    let max = args[3].parse().unwrap();
    for (index, line) in std::io::stdin().lines().enumerate() {
        let text = format!("\"{}\",true", line?);
        let nullable = index % 2 == 1;
        let mut d =
            Net8JsonDecoder::with_settings(Some(&text), settings(if nullable { 3 } else { 1 }));
        d.set_date_context(Some(today), min, max)?;
        let value = if nullable {
            d.get::<Option<DateTime>>().map(Option::unwrap)
        } else {
            d.get::<DateTime>()
        };
        let result = match value {
            Ok(date) => format!("{:016X}", date.0.swap_bytes()),
            Err(e) if FieldError::from_io(&e) == Some(FieldError::Format) => String::from("format"),
            Err(e) => return Err(e),
        };
        println!("{result}\t{}", u8::from(d.get::<bool>()?));
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "calendar") {
        return calendar(&args);
    }
    let out = &mut BufWriter::new(std::io::stdout().lock());
    probe::<bool>(out, "Boolean", |_, n| n & 1 != 0)?;
    probe::<Option<bool>>(out, "Boolean-nullable", |i, n| {
        (i % 5 != 1).then_some(n & 1 != 0)
    })?;
    probe::<u8>(out, "Byte", |_, n| n as u8)?;
    probe::<Option<u8>>(out, "Byte-nullable", |i, n| (i % 5 != 1).then_some(n as u8))?;
    probe::<Utf16Unit>(out, "Char", |_, n| Utf16Unit(n as u16))?;
    probe::<Option<Utf16Unit>>(out, "Char-nullable", |i, n| {
        (i % 5 != 1).then_some(Utf16Unit(n as u16))
    })?;
    probe::<DateTime>(out, "DateTime", |_, n| DateTime(n % 3155378976000000000))?;
    probe::<Option<DateTime>>(out, "DateTime-nullable", |i, n| {
        (i % 5 != 1).then_some(DateTime(n % 3155378976000000000))
    })?;
    probe::<DecimalBits>(out, "Decimal", |_, n| {
        DecimalBits([
            n as u32,
            (n >> 32) as u32,
            !n as u32,
            (((n & 1) << 31) | ((n % 29) << 16)) as u32,
        ])
    })?;
    probe::<Option<DecimalBits>>(out, "Decimal-nullable", |i, n| {
        (i % 5 != 1).then_some(DecimalBits([
            n as u32,
            (n >> 32) as u32,
            !n as u32,
            (((n & 1) << 31) | ((n % 29) << 16)) as u32,
        ]))
    })?;
    probe::<f64>(out, "Double", |_, n| f64::from_bits(n))?;
    probe::<Option<f64>>(out, "Double-nullable", |i, n| {
        (i % 5 != 1).then_some(f64::from_bits(n))
    })?;
    probe::<Guid>(out, "Guid", |_, n| {
        Guid(
            [n.to_le_bytes(), (!n).to_le_bytes()]
                .concat()
                .try_into()
                .unwrap(),
        )
    })?;
    probe::<Option<Guid>>(out, "Guid-nullable", |i, n| {
        (i % 5 != 1).then_some(Guid(
            [n.to_le_bytes(), (!n).to_le_bytes()]
                .concat()
                .try_into()
                .unwrap(),
        ))
    })?;
    probe::<i16>(out, "Int16", |_, n| n as i16)?;
    probe::<Option<i16>>(out, "Int16-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i16)
    })?;
    probe::<i32>(out, "Int32", |_, n| n as i32)?;
    probe::<Option<i32>>(out, "Int32-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i32)
    })?;
    probe::<i64>(out, "Int64", |_, n| n as i64)?;
    probe::<Option<i64>>(out, "Int64-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i64)
    })?;
    probe::<i8>(out, "SByte", |_, n| n as i8)?;
    probe::<Option<i8>>(out, "SByte-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i8)
    })?;
    probe::<f32>(out, "Single", |_, n| f32::from_bits(n as u32))?;
    probe::<Option<f32>>(out, "Single-nullable", |i, n| {
        (i % 5 != 1).then_some(f32::from_bits(n as u32))
    })?;
    probe::<u16>(out, "UInt16", |_, n| n as u16)?;
    probe::<Option<u16>>(out, "UInt16-nullable", |i, n| {
        (i % 5 != 1).then_some(n as u16)
    })?;
    probe::<u32>(out, "UInt32", |_, n| n as u32)?;
    probe::<Option<u32>>(out, "UInt32-nullable", |i, n| {
        (i % 5 != 1).then_some(n as u32)
    })?;
    probe::<u64>(out, "UInt64", |_, n| n)?;
    probe::<Option<u64>>(out, "UInt64-nullable", |i, n| (i % 5 != 1).then_some(n))?;
    probe::<TimeSpan>(out, "TimeSpan", |_, n| TimeSpan(n as i64))?;
    probe::<Option<Utf16String>>(out, "String", |i, n| {
        (i % 5 != 1).then(|| {
            Utf16String(if i % 5 == 2 {
                Vec::new()
            } else {
                vec![
                    n as u16,
                    (n >> 16) as u16,
                    (n >> 32) as u16,
                    (n >> 48) as u16,
                ]
            })
        })
    })?;
    probe::<Option<Vec<u8>>>(out, "ByteArray", |i, n| {
        (i % 5 != 1).then(|| n.to_le_bytes()[..i % 9].to_vec())
    })?;
    let mut group = Group::default();
    for name in ["constructor", "check-null", "skip-value"] {
        let get = |d: &mut Net8JsonDecoder<'_>| -> Result<Option<Vec<u8>>> {
            match name {
                "constructor" => Ok(d.get::<Option<Utf16String>>()?.bytes()),
                "check-null" => Ok(d.check_null().bytes()),
                _ => {
                    d.skip_value();
                    Ok(true.bytes())
                }
            }
        };
        for &entry in RAW {
            read(&mut group, Net8JsonDecoder::new(entry), get);
        }
        for (i, n) in values().enumerate() {
            let mut w = Net8JsonEncoder::new();
            let text = Utf16String(vec![
                n as u16,
                (n >> 16) as u16,
                (n >> 32) as u16,
                (n >> 48) as u16,
            ]);
            let mut units = Vec::new();
            match i % 7 {
                0 | 4 => {
                    let value = w.push(text)?.get_json_utf16();
                    if i % 7 == 4 {
                        units.extend("[1,2,".encode_utf16());
                    }
                    units.extend(&value[1..value.len() - 1]);
                    if i % 7 == 4 {
                        units.push(93);
                    }
                }
                1 => units.extend("null".encode_utf16()),
                2 => units.extend("nope".encode_utf16()),
                3 => units = w.add("x", text)?.get_json_utf16(),
                5 => units.extend(r#"["]",false]"#.encode_utf16()),
                _ => units.extend("123".encode_utf16()),
            }
            units.extend(",true".encode_utf16());
            read(&mut group, Net8JsonDecoder::from_utf16(Some(&units)), get);
        }
        group.flush(out, name)?;
    }
    for list in [true, false] {
        for (i, n) in values().enumerate() {
            let mut w = Net8JsonEncoder::new();
            let size = i % 12;
            let number = |k: usize| (n as i32).wrapping_add(k as i32);
            let mut text = if list {
                w.add_list(None, Some(0..size), |w, k| {
                    w.push(number(k))?;
                    Ok(())
                })?;
                let s = w.get_json();
                s[1..s.len() - 1].to_owned()
            } else {
                for k in 0..size {
                    w.add(&format!("x{k}"), number(k))?;
                }
                w.get_json()
            };
            let check = i % 3 == 0;
            if check && i % 2 == 0 {
                text = "null".to_owned();
            }
            text.push_str(",true");
            read(&mut group, Net8JsonDecoder::new(Some(&text)), |d| {
                let mut data = Vec::new();
                if list {
                    d.get_list(check, |index, d| {
                        data.push(index as u8);
                        if size > 0 {
                            data.extend(d.get::<i32>()?.to_le_bytes());
                        }
                        Ok(())
                    })?;
                } else {
                    d.get_dictionary_utf16(check, |key, d| {
                        data.extend(key.0.into_iter().flat_map(u16::to_le_bytes));
                        if size > 0 {
                            data.extend(d.get::<i32>()?.to_le_bytes());
                        }
                        Ok(())
                    })?;
                }
                Ok(data)
            });
        }
        group.flush(out, if list { "list" } else { "dictionary" })?;
    }
    dictionary_keys(&mut group);
    group.flush(out, "dictionary-keys")?;
    let mut duration = |s: String| {
        let text = format!("\"{s}\",true");
        read(&mut group, Net8JsonDecoder::new(Some(&text)), |d| {
            d.get::<TimeSpan>()
        });
    };
    for prefix in ["", "-", "  ", "+", "- ", " .", "a"] {
        for len in [
            "0",
            "1",
            "12",
            "23",
            "24",
            "25",
            "59",
            "60",
            "10675199",
            "10675200",
            "2147483648",
            "0000000",
            "00123456",
            "268435456",
            "999999999",
            "1000000000",
            "1999999999",
            "2000000000",
            "2147483647",
            "0002147483648",
            "268435455",
            "268435454",
            "134217728",
            "134217727",
            "214748364",
            "214748365",
        ] {
            for suffix in [
                "",
                ":00",
                ":23:59",
                ":59:59",
                ":60",
                ":0:0.1",
                ":00:00:00",
                ":23:59:59.9999999",
                ":02:48:05.4775808",
                ".00:00:00",
                ".23:59:59.1",
                ".24:00:00",
                ".01:02",
                ".00:00:.5",
                ":4:.3",
                ":..0",
                "::",
                "::00",
                " 00:01:02",
                ": 5",
                " .4:5:6",
                ":2:3:4:5",
                ":1:1,42",
                ":0:1.",
                "d",
                ".5",
                ":21:30.3",
                ":00:00:.5",
                ":1:1:1:1:1",
                ":00:00:00:00:2147483648",
                ":1:1:1:1:1:2147483648",
                ":0:",
                "::0:0",
                ":1.1:1",
                ":1:1:1.12345678",
                ":01:02.03:04",
                ":5:7:8.00000005",
                ":00:05.00000015",
                ":00:05.00000025",
                ".02:48:05.4775808",
                ".02:48:05.4775809",
                ":23:59:59.99999995",
                ":12:14:0.11567890",
                ":.",
                ":1:.0987654321",
                "-.",
                "  ",
                ":1:1:1:1:1.2147483648",
                ":1:.0000001",
                ":00:00:00.",
                ".0:0:.5",
                ":1:1:1:1:",
                ".:1",
                ":4:5:00000000000000000000000",
                ":1.1:1.1",
            ] {
                duration(format!("{prefix}{len}{suffix}"));
            }
        }
    }
    for start in [
        "0:0:0.",
        "1:23:59:59.",
        "-00:00:00.",
        "1.02:03:04.",
        "1.02:03:.",
        "-0:0:.",
        "23:59:59.",
        "00:00:00,",
        "00:00:00:",
    ] {
        for fraction in [
            "",
            "0",
            "1",
            "1234",
            "1234567",
            "00000001",
            "00000005",
            "9999999",
            "99999999",
            "12345678",
            "000000015",
            "000000001",
            "000000099",
            "000001234567",
            "0000000000000000001",
            "010000000",
            "10000000",
            "2147483647",
            "2147483648",
            "987654321012345678901",
            "00000025",
            "00000035",
            "09999999",
            "099999999",
            "0999999999",
            "09999999999",
            "000999999999",
            "000000000999999999",
            "00123456789",
            "0000000002147483647",
            "02147483647",
            "000000009999999999",
            "1000000000",
            "000000000000000000000000000000000000000000001",
            "0100000005",
            "00001234565",
            "0000001500",
            "0000001505",
            "00000005 ",
            "0000000 5",
            "100000000",
            "05000000",
            "000000005",
            "0000000015",
            "001000000000",
            "001111111111",
            "0000000000000000123456789023",
            "02147483648",
            "0268435455",
            "0268435456",
            "0134217727",
            "0134217728",
            "0214748364",
            "0214748365",
            "0250000000",
            "00134217728",
        ] {
            duration(format!("{start}{fraction}"));
        }
    }
    group.flush(out, "duration")?;
    for nullable in [false, true] {
        let mut date_read = |style: usize, text: &str| {
            let text = format!("{text},true");
            let d = Net8JsonDecoder::with_settings(Some(&text), settings(style));
            if nullable {
                read(&mut group, d, |d| d.get::<Option<DateTime>>());
            } else {
                read(&mut group, d, |d| d.get::<DateTime>());
            }
        };
        for text in ["", "null", "nope"] {
            for style in 0..4 {
                date_read(style, text);
            }
        }
        for number in [
            "",
            " ",
            "+",
            "-",
            "-0",
            "-00000000",
            "-1",
            "1",
            "+1",
            "+00",
            " -00001 ",
            " 1 ",
            "+ 1",
            " 1 0",
            "1 0 ",
            "123-",
            "1.1",
            "1e4",
            "000010000",
            "0000000000000000000000000000000000000",
            "00123456789",
            "9999",
            "10000",
            "10001",
            "9223372036854775808",
            "18446744073709551615",
            "18446744073709551616",
            "-18446744073709551616",
            "2534023007999999999",
            "2534023008000000000",
            "2534023007999990000",
            "2534023007999989999",
            "2534023008000000001",
            "2534023008000009999",
            "2534023008000010000",
            "18446744073709551616d",
            "-a",
            "null",
            "true",
            "nope",
            "１",
            " 1 ",
        ] {
            date_read(2, number);
            for wrapper in [
                "/Date(#)/",
                "abcdef#xy",
                "10#",
                "x#x",
                "123456#  ",
                "/Date(#-0400)/",
                "123456#00",
                "01234🐝#xx",
            ] {
                date_read(0, &format!("\"{}\"", wrapper.replace('#', number)));
            }
        }
        for date in [
            "2024-02-29",
            "2023-02-29",
            "12/31/1999",
            "12/31/49",
            "12/31/50",
            "12/31/00",
            "2024/01/02",
            "2024.3.4",
            "2024 05 06",
            "2024-2-9",
            "2024-02-9",
            "1/1/2001",
            "2001/1/3",
            "2001-13-01",
            "0000-01-01",
            "0001-01-03",
            "9999-12-29",
            "2024-01",
            "02/2024",
            "2024/2",
            "Feb 29 2024",
            "12 JAN 2001",
            "February 1, 2024",
            "Thu, 29 Feb 2024",
            "Fri, 29 Feb 2024",
            "2024 Feb 29",
            "20240131",
            "0001-12-01",
            " 2024-02-09 ",
        ] {
            for suffix in [
                "",
                "Z",
                " z",
                " +01:00",
                " UTC",
                "T12:34:56Z",
                "T12:34",
                "T12:34:56.91234565-03:30",
                "T12:34:56.00123456789Z",
                "T12:34:56.76543214999Z",
                "T12:34:56.999999999999Z",
                "T12:34:56,7Z",
                "T12:34:56.Z",
                "T12:34:56.1234567899876543210",
                "T12:34:56+01",
                "T12:34+0130",
                "T12:34+1",
                "T12:34:56+13:59",
                "T12:34-14:00",
                "T12:34+14:01",
                "T12:34-00:60",
                "T12:34.5Z",
                "T24:00:00",
                "T1:2:3",
                "T00:00:00Z",
                "T23:59:59.99999995Z",
                "T12:34:56+00:00",
                " 1:2",
                " 01:02",
                " 1:2:03",
                " 1:2:3.789",
                " 1:02 AM",
                " 12:31 am",
                " 12:31 pm",
                " 1:30 PM",
                " 13:30 PM",
                " 12 PM",
                " 2:30:45 PM",
                " 21:00:00 GMT",
                " 4:3:2 -0300",
                " 12:34:56+0130",
                " 12:34:56 +1",
                " 12:34:56.123456789",
                " 12:34:56,123",
                " 24:00",
                " 00:01",
                " 23:59:60",
                " 12:60:00",
                " 13:00 Z",
                "T",
                "T00:00:00Z ",
                "T00:00:00Z x",
            ] {
                let text = format!("\"{date}{suffix}\"");
                date_read(1, &text);
                date_read(3, &text);
            }
        }
        group.flush(out, if nullable { "dates-nullable" } else { "dates" })?;
    }
    out.flush()
}
