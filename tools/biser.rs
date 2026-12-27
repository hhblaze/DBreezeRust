use dbreeze::{
    Result,
    data_types::{DateTime, Decimal, DecimalBits, Guid},
    utils::biser::*,
};
use std::{fs, path::Path};

struct Message;
impl JsEncode for Message {
    fn write_js(&self, out: &mut Encoder) -> Result<()> {
        out.js_add_long(42)?.js_add_string("hi")?;
        Ok(())
    }
}
impl BiserEncode for Message {
    fn write(&self, out: &mut Encoder) -> Result<()> {
        out.add(42i64)?.add("hi")?;
        Ok(())
    }
}
fn check_small_fields(sample: impl Fn(&str, Vec<u8>) -> Result<Vec<u8>>) -> Result<()> {
    fn domain<T>(
        sample: &impl Fn(&str, Vec<u8>) -> Result<Vec<u8>>,
        name: &str,
        count: usize,
        value: impl Fn(usize) -> T,
        read: impl Fn(&mut Decoder<'_>) -> Result<(T, Option<T>, Option<T>)>,
        net: impl Fn(T) -> T,
    ) -> Result<()>
    where
        T: BiserEncode + BiserDecode + JsonEncode + JsonDecode + Copy + std::fmt::Debug + Eq,
    {
        let mut binary = Encoder::new();
        let mut frames = Vec::new();
        for i in 0..count {
            let x = value(i);
            binary.add(x)?.add(Some(x))?.add(None::<T>)?;
            let mut json = JsonEncoder::new();
            json.add("a", x)?
                .add("b", Some(x))?
                .add("omit", None::<T>)?;
            json.add_array("items", |a| {
                a.push(x)?.push(Some(x))?.push(None::<T>)?;
                Ok(())
            })?;
            let buf = json.finish();
            frames.extend((buf.len() as u32).to_le_bytes());
            frames.extend(buf.into_bytes());
        }
        binary.add(4321)?;
        let bytes = sample(&format!("small-{name}.bin"), binary.encode())?;
        let data = sample(&format!("small-{name}-json.bin"), frames)?;
        let mut frames = data.as_slice();
        let mut d = Decoder::new(&bytes);
        let mut strict = Decoder::new(&bytes);
        for i in 0..count {
            let x = value(i);
            let expected = net(x);
            assert_eq!(read(&mut d)?, (expected, Some(expected), None));
            assert_eq!(strict.get::<T>()?, x);
            assert_eq!(strict.get::<Option<T>>()?, Some(x));
            assert_eq!(strict.get::<Option<T>>()?, None);
            let length = u32::from_le_bytes(frames[..4].try_into().unwrap()) as usize;
            let (json, rest) = frames[4..].split_at(length);
            frames = rest;
            let mut decoder = JsonDecoder::new(std::str::from_utf8(json).unwrap());
            assert_eq!(
                decoder.get_dictionary::<String>(false, |key, d| {
                    match key.as_str() {
                        "a" => assert_eq!(d.get::<T>()?, x),
                        "b" => assert_eq!(d.get::<Option<T>>()?, Some(x)),
                        "items" => assert_eq!(
                            d.get_list(false, |i, d| {
                                match i {
                                    0 => assert_eq!(d.get::<T>()?, x),
                                    1 => assert_eq!(d.get::<Option<T>>()?, Some(x)),
                                    2 => assert_eq!(d.get::<Option<T>>()?, None),
                                    _ => panic!("extra element"),
                                }
                                Ok(())
                            })?,
                            3
                        ),
                        _ => panic!("extra property {key}"),
                    }
                    Ok(())
                })?,
                3
            );
            decoder.finish()?;
        }
        assert!(frames.is_empty());
        for reader in [&mut strict, &mut d] {
            assert_eq!(reader.get::<i32>()?, 4321);
            assert_eq!(reader.remaining(), 0);
        }
        Ok(())
    }
    fn triple<T: BiserDecode>(d: &mut Decoder<'_>) -> Result<(T, Option<T>, Option<T>)> {
        Ok((d.get()?, d.get()?, d.get()?))
    }
    domain(
        &sample,
        "bool",
        2,
        |x| x != 0,
        |d| {
            Ok((
                d.get_bool_net8(),
                d.get_nullable_bool_net8()?,
                d.get_nullable_bool_net8()?,
            ))
        },
        |x| x,
    )?;
    domain(&sample, "i8", 256, |x| x as i8, triple, |x| x)?;
    domain(&sample, "u8", 256, |x| x as u8, triple, |x| x)?;
    domain(&sample, "i16", 65536, |x| x as i16, triple, |x| x)?;
    domain(
        &sample,
        "u16",
        65536,
        |x| x as u16,
        |d| {
            Ok((
                d.get_ushort_net8()?,
                d.get_nullable_ushort_net8()?,
                d.get_nullable_ushort_net8()?,
            ))
        },
        |x| x,
    )?;
    println!(
        "PASS Rust Biser binary and JSON over 131586 bool, byte, sbyte, short and ushort inputs"
    );
    Ok(())
}
fn check_octets(sample: impl Fn(&str, Vec<u8>) -> Result<Vec<u8>>) -> Result<()> {
    for n in [0, 1, 127, 128, 129, 255, 16383, 16384, 16385, 2097152] {
        let data: Vec<_> = (0..n).map(|i| (i + 11) as u8).collect();
        let mut e = Encoder::new();
        e.add_collection(Some(&data), |e, x| {
            e.add(x)?;
            Ok(())
        })?
        .add(4321)?
        .add(&data)?;
        let bytes = sample(&format!("octets-{n}.bin"), e.encode())?;
        let mut d = Decoder::new(&bytes);
        assert_eq!(d.get_collection(|d| d.get::<u8>())?.unwrap(), data);
        assert_eq!(d.get::<i32>()?, 4321);
        assert_eq!(d.get::<Vec<u8>>()?, data);
        assert_eq!(d.remaining(), 0);
        let mut d = Net8Decoder::new(Some(&bytes));
        assert_eq!(
            d.get_collection(false, |row| row.get::<u8>())?,
            Some(data.clone())
        );
        assert_eq!(d.get::<i32>()?, 4321);
        assert_eq!(
            d.get::<Option<Vec<u8>>>()?.as_deref(),
            Some(data.as_slice())
        );
        if n > 16385 {
            continue;
        }
        let mut e = Encoder::new();
        let flags: Vec<bool> = data.iter().map(|b| b % 3 == 0).collect();
        e.add_collection(Some(&flags), |e, x| {
            e.add(x)?;
            Ok(())
        })?
        .add(4321)?;
        let bits = sample(&format!("bits-{n}.bin"), e.encode())?;
        let mut d = Net8Decoder::new(Some(&bits));
        assert!(!d.check_null()?);
        assert_eq!(
            d.get_collection(true, |row| row.get::<bool>())?,
            Some(flags)
        );
        assert_eq!(d.get::<i32>()?, 4321);
    }
    println!("PASS Rust Biser octets and boolean arrays");
    Ok(())
}
fn check_chars(sample: impl Fn(&str, Vec<u8>) -> Result<Vec<u8>>) -> Result<()> {
    let expected = |unit: u16| {
        Utf16Unit(if (0xd800..=0xdfff).contains(&unit) {
            0xfffd
        } else {
            unit
        })
    };
    let mut enc = Encoder::new();
    for unit in 0..=u16::MAX {
        enc.add(Utf16Unit(unit))?.add(Some(Utf16Unit(unit)))?;
    }
    enc.add(None::<Utf16Unit>)?.add("🐝")?.add("ab")?;
    let bad: &[&[u8]] = &[
        &[0xff],
        &[0xf0, 0x9f, 0x90],
        &[0xed, 0xa0, 0x80],
        &[0x80, 0x80, 0x41],
        &[0xc0, 0x80],
        &[0xe2, 0x28, 0xa1],
    ];
    for &bytes in bad {
        enc.add(bytes)?.add(bytes)?;
    }
    enc.add(None::<String>)?.add("")?.add("ok")?;
    let data = sample("chars.bin", enc.encode())?;
    let mut d = Decoder::new(&data);
    for unit in 0..=u16::MAX {
        assert_eq!(d.get::<Utf16Unit>()?, expected(unit));
        assert_eq!(d.get::<Option<Utf16Unit>>()?, Some(expected(unit)));
    }
    assert_eq!(d.get::<Option<Utf16Unit>>()?, None);
    assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xd83d));
    assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(97));
    for &bytes in bad {
        assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xfffd));
        assert_eq!(
            d.get_string_net8()?.as_deref(),
            Some(String::from_utf8_lossy(bytes).as_ref())
        );
    }
    assert_eq!(d.get_string_net8()?, None);
    assert_eq!(d.get_string_net8()?.as_deref(), Some(""));
    assert_eq!(d.get_string_net8()?.as_deref(), Some("ok"));
    assert_eq!(d.remaining(), 0);

    let mut js = Encoder::new();
    let isolated = [97, 0xd800, 98, 0xdfff];
    js.js_add_utf16(0..=u16::MAX)?
        .js_add_utf16([])?
        .js_add_utf16(isolated)?;
    js.add_collection(Some([-1, 65536, 65537, -65537]), |e, x| {
        e.js_add_long(x)?;
        Ok(())
    })?
    .js_add_long(99)?;
    let data = sample("chars-js.bin", js.encode())?;
    let mut reader = Decoder::new(&data);
    assert!(reader.js_get_string().is_err());
    assert!(reader.js_get_utf16()?.unwrap().into_iter().eq(0..=u16::MAX));
    assert_eq!(reader.js_get_utf16()?, Some(Vec::new()));
    assert_eq!(reader.js_get_utf16()?.as_deref(), Some(isolated.as_slice()));
    assert_eq!(reader.js_get_utf16()?, Some(vec![0xffff, 0, 1, 0xffff]));
    assert_eq!(reader.js_get_long()?, 99);
    assert_eq!(reader.remaining(), 0);

    let mut raw = Vec::new();
    fn write_utf16(raw: &mut Vec<u8>, units: Vec<u16>) {
        raw.extend((units.len() as u32).to_le_bytes());
        raw.extend(units.into_iter().flat_map(u16::to_le_bytes));
    }
    fn read_utf16(bytes: &mut &[u8]) -> Utf16Json {
        let n = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let (data, rest) = bytes[4..].split_at(n * 2);
        *bytes = rest;
        let units = data
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        Utf16Json::new(&units)
    }
    let mut frames = Vec::new();
    for unit in 0..=u16::MAX {
        let c = Utf16Unit(unit);
        let mut json = JsonEncoder::new();
        json.add("a", c)?
            .add("b", Some(c))?
            .add("omit", None::<Utf16Unit>)?;
        json.add_array("items", |a| {
            a.push(c)?.push(Some(c))?.push(None::<Utf16Unit>)?;
            Ok(())
        })?;
        write_utf16(&mut raw, json.get_json_utf16());
        write_utf16(
            &mut raw,
            json.get_json_utf16_net8(JsonStringStyle::Prettify),
        );
        let data = json.finish();
        frames.extend((data.len() as u32).to_le_bytes());
        frames.extend(data.into_bytes());
    }
    let mixed = Utf16String(vec![
        0xfffd, 0x5c, 0x22, 0xd801, 0xfffd, 0xd83d, 0xdc1d, 0xd822, 0x61, 0xdc00,
    ]);
    let mut frame = JsonEncoder::new();
    frame.add("x", &mixed)?;
    write_utf16(&mut raw, frame.get_json_utf16());
    write_utf16(
        &mut raw,
        frame.get_json_utf16_net8(JsonStringStyle::Prettify),
    );
    let units = sample("chars-utf16.bin", raw)?;
    let mut utf16 = units.as_slice();
    let bytes = sample("chars-json.bin", frames)?;
    let mut input = bytes.as_slice();
    for unit in 0..=u16::MAX {
        let length = u32::from_le_bytes(input[..4].try_into().unwrap()) as usize;
        let (json, rest) = input[4..].split_at(length);
        input = rest;
        check_frame(
            JsonDecoder::new(std::str::from_utf8(json).unwrap()),
            expected(unit),
        )?;
        for _ in 0..2 {
            let frame = read_utf16(&mut utf16);
            check_frame(frame.decoder(JsonSettings::default()), Utf16Unit(unit))?;
        }
    }
    assert!(input.is_empty());
    for _ in 0..2 {
        let frame = read_utf16(&mut utf16);
        let mut d = frame.decoder(JsonSettings::default());
        assert_eq!(
            d.get_dictionary::<String>(false, |k, d| {
                assert_eq!(k, "x");
                assert_eq!(d.get::<Utf16String>()?, mixed);
                Ok(())
            })?,
            1
        );
        d.finish()?;
    }
    assert!(utf16.is_empty());
    fn check_frame(mut decoder: JsonDecoder<'_>, value: Utf16Unit) -> Result<()> {
        let count = decoder.get_dictionary::<String>(false, |name, d| {
            match name.as_str() {
                "a" => assert_eq!(d.get::<Utf16Unit>()?, value),
                "b" => assert_eq!(d.get::<Option<Utf16Unit>>()?, Some(value)),
                "items" => assert_eq!(
                    d.get_list(false, |i, d| {
                        match i {
                            0 => assert_eq!(d.get::<Utf16Unit>()?, value),
                            1 => assert_eq!(d.get::<Option<Utf16Unit>>()?, Some(value)),
                            2 => assert_eq!(d.get::<Option<Utf16Unit>>()?, None),
                            _ => panic!("unexpected item {i}"),
                        }
                        Ok(())
                    })?,
                    3
                ),
                _ => panic!("unexpected property {name}"),
            }
            Ok(())
        })?;
        assert_eq!(count, 3);
        decoder.finish()
    }
    println!(
        "PASS Rust Biser char, nullable char and UTF-8/UTF-16 JSON over 65536 units, JS UTF-16 and UTF-8 fallback"
    );
    Ok(())
}
fn main() -> Result<()> {
    let dir = std::env::args_os().nth(1).unwrap();
    let root = Path::new(&dir);
    fs::create_dir(root.join("rust"))?;
    let sample = |name: &str, encoded: Vec<u8>| -> Result<Vec<u8>> {
        let other = fs::read(root.join("net").join(name))?;
        if !name.ends_with(".gz") {
            if encoded != other {
                let pos = encoded
                    .iter()
                    .zip(&other)
                    .position(|(r, n)| r != n)
                    .unwrap_or(encoded.len().min(other.len()));
                let sample = |s: &[u8]| s[pos.saturating_sub(20)..s.len().min(pos + 40)].to_vec();
                panic!(
                    "binary mismatch {name} byte {pos}, sizes {} vs {}: {:02x?} vs {:02x?}",
                    encoded.len(),
                    other.len(),
                    sample(&encoded),
                    sample(&other)
                );
            }
        }
        fs::write(root.join("rust").join(name), encoded)?;
        Ok(other)
    };
    check_small_fields(sample)?;
    check_octets(sample)?;
    check_chars(sample)?;
    let guid = Guid([
        0x33, 0x22, 0x11, 0, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
    ]);
    let date = DateTime(638500000000000000);
    let decimal = Decimal {
        coefficient: -123450,
        scale: 3,
    };
    let max = Decimal {
        coefficient: (1i128 << 96) - 1,
        scale: 0,
    };
    let mut enc = Encoder::new();
    enc.add(i64::MIN)?
        .add(u64::MAX)?
        .add(i32::MIN)?
        .add(u32::MAX)?
        .add(i16::MIN)?
        .add(u16::MAX)?
        .add(-128i8)?
        .add(255u8)?
        .add(true)?
        .add(false)?
        .add('Я')?
        .add(-12.5f32)?
        .add(1e-125f64)?
        .add(decimal)?
        .add(max)?
        .add(date)?
        .add(guid)?
        .add(Some(guid))?
        .add(None::<Guid>)?
        .add(None::<i32>)?
        .add(Some(-1i32))?
        .add(Some('€'))?
        .add(None::<Decimal>)?
        .add(Some(date))?
        .add(None::<String>)?
        .add("")?
        .add("東京😀")?
        .add(None::<Vec<u8>>)?
        .add(Vec::<u8>::new())?
        .add(vec![1u8, 2, 255])?;
    for values in [Some(-100..100), Some(0..0), None] {
        enc.add_collection(values, |out, i: i32| {
            out.add(i)?;
            Ok(())
        })?;
    }
    enc.js_add_long(-12345)?
        .js_add_date(date)?
        .js_add_double(-0.25)
        .add(true)?
        .js_add_string("😀Я")?
        .js_add_byte_array(Some(&[0, 128, 255]))?;
    enc.js_add_decimal(decimal)?
        .js_add_decimal(max)?
        .js_add_object(Some(&Message))?
        .js_add_object(None)?;
    enc.add(Some(Message))?.add(None::<Message>)?;
    let data = sample("stream", enc.encode())?;
    let mut dec = Decoder::new(&data);
    macro_rules! field {
        ($t:ty,$v:expr) => {
            assert_eq!(dec.get::<$t>()?, $v)
        };
    }
    field!(i64, i64::MIN);
    field!(u64, u64::MAX);
    field!(i32, i32::MIN);
    field!(u32, u32::MAX);
    field!(i16, i16::MIN);
    field!(u16, u16::MAX);
    field!(i8, -128);
    field!(u8, 255);
    field!(bool, true);
    field!(bool, false);
    field!(char, 'Я');
    field!(f32, -12.5);
    field!(f64, 1e-125);
    field!(Decimal, decimal);
    field!(Decimal, max);
    field!(DateTime, date);
    field!(Guid, guid);
    field!(Option<Guid>, Some(guid));
    field!(Option<Guid>, None);
    field!(Option<i32>, None);
    field!(Option<i32>, Some(-1));
    field!(Option<char>, Some('€'));
    field!(Option<Decimal>, None);
    field!(Option<DateTime>, Some(date));
    field!(Option<String>, None);
    field!(String, "");
    field!(String, "東京😀");
    field!(Option<Vec<u8>>, None);
    field!(Vec<u8>, Vec::<u8>::new());
    field!(Vec<u8>, [1, 2, 255]);
    assert_eq!(
        dec.get_collection(|d| d.get::<i32>())?,
        Some((-100..100).collect())
    );
    assert_eq!(dec.get_collection(|d| d.get::<i32>())?, Some(Vec::new()));
    assert_eq!(dec.get_collection(|d| d.get::<i32>())?, None);
    assert_eq!(dec.js_get_long()?, -12345);
    assert_eq!(dec.js_get_date()?, date);
    assert_eq!(dec.js_get_double()?, -0.25);
    field!(bool, true);
    assert_eq!(dec.js_get_string()?.as_deref(), Some("😀Я"));
    assert_eq!(dec.js_get_byte_array()?, Some(vec![0, 128, 255]));
    assert_eq!(dec.js_get_double()?, -123.45);
    assert_eq!(dec.js_get_double()?, max.coefficient as f64);
    assert!(!dec.check_null()?);
    assert_eq!(dec.js_get_long()?, 42);
    assert_eq!(dec.js_get_string()?.as_deref(), Some("hi"));
    assert!(dec.check_null()?);
    assert!(!dec.check_null()?);
    field!(i64, 42);
    field!(String, "hi");
    assert!(dec.check_null()?);
    assert_eq!(dec.remaining(), 0);
    let zero = DecimalBits([0, 0, 0, 0x801c0000]);
    let mut enc = Encoder::new();
    enc.add(None::<bool>)?
        .add(Some(true))?
        .add(None::<u8>)?
        .add(Some(255u8))?
        .add(None::<i8>)?
        .add(Some(i8::MIN))?
        .add(None::<i16>)?
        .add(Some(i16::MIN))?
        .add(None::<i64>)?
        .add(Some(i64::MIN))?
        .add(None::<u32>)?
        .add(Some(u32::MAX))?
        .add(None::<u64>)?
        .add(Some(u64::MAX))?
        .add(None::<f32>)?
        .add(Some(-12.5f32))?
        .add(None::<f64>)?
        .add(Some(1e-125f64))?
        .add(zero)?
        .add(Some(zero))?
        .js_add_decimal_bits(zero)?
        .js_add_long(i32::MIN.into())?
        .js_add_long(u32::MAX.into())?
        .js_add_double(1.25f32.into())
        .js_add_ulong(999999999999999)?;
    assert!(enc.js_add_ulong_net8(u64::MAX).is_err());
    enc.js_add_long(-1)?;
    assert!(enc.js_add_ulong_net8(1000000000000000).is_err());
    let bytes = sample("scalars", enc.encode())?;
    let mut input = Decoder::new(&bytes);
    macro_rules! opt {
        ($t:ty,$v:expr) => {
            assert_eq!(input.get::<Option<$t>>()?, None);
            assert_eq!(input.get::<Option<$t>>()?, Some($v));
        };
    }
    opt!(bool, true);
    opt!(u8, 255);
    opt!(i8, i8::MIN);
    opt!(i16, i16::MIN);
    opt!(i64, i64::MIN);
    opt!(u32, u32::MAX);
    opt!(u64, u64::MAX);
    opt!(f32, -12.5);
    opt!(f64, 1e-125);
    assert_eq!(input.get::<DecimalBits>()?, zero);
    assert_eq!(input.get::<Option<DecimalBits>>()?, Some(zero));
    assert_eq!(input.js_get_double()?.to_bits(), (-0.0f64).to_bits());
    assert_eq!(input.js_get_long()?, i64::from(i32::MIN));
    assert_eq!(input.js_get_long()?, i64::from(u32::MAX));
    assert_eq!(input.js_get_double()?, 1.25);
    assert_eq!(input.js_get_long()?, 999999999999999);
    assert_eq!(input.js_get_long()?, -1);
    assert_eq!(input.remaining(), 0);

    let mut enc = Encoder::new();
    enc.add_collection(Some(-100..200), |w, n| {
        w.add(n)?;
        Ok(())
    })?
    .add_collection(Some([4, 1, 1, 9]), |w, n| {
        w.add(n)?;
        Ok(())
    })?
    .add_collection(Some([-9, 3, 111]), |w, n| {
        w.add(n)?.add(format!("猫{n}"))?;
        Ok(())
    })?
    .add(123)?;
    let bytes = sample("collections", enc.encode())?;
    let mut input = Decoder::new(&bytes);
    let mut n = -100;
    assert!(input.visit_collection(false, |item| {
        assert_eq!(item.get::<i32>()?, n);
        n += 1;
        Ok(())
    })?);
    assert_eq!(n, 200);
    let mut set = std::collections::BTreeSet::new();
    input.visit_collection(false, |item| {
        set.insert(item.get::<i32>()?);
        Ok(())
    })?;
    assert_eq!(set, [1, 4, 9].into());
    let mut map = std::collections::BTreeMap::new();
    assert!(!input.check_null()?);
    input.visit_collection(true, |item| {
        assert!(
            map.insert(item.get::<i32>()?, item.get::<String>()?)
                .is_none()
        );
        Ok(())
    })?;
    assert_eq!(map, [-9, 3, 111].map(|i| (i, format!("猫{i}"))).into());
    assert_eq!(input.get::<i32>()?, 123);
    assert_eq!(input.remaining(), 0);

    for name in ["object", "fields", "js-fields"] {
        let mut enc = Encoder::new();
        match name {
            "object" => {
                enc.add(Some(Message))?;
            }
            "fields" => Message.write(&mut enc)?,
            _ => Message.write_js(&mut enc)?,
        }
        let bytes = sample(name, enc.encode())?;
        let mut input = Decoder::new(&bytes);
        if name == "object" {
            assert!(!input.check_null()?);
        }
        assert_eq!(input.get::<i64>()?, 42);
        if name == "js-fields" {
            assert_eq!(input.js_get_string()?.as_deref(), Some("hi"))
        } else {
            assert_eq!(input.get::<String>()?, "hi")
        }
        assert_eq!(input.remaining(), 0);
    }
    let mut buffer = Vec::new();
    for n in [i64::MIN, i32::MIN.into(), -1, 0, 1, 127, 128, i64::MAX] {
        for width in [0, 1, 16, 32, 64, 65] {
            buffer.extend(encode_zig_zag_bits(n, width).to_le_bytes());
        }
        let start = buffer.len();
        dbreeze::utils::varint(encode_zig_zag(n), &mut buffer);
        assert_eq!(decode_zig_zag(to_target(&buffer[start..], 64)?), n);
        let start = buffer.len();
        dbreeze::utils::varint(n as u64, &mut buffer);
        assert_eq!(to_target(&buffer[start..], 64)?, n as u64);
    }
    sample("varints", buffer)?;
    let payload: Vec<u8> = (0..130).collect();
    let list = vec![payload.clone(), vec![], vec![0, 255]];
    assert_eq!(decode_list(&sample("list", encode_list(&list))?)?, list);
    let blobs = BlobMap::from([("empty".into(), vec![]), ("Дом".into(), list)]);
    let sets = SetMap::from([
        ("empty".into(), Default::default()),
        ("猫".into(), [0, 127, 128, 268435455].into()),
    ]);
    let ints = UIntMap::from([(0, None), (128, Some(payload))]);
    for (mode, ext) in [(Compression::NoCompression, ""), (Compression::Gzip, ".gz")] {
        let b = sample(&format!("blobs{ext}"), encode_blobs(&blobs, mode)?.unwrap())?;
        let s = sample(&format!("sets{ext}"), encode_sets(&sets, mode)?.unwrap())?;
        let i = sample(
            &format!("ints{ext}"),
            encode_uint_map(&ints, mode)?.unwrap(),
        )?;
        assert_eq!(decode_blobs(&b, mode, 2048)?, blobs);
        assert_eq!(decode_sets(&s, mode, 2048)?, sets);
        assert_eq!(decode_uint_map(&i, mode, 2048)?, ints);
    }
    println!("PASS Rust Biser binary and Gzip exchange");
    Ok(())
}
