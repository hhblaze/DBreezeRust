use dbreeze::{
    Result,
    data_types::{DateTime, Decimal, Guid},
    utils::biser::*,
};
use std::{collections::HashSet, fs, path::Path};

const ID: Guid = Guid(0x33221100554477668899aabbccddeeff_u128.to_be_bytes());
const STAMP: DateTime = DateTime(638500000001230000);
const SPAN: TimeSpan = TimeSpan(-937840005006);
const TEXT: &str = "Москва\t水\n\"α\"\\x🚀";
struct Example;
impl JsonEncode for Example {
    fn write_json(&self, out: JsonValue<'_>) -> Result<()> {
        out.object(|e| {
            e.add("id", 42)?.add("name", "子")?;
            Ok(())
        })
    }
}
impl JsonDecode for Example {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        let mut id = None;
        let mut name = None;
        assert_eq!(
            d.get_dictionary::<String>(false, |k, d| {
                match k.as_str() {
                    "id" => id = Some(d.get::<i32>()?),
                    "name" => name = Some(d.get::<String>()?),
                    _ => panic!("unexpected field {k}"),
                }
                Ok(())
            })?,
            2
        );
        assert_eq!(id, Some(42));
        assert_eq!(name.as_deref(), Some("子"));
        Ok(Example)
    }
}
fn encode(settings: JsonSettings) -> Result<JsonEncoder> {
    let mut e = JsonEncoder::with_settings(settings);
    macro_rules! field {
        ($label:literal,$ty:ty,$v:expr) => {
            e.add($label, $v)?
                .add(concat!($label, "?"), Some($v))?
                .add("omit", None::<$ty>)?;
        };
    }
    field!("SByte", i8, i8::MIN);
    field!("Byte", u8, u8::MAX);
    field!("Short", i16, i16::MIN);
    field!("UShort", u16, u16::MAX);
    field!("Int", i32, i32::MIN);
    field!("UInt", u32, u32::MAX);
    field!("Long", i64, i64::MIN);
    field!("ULong", u64, u64::MAX);
    field!("Bool", bool, false);
    field!("Char", char, '界');
    field!("Float", f32, 1.25e-6f32);
    field!("Double", f64, -1.25e108f64);
    field!(
        "Decimal",
        Decimal,
        Decimal {
            coefficient: -123450,
            scale: 3
        }
    );
    field!("Guid", Guid, ID);
    field!("DateTime", DateTime, STAMP);
    e.add("min", DateTime(0))?
        .add("omit", None::<String>)?
        .add("omit", None::<Vec<u8>>)?;
    e.add("name\"\\key", TEXT)?
        .add("empty", "")?
        .add("span", SPAN)?
        .add(
            "max",
            Decimal {
                coefficient: (1i128 << 96) - 1,
                scale: 0,
            },
        )?
        .add("bytes", [0u8, 128, 255, 1])?
        .add("emptyBytes", Vec::<u8>::new())?
        .add("skip", Example)?
        .add("child", Example)?;
    e.add_list("list", [Some(1i32), None, Some(-3)])?;
    e.add_dictionary("map", [(3, Some("first")), (-1, None)])?;
    e.add_object("nested", |e| {
        e.add_list("empty", [] as [i32; 0])?.add("child", Example)?;
        e.add_array("v", |e| {
            e.push(true)?.push(None::<String>)?.push(" ")?;
            Ok(())
        })?;
        Ok(())
    })?;
    e.add_array("tail", |e| {
        e.push(None::<Vec<u8>>)?
            .push([1u8, 2])?
            .push(SPAN)?
            .push_object(|_| Ok(()))?
            .push(None::<Example>)?;
        Ok(())
    })?;
    Ok(e)
}
fn verify(json: &str, settings: JsonSettings) -> Result<()> {
    let mut d = JsonDecoder::with_settings(json, settings);
    let mut seen = HashSet::new();
    let count = d.get_dictionary::<String>(false, |key, d| {
        assert!(seen.insert(key.clone()));
        match key.as_str() {
            "SByte" => assert_eq!(d.get::<i8>()?, i8::MIN),
            "SByte?" => assert_eq!(d.get::<Option<i8>>()?, Some(i8::MIN)),
            "Byte" => assert_eq!(d.get::<u8>()?, u8::MAX),
            "Byte?" => assert_eq!(d.get::<Option<u8>>()?, Some(u8::MAX)),
            "Short" => assert_eq!(d.get::<i16>()?, i16::MIN),
            "Short?" => assert_eq!(d.get::<Option<i16>>()?, Some(i16::MIN)),
            "UShort" => assert_eq!(d.get::<u16>()?, u16::MAX),
            "UShort?" => assert_eq!(d.get::<Option<u16>>()?, Some(u16::MAX)),
            "Int" => assert_eq!(d.get::<i32>()?, i32::MIN),
            "Int?" => assert_eq!(d.get::<Option<i32>>()?, Some(i32::MIN)),
            "UInt" => assert_eq!(d.get::<u32>()?, u32::MAX),
            "UInt?" => assert_eq!(d.get::<Option<u32>>()?, Some(u32::MAX)),
            "Long" => assert_eq!(d.get::<i64>()?, i64::MIN),
            "Long?" => assert_eq!(d.get::<Option<i64>>()?, Some(i64::MIN)),
            "ULong" => assert_eq!(d.get::<u64>()?, u64::MAX),
            "ULong?" => assert_eq!(d.get::<Option<u64>>()?, Some(u64::MAX)),
            "Bool" => assert_eq!(d.get::<bool>()?, false),
            "Bool?" => assert_eq!(d.get::<Option<bool>>()?, Some(false)),
            "Char" => assert_eq!(d.get::<char>()?, '界'),
            "Char?" => assert_eq!(d.get::<Option<char>>()?, Some('界')),
            "Float" => assert_eq!(d.get::<f32>()?, 1.25e-6f32),
            "Float?" => assert_eq!(d.get::<Option<f32>>()?, Some(1.25e-6f32)),
            "Double" => assert_eq!(d.get::<f64>()?, -1.25e108f64),
            "Double?" => assert_eq!(d.get::<Option<f64>>()?, Some(-1.25e108f64)),
            "Decimal" => assert_eq!(
                d.get::<Decimal>()?,
                Decimal {
                    coefficient: -123450,
                    scale: 3
                }
            ),
            "Decimal?" => assert_eq!(
                d.get::<Option<Decimal>>()?,
                Some(Decimal {
                    coefficient: -123450,
                    scale: 3
                })
            ),
            "Guid" => assert_eq!(d.get::<Guid>()?, ID),
            "Guid?" => assert_eq!(d.get::<Option<Guid>>()?, Some(ID)),
            "DateTime" => assert_eq!(d.get::<DateTime>()?, STAMP),
            "DateTime?" => assert_eq!(d.get::<Option<DateTime>>()?, Some(STAMP)),
            "name\"\\key" => assert_eq!(d.get::<String>()?, TEXT),
            "empty" => assert_eq!(d.get::<String>()?, ""),
            "span" => assert_eq!(d.get::<TimeSpan>()?, SPAN),
            "max" => assert_eq!(
                d.get::<Decimal>()?,
                Decimal {
                    coefficient: (1i128 << 96) - 1,
                    scale: 0
                }
            ),
            "bytes" => assert_eq!(d.get::<Vec<u8>>()?, [0, 128, 255, 1]),
            "emptyBytes" => assert!(d.get::<Vec<u8>>()?.is_empty()),
            "skip" => d.skip_value()?,
            "child" => {
                d.get::<Example>()?;
            }
            "list" => {
                assert_eq!(
                    d.get_list(false, |i, d| {
                        assert_eq!(d.get::<Option<i32>>()?, [Some(1), None, Some(-3)][i]);
                        Ok(())
                    })?,
                    3
                );
            }
            "map" => {
                assert_eq!(
                    d.get_dictionary::<i32>(false, |k, d| {
                        let s = d.get::<Option<String>>()?;
                        assert!(matches!((k, s.as_deref()), (3, Some("first")) | (-1, None)));
                        Ok(())
                    })?,
                    2
                );
            }
            "nested" => {
                assert_eq!(
                    d.get_dictionary::<String>(false, |k, d| {
                        match k.as_str() {
                            "empty" => assert_eq!(d.get_list(false, |_, _| panic!())?, 0),
                            "child" => {
                                d.get::<Example>()?;
                            }
                            "v" => assert_eq!(
                                d.get_list(false, |i, d| {
                                    match i {
                                        0 => assert!(d.get::<bool>()?),
                                        1 => assert!(d.check_null()),
                                        2 => assert_eq!(d.get::<String>()?, " "),
                                        _ => panic!(),
                                    }
                                    Ok(())
                                })?,
                                3
                            ),
                            _ => panic!("unexpected field {k}"),
                        }
                        Ok(())
                    })?,
                    3
                );
            }
            "tail" => assert_eq!(
                d.get_list(false, |i, d| {
                    match i {
                        0 => assert_eq!(d.get::<Option<Vec<u8>>>()?, None),
                        1 => assert_eq!(d.get::<Vec<u8>>()?, [1, 2]),
                        2 => assert_eq!(d.get::<TimeSpan>()?, SPAN),
                        3 => assert_eq!(d.get_dictionary::<String>(false, |_, _| panic!())?, 0),
                        4 => assert!(d.check_null()),
                        _ => panic!(),
                    }
                    Ok(())
                })?,
                5
            ),
            _ => panic!("unexpected field {key}"),
        }
        Ok(())
    })?;
    assert_eq!(count, 42);
    d.finish()
}
fn numbers(path: &Path) -> Result<()> {
    use std::io::{BufRead, BufReader, BufWriter, Write};
    let mut input = BufReader::new(fs::File::open(path.join("net/numbers.jsonl"))?);
    let mut output = BufWriter::new(fs::File::create(path.join("rust/numbers.jsonl"))?);
    let mut buffer = String::new();
    let mut counts = [0usize; 2];
    let mut state = 17u64;
    for _ in 0..100_000 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        macro_rules! verify_number {
            ($t:ty,$bits:expr,$index:expr) => {{
                let bits = $bits;
                let v = <$t>::from_bits(bits);
                if v.is_finite() {
                    buffer.clear();
                    assert!(input.read_line(&mut buffer)? > 0);
                    let mut d = JsonDecoder::new(&buffer);
                    let n = d.get_dictionary::<String>(false, |key, d| {
                        assert_eq!(key, "x");
                        assert_eq!(d.get::<$t>()?.to_bits(), bits);
                        Ok(())
                    })?;
                    assert_eq!(n, 1);
                    d.finish()?;
                    let mut e = JsonEncoder::new();
                    e.add("x", v)?;
                    let line = e.finish();
                    assert_eq!(line, buffer.strip_suffix('\n').unwrap(), "bits {bits}");
                    writeln!(output, "{line}")?;
                    counts[$index] += 1;
                }
            }};
        }
        verify_number!(f32, (state >> 32) as u32, 0);
        verify_number!(f64, state, 1);
    }
    assert_eq!(counts, [99559, 99941]);
    assert!(input.fill_buf()?.is_empty());
    output.flush()?;
    println!("PASS Rust JSON floating-point bytes and bits {counts:?}");
    Ok(())
}
fn array_exchange(path: &Path, file: &str, settings: JsonSettings) -> Result<()> {
    let mut e = JsonEncoder::from_object(Example, settings)?;
    e.add_array("items", |e| {
        macro_rules! field {
            ($ty:ty,$v:expr) => {
                e.push($v)?.push(Some($v))?.push(None::<$ty>)?;
            };
        }
        field!(i8, i8::MIN);
        field!(u8, u8::MAX);
        field!(i16, i16::MIN);
        field!(u16, u16::MAX);
        field!(i32, i32::MIN);
        field!(u32, u32::MAX);
        field!(i64, i64::MIN);
        field!(u64, u64::MAX);
        field!(bool, false);
        field!(char, '界');
        field!(f32, 1.25e-6f32);
        field!(f64, -1.25e108f64);
        field!(
            Decimal,
            Decimal {
                coefficient: -123450,
                scale: 3
            }
        );
        field!(Guid, ID);
        field!(DateTime, STAMP);
        e.push_list([Some(1), None, Some(-3)])?
            .push_dictionary([(3, 11), (-9, 17)])?;
        Ok(())
    })?;
    let encoded = e.finish();
    let file = format!("items-{file}");
    let net = fs::read_to_string(path.join("net").join(&file))?;
    fs::write(path.join("rust").join(&file), &encoded)?;
    assert_eq!(encoded, net, "JSON array {file}");
    let mut d = JsonDecoder::with_settings(&net, settings);
    let mut fields = 0;
    assert_eq!(
        d.get_dictionary::<String>(false, |k, d| {
            fields += 1;
            match k.as_str() {
                "id" => assert_eq!(d.get::<i32>()?, 42),
                "name" => assert_eq!(d.get::<String>()?, "子"),
                "items" => assert_eq!(
                    d.get_list(false, |i, d| {
                        macro_rules! read {
                            ($ty:ty,$v:expr) => {
                                assert_eq!(d.get::<Option<$ty>>()?, (i % 3 != 2).then_some($v))
                            };
                        }
                        match i {
                            0..=2 => read!(i8, i8::MIN),
                            3..=5 => read!(u8, u8::MAX),
                            6..=8 => read!(i16, i16::MIN),
                            9..=11 => read!(u16, u16::MAX),
                            12..=14 => read!(i32, i32::MIN),
                            15..=17 => read!(u32, u32::MAX),
                            18..=20 => read!(i64, i64::MIN),
                            21..=23 => read!(u64, u64::MAX),
                            24..=26 => read!(bool, false),
                            27..=29 => read!(char, '界'),
                            30..=32 => read!(f32, 1.25e-6f32),
                            33..=35 => read!(f64, -1.25e108f64),
                            36..=38 => read!(
                                Decimal,
                                Decimal {
                                    coefficient: -123450,
                                    scale: 3
                                }
                            ),
                            39..=41 => read!(Guid, ID),
                            42..=44 => read!(DateTime, STAMP),
                            45 => assert_eq!(
                                d.get_list(false, |j, d| {
                                    assert_eq!(
                                        d.get::<Option<i32>>()?,
                                        [Some(1), None, Some(-3)][j]
                                    );
                                    Ok(())
                                })?,
                                3
                            ),
                            46 => assert_eq!(
                                d.get_dictionary::<i32>(false, |k, d| {
                                    assert!(matches!((k, d.get::<i32>()?), (3, 11) | (-9, 17)));
                                    Ok(())
                                })?,
                                2
                            ),
                            _ => panic!("extra JSON array item"),
                        }
                        Ok(())
                    })?,
                    47
                ),
                _ => panic!("unexpected {k}"),
            }
            Ok(())
        })?,
        3
    );
    assert_eq!(fields, 3);
    d.finish()
}
fn main() -> Result<()> {
    let arg = std::env::args_os().nth(1).unwrap();
    let path = Path::new(&arg);
    fs::create_dir_all(path.join("rust"))?;
    for (date_format, name) in [
        (DateTimeStyle::Default, "Default"),
        (DateTimeStyle::Iso, "ISO"),
        (DateTimeStyle::Javascript, "Javascript"),
        (DateTimeStyle::EpochTime, "EpochTime"),
    ] {
        let settings = JsonSettings {
            date_format,
            ..Default::default()
        };
        let e = encode(settings)?;
        for style in [JsonStringStyle::Default, JsonStringStyle::Prettify] {
            let file = format!("{name}-{style:?}.json");
            array_exchange(
                path,
                &file,
                JsonSettings {
                    json_string_format: style,
                    ..settings
                },
            )?;
            let net = fs::read_to_string(path.join("net").join(&file))?;
            verify(&net, settings)?;
            let rust = e.get_json_with_style(style);
            fs::write(path.join("rust").join(&file), &rust)?;
            assert_eq!(rust, net, "different Biser JSON {file}");
        }
    }
    numbers(path)?;
    println!("PASS Rust Biser JSON (8 objects of 42 properties and 8 arrays of 47 items)");
    Ok(())
}
