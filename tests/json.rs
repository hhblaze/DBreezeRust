use dbreeze::{
    Result,
    data_types::{DateTime, Decimal, Guid},
    utils::biser::*,
};

fn field<T: JsonDecode>(s: &str) -> Result<T> {
    let mut d = JsonDecoder::new(s);
    let v = d.get()?;
    d.finish()?;
    Ok(v)
}
fn take_one<T: JsonDecode>(s: &str, settings: JsonSettings) -> Result<T> {
    let mut d = JsonDecoder::with_settings(s, settings);
    let mut value = None;
    assert_eq!(
        d.get_dictionary::<String>(false, |k, d| {
            assert_eq!(k, "v");
            value = Some(d.get::<T>()?);
            Ok(())
        })?,
        1
    );
    d.finish()?;
    Ok(value.unwrap())
}

#[test]
fn arrays_objects_null_and_duplicates() -> Result<()> {
    let mut e = JsonEncoder::new();
    e.add("missing", None::<i32>)?
        .add("missing", Some(DateTime(0)))?
        .add("id", 1)?
        .add("id", 2)?
        .add_array("a", |e| {
            e.push_list([Some(true), None, Some(false)])?
                .push_dictionary([(7, None::<u8>)])?
                .push_object(|_| Ok(()))?
                .push_list([] as [u8; 0])?;
            Ok(())
        })?;
    let text = e.finish();
    assert_eq!(
        text,
        r#"{"id":1,"id":2,"a":[[true,null,false],{"7":null},{},[]]}"#
    );
    let mut d = JsonDecoder::new(&text);
    let mut ids = Vec::new();
    let n = d.get_dictionary::<String>(false, |k, d| {
        if k == "id" {
            ids.push(d.get::<i32>()?);
            return Ok(());
        }
        assert_eq!(
            d.get_list(false, |i, d| {
                match i {
                    0 => assert_eq!(
                        d.get_list(false, |j, d| {
                            assert_eq!(
                                d.get::<Option<bool>>()?,
                                [Some(true), None, Some(false)][j]
                            );
                            Ok(())
                        })?,
                        3
                    ),
                    1 => assert_eq!(
                        d.get_dictionary::<u8>(false, |k, d| {
                            assert_eq!(k, 7);
                            assert!(d.check_null());
                            Ok(())
                        })?,
                        1
                    ),
                    2 => assert_eq!(d.get_dictionary::<String>(false, |_, _| panic!())?, 0),
                    3 => assert_eq!(d.get_list(false, |_, _| panic!())?, 0),
                    _ => panic!(),
                }
                Ok(())
            })?,
            4
        );
        Ok(())
    })?;
    assert_eq!(n, 3);
    assert_eq!(ids, [1, 2]);
    d.finish()?;
    assert_eq!(JsonDecoder::new("null").get_list(true, |_, _| panic!())?, 0);
    assert_eq!(
        JsonDecoder::new("null").get_dictionary::<u8>(true, |_, _| panic!())?,
        0
    );
    Ok(())
}

#[test]
fn two_escape_modes_and_pretty_text_preserve_data() -> Result<()> {
    let mut e = JsonEncoder::new();
    e.add("key\\", "a b")?.add("raw", "\t\n")?;
    let pretty = e.get_json_with_style(JsonStringStyle::Prettify);
    assert!(pretty.contains("\"a b\""));
    assert!(pretty.contains("\"\t\n\""));
    assert_eq!(field::<String>(r#""a\nb""#)?, "a\nb");
    let sample = "\"\\\0\u{1}\u{8}\u{c}\t\r\n🌿";
    let mut e = JsonEncoder::strict(Default::default());
    e.add("v", sample)?;
    let wire = e.finish();
    assert_eq!(wire, r#"{"v":"\"\\\u0000\u0001\b\f\t\r\n🌿"}"#);
    let mut d = JsonDecoder::strict(&wire, Default::default());
    d.get_dictionary::<String>(false, |_, d| {
        assert_eq!(d.get::<String>()?, sample);
        Ok(())
    })?;
    d.finish()?;
    let strict = |s: &str| JsonDecoder::strict(s, Default::default()).get::<String>();
    assert_eq!(strict(r#""\uD83C\uDF3F""#)?, "🌿");
    for bad in [
        r#""\uD83C""#,
        r#""\uDF3F""#,
        r#""\uD83C\u0031""#,
        r#""\u000""#,
        r#""\a""#,
        "\"raw\n\"",
    ] {
        assert!(strict(bad).is_err(), "{bad:?}");
    }
    Ok(())
}

#[test]
fn skip_and_rollback_invalid_data() -> Result<()> {
    let input = r#"{"skip":{"a":[{"text":"} ] {"},null,-0.5e+4,[]]},"next":3}"#;
    let mut d = JsonDecoder::new(input);
    let mut observed = None;
    d.get_dictionary::<String>(false, |key, d| {
        if key == "skip" {
            return d.skip_value();
        }
        observed = Some(d.get::<u8>()?);
        Ok(())
    })?;
    assert_eq!(observed, Some(3));
    d.finish()?;
    for (i, _) in input.char_indices() {
        let mut d = JsonDecoder::new(&input[..i]);
        assert!(d.skip_value().is_err(), "{i}");
        assert_eq!(d.position(), 0);
    }
    for bad in [
        "[1,]",
        "[01]",
        "[1 2]",
        "{\"a\":}",
        "[nil]",
        "nulk",
        "1e-",
        "1.",
        "-",
        "[truefalse]",
        "{1:0}",
        "[[] {}]",
        "[\"水\\",
    ] {
        let mut d = JsonDecoder::new(bad);
        assert!(d.skip_value().is_err(), "{bad:?}");
        assert_eq!(d.position(), 0);
    }
    let deep = format!("{}0{}", "[".repeat(130), "]".repeat(130));
    assert!(JsonDecoder::new(&deep).skip_value().is_err());
    let mut d = JsonDecoder::new("[42]");
    assert!(d.get_list(false, |_, _| Ok(())).is_err());
    assert_eq!(d.position(), 0);
    assert!(
        JsonDecoder::new("{\"a\":}")
            .get_dictionary::<String>(false, |_, _| Ok(()))
            .is_err()
    );
    let mut e = JsonEncoder::new();
    e.add("a", 1)?;
    assert!(e.push(5).is_err());
    assert!(
        e.add_array("b", |a| {
            a.push(false)?.push(f64::NAN)?;
            Ok(())
        })
        .is_err()
    );
    e.add("c", 2)?;
    assert_eq!(e.finish(), r#"{"a":1,"c":2}"#);
    Ok(())
}

#[test]
fn exact_midpoints_round_to_the_even_decimal_digit() -> Result<()> {
    let mut e = JsonEncoder::new();
    e.add("f", f32::from_bits(1243919501))?
        .add("d", f64::from_bits(14054402910914848146))?;
    assert_eq!(e.finish(), r#"{"f":2698531.2,"d":-959459143283890.2}"#);
    Ok(())
}

#[test]
fn scalar_boundaries_and_base64_padding() -> Result<()> {
    let id = Guid(0x33221100554477668899aabbccddeeff_u128.to_be_bytes());
    assert_eq!(
        field::<Guid>(r#""00112233-4455-6677-8899-aabbccddeeff""#)?,
        id
    );
    assert!(field::<Guid>(r#""x0112233-4455-6677-8899-aabbccddeeff""#).is_err());
    let max = (1i128 << 96) - 1;
    for coefficient in [-max, -1, 0, 1, max] {
        for scale in [0, 1, 7, 28] {
            let value = Decimal { coefficient, scale };
            let mut e = JsonEncoder::new();
            e.add("v", value)?;
            assert_eq!(take_one::<Decimal>(&e.finish(), Default::default())?, value);
        }
    }
    assert_eq!(
        field::<Decimal>("1.230e-2")?,
        Decimal {
            coefficient: 1230,
            scale: 5
        }
    );
    for bad in ["1e-500000", "1e500000", "79228162514264337593543950336"] {
        assert!(field::<Decimal>(bad).is_err())
    }
    assert!(field::<f32>("1e+90").is_err());
    assert!(field::<i64>("0.1").is_err());
    assert!(field::<u8>("256").is_err());
    assert!(field::<char>("\"🚀\"").is_err());
    for x in [
        0.0,
        -0.0,
        0.00001,
        1e-310,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::from_bits(1),
    ] {
        let mut e = JsonEncoder::new();
        e.add("v", x)?;
        assert_eq!(
            take_one::<f64>(&e.finish(), Default::default())?.to_bits(),
            x.to_bits()
        );
    }
    for n in 0..260 {
        let bytes: Vec<_> = (0..n).map(|i| (i * 117) as u8).collect();
        let mut e = JsonEncoder::new();
        e.add("v", &bytes)?;
        assert_eq!(take_one::<Vec<u8>>(&e.finish(), Default::default())?, bytes);
    }
    assert_eq!(field::<Vec<u8>>(r#""AQI=""#)?, [1, 2]);
    for s in [
        "AA=A", "AB==", "A===", "A=", "abc", "AA==AA==", "éé", "////====",
    ] {
        assert!(field::<Vec<u8>>(&format!("\"{s}\"")).is_err());
    }
    Ok(())
}

#[test]
fn ticks_leap_days_and_time_span() -> Result<()> {
    for ticks in [0, 1, -1, 10000, -937840005006, i64::MIN, i64::MAX] {
        let mut e = JsonEncoder::new();
        e.add("v", TimeSpan(ticks))?;
        assert_eq!(
            take_one::<TimeSpan>(&e.finish(), Default::default())?,
            TimeSpan(ticks)
        );
    }
    let epoch = 621355968000000000u64;
    let max = 3155378975999999999u64;
    let iso = JsonSettings {
        date_format: DateTimeStyle::Iso,
        ..Default::default()
    };
    let parse = |s: &str| JsonDecoder::with_settings(s, iso).get::<DateTime>();
    assert_eq!(parse(r#""1970-01-01T01:30:00+01:30""#)?, DateTime(epoch));
    assert_eq!(parse(r#""1969-12-31T23:00:00-01:00""#)?, DateTime(epoch));
    assert_eq!(parse(r#""9999-12-31T23:59:59.9999999Z""#)?, DateTime(max));
    assert!(parse(r#""1900-02-29T00:00:00Z""#).is_err());
    assert!(parse(r#""2000-02-29T00:00:00Z""#).is_ok());
    for s in [
        "2001-13-31T00:00:00Z",
        "0001-01-01T00:00:00+14:01",
        "0000-01-01T00:00:00Z",
        "9999-12-31T23:59:59-01:00",
        "2024-02-29T25:00:00Z",
    ] {
        assert!(parse(&format!("\"{s}\"")).is_err());
    }
    for n in [1, epoch - 10000, epoch, epoch + 19999, max] {
        let mut e = JsonEncoder::with_settings(iso);
        e.add("v", DateTime(n))?;
        assert_eq!(take_one::<DateTime>(&e.finish(), iso)?, DateTime(n));
    }
    let mut e = JsonEncoder::new();
    e.add("v", DateTime(epoch + 19999))?;
    assert_eq!(
        take_one::<DateTime>(&e.finish(), Default::default())?,
        DateTime(epoch + 10000)
    );
    for date_format in [DateTimeStyle::EpochTime, DateTimeStyle::Default] {
        let settings = JsonSettings {
            date_format,
            ..Default::default()
        };
        for (n, number, read) in [
            (epoch - 10000, "18446744073709541616", epoch - 10000),
            (epoch - 9999, "0", epoch),
            (max, "2534023007999990000", max - 9999),
        ] {
            for mut e in [
                JsonEncoder::with_settings(settings),
                JsonEncoder::strict(settings),
            ] {
                e.add("v", DateTime(n))?;
                let text = e.finish();
                assert!(text.contains(number));
                assert_eq!(take_one::<DateTime>(&text, settings)?, DateTime(read));
            }
        }
    }
    Ok(())
}

#[test]
fn system_char_selects_first_unit_from_utf8_json() -> Result<()> {
    for value in 0..=u16::MAX {
        let mut e = JsonEncoder::new();
        e.add("v", Some(Utf16Unit(value)))?;
        let expected = if (0xd800..=0xdfff).contains(&value) {
            0xfffd
        } else {
            value
        };
        assert_eq!(
            take_one::<Utf16Unit>(&e.finish(), JsonSettings::default())?,
            Utf16Unit(expected)
        );
    }
    let mut d = JsonDecoder::new(r#""🐝""#);
    assert!(d.get::<char>().is_err());
    assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xd83d));
    d.finish()?;
    assert_eq!(field::<Option<Utf16Unit>>(r#""xy""#)?, Some(Utf16Unit(120)));
    assert_eq!(field::<Option<Utf16Unit>>("null")?, None);
    assert!(field::<Utf16Unit>(r#""""#).is_err());
    let mut strict = JsonDecoder::strict(r#""\uD83D\uDC1D""#, JsonSettings::default());
    assert_eq!(strict.get::<Utf16Unit>()?, Utf16Unit(0xd83d));
    strict.finish()
}

#[test]
fn raw_json_preserves_unpaired_units_across_escapes_and_rollback() -> Result<()> {
    let raw = Utf16String(vec![
        0xfffd, 0x22, 0x5c, 0xd801, 0xfffd, 0xd83d, 0xdc1d, 0xd822, 0x61, 0xdc00,
    ]);
    let mut e = JsonEncoder::new();
    e.add("�🐝", "�")?;
    assert!(
        e.add_array("lost", |w| {
            w.push(Utf16Unit(0xd811))?;
            Err(std::io::Error::other("rollback"))
        })
        .is_err()
    );
    e.add_array("x", |w| {
        w.push(Utf16Unit(0xd800))?
            .push(&raw)?
            .push(Utf16Unit(0xfffd))?
            .push(Utf16Unit(0xdfff))?;
        Ok(())
    })?;
    for style in [JsonStringStyle::Default, JsonStringStyle::Prettify] {
        let units = e.get_json_utf16_with_style(style);
        assert_eq!(
            String::from_utf16_lossy(&units),
            e.get_json_with_style(style)
        );
        assert!(!units.contains(&0xd811));
        let input = Utf16Json::new(&units);
        let mut d = input.decoder(JsonSettings::default());
        let count = d.get_dictionary::<String>(false, |name, d| {
            if name == "�🐝" {
                assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xfffd));
            } else {
                assert_eq!(name, "x");
                assert!(d.get::<Utf16String>().is_err());
                assert_eq!(
                    d.get_list(false, |i, d| {
                        match i {
                            0 => assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xd800)),
                            1 => assert_eq!(d.get::<Utf16String>()?, raw),
                            2 => assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xfffd)),
                            3 => assert_eq!(d.get::<Option<Utf16Unit>>()?, Some(Utf16Unit(0xdfff))),
                            _ => panic!("unexpected element"),
                        }
                        Ok(())
                    })?,
                    4
                );
            }
            Ok(())
        })?;
        assert_eq!(count, 2);
        d.finish()?;
    }
    Ok(())
}

#[test]
fn prettify_preserves_whitespace_after_a_trailing_backslash() -> Result<()> {
    let mut e = JsonEncoder::new();
    e.add("key\\", "a b")?;
    let style = JsonStringStyle::Prettify;
    let normal = e.get_json_with_style(style);
    let compat = e.get_json_net8(style);
    assert!(normal.contains("\"a b\""));
    assert_eq!(compat, normal);
    assert_eq!(
        String::from_utf16(&e.get_json_utf16_net8(style)).unwrap(),
        compat
    );
    assert_eq!(
        String::from_utf16(&e.get_json_utf16_with_style(style)).unwrap(),
        normal
    );
    assert_eq!(e.get_json_net8(JsonStringStyle::Default), e.get_json());
    Ok(())
}

#[test]
fn json_styles_are_local_and_snapshots_follow_new_writes() -> Result<()> {
    use std::{cell::Cell, rc::Rc};
    let settings = Rc::new(Cell::new(JsonSettings::default()));
    let mut a = Net8JsonEncoder::with_settings(settings.clone());
    let mut b = Net8JsonEncoder::with_settings(settings.clone());
    a.add("a", 1)?;
    assert_eq!(a.get_json(), r#"{"a":1}"#);
    a.add("b", 2)?;
    assert_eq!(
        a.get_json_with_style(JsonStringStyle::Prettify),
        "{\n\t\"a\":1,\n\t\"b\":2\n}"
    );
    assert_eq!(settings.get().json_string_format, JsonStringStyle::Default);
    assert_eq!(b.add("c", 3)?.get_json(), r#"{"c":3}"#);
    assert_eq!(a.get_json(), r#"{"a":1,"b":2}"#);
    let mut safe = JsonEncoder::new();
    safe.add("a", 1)?;
    assert_eq!(safe.get_json(), r#"{"a":1}"#);
    assert_eq!(safe.add("b", 2)?.get_json(), r#"{"a":1,"b":2}"#);
    Ok(())
}

#[test]
fn net8_json_unnamed_special_and_exact_utf16_keys() -> Result<()> {
    assert_eq!(Net8JsonEncoder::new().add("", 7)?.get_json(), "{7}");
    let mut e = Net8JsonEncoder::new();
    e.add("x", f64::NAN)?
        .add("y", f32::INFINITY)?
        .add("z", Some(f32::NEG_INFINITY))?;
    assert_eq!(e.get_json(), r#"{"x":NaN,"y":Infinity,"z":-Infinity}"#);
    assert!(JsonEncoder::new().add("x", f64::NAN).is_err());
    let mut raw = Net8JsonEncoder::new();
    raw.add_utf16(Some(&[0xd800, 34]), Utf16String(vec![0xdc00]))?;
    assert_eq!(
        raw.get_json_utf16(),
        [123, 34, 0xd800, 92, 34, 34, 58, 34, 0xdc00, 34, 125]
    );
    assert_eq!(raw.get_json(), r#"{"�\"":"�"}"#);
    Ok(())
}

#[test]
fn json_failed_lists_restore_separators_and_utf16_metadata() -> Result<()> {
    let mut w = Net8JsonEncoder::new();
    w.add("before", 7)?;
    let first = w.get_json();
    let status = w.add_list(Some("ids"), Some([3, 5]), |out, n| {
        out.push(Utf16Unit(0xd800))?;
        if n == 5 {
            return Err(std::io::Error::other("callback"));
        }
        Ok(())
    });
    assert!(status.is_err());
    assert_eq!(w.get_json(), first);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let once = [3, 5].into_iter().inspect(|&n| assert_eq!(n, 3));
        w.add_list(Some("ids"), Some(once), |out, n| {
            out.push(n)?;
            Ok(())
        })
        .unwrap();
    }));
    assert!(failed.is_err());
    w.add_list(Some("m"), Some([1, 2]), |out, k| {
        out.add_list(None, Some([k, k]), |row, n| {
            row.push(n)?;
            Ok(())
        })?;
        Ok(())
    })?
    .add("after", 8)?;
    assert_eq!(first, r#"{"before":7}"#);
    let json = r#"{"before":7,"m":[[1,1],[2,2]],"after":8}"#;
    assert_eq!(w.get_json(), json);
    assert_eq!(w.get_json_utf16(), json.encode_utf16().collect::<Vec<_>>());
    Ok(())
}

#[test]
fn json_controls_and_utf16_escapes_round_trip_in_both_modes() -> Result<()> {
    for i in 0u8..32 {
        let c = char::from(i);
        let key = format!("a{c}b");
        let val = format!("x{c}\\n\\u000a\"");
        for enabled in [false, true] {
            let mut w = Net8JsonEncoder::new();
            w.set_escape_control_characters(enabled);
            w.add(&key, val.as_str())?;
            let json = w.get_json();
            let control = if enabled {
                format!("\\u{i:04X}")
            } else {
                c.to_string()
            };
            assert_eq!(
                json,
                format!(r#"{{"a{control}b":"x{control}\\n\\u000a\""}}"#)
            );
            let mut d = Net8JsonDecoder::new(Some(&json));
            assert_eq!(
                d.get_dictionary::<String>(false, |k, d| {
                    assert_eq!(k, key);
                    assert_eq!(d.get::<String>()?, val);
                    Ok(())
                })?,
                1
            );
            let mut d = JsonDecoder::new(&json);
            assert_eq!(
                d.get_dictionary::<String>(false, |k, d| {
                    assert_eq!(k, key);
                    assert_eq!(d.get::<String>()?, val);
                    Ok(())
                })?,
                1
            );
        }
    }
    let raw = r#""\b\f\n\r\t\/\uD83D\uDE00\uFFFD\uD801\uDC00\uD877""#;
    let mut expected = "\u{8}\u{c}\n\r\t/😀�".encode_utf16().collect::<Vec<_>>();
    expected.extend([0xd801, 0xdc00, 0xd877]);
    assert_eq!(field::<Utf16String>(raw)?.0, expected);
    assert_eq!(
        Net8JsonDecoder::new(Some(raw)).get::<Utf16String>()?.0,
        expected
    );
    assert_eq!(field::<Utf16Unit>(r#""\uD800""#)?, Utf16Unit(0xd800));
    assert_eq!(field::<String>(r#""\u00XZ\q""#)?, "u00XZq");
    Ok(())
}

#[test]
fn json_skips_quoted_delimiters_and_empty_containers() -> Result<()> {
    for check_null in [false, true] {
        let mut d = Net8JsonDecoder::new(Some("[ \r\n\t],{ },42"));
        assert_eq!(d.get_list(check_null, |_, _| panic!())?, 0);
        assert_eq!(d.get_dictionary::<String>(check_null, |_, _| panic!())?, 0);
        assert_eq!(d.get::<i32>()?, 42);
        for sample in [
            r#"["x]y",7]"#,
            r#"{"k}":"{a"}"#,
            r#"[{"k":["\"]}"]}]"#,
            "null",
            "-2",
            "true",
            r#""a\"b""#,
        ] {
            let wire = format!("[{sample},{sample},42]");
            let mut d = Net8JsonDecoder::new(Some(&wire));
            let mut n = 0;
            assert_eq!(
                d.get_list(check_null, |signal, d| {
                    assert_eq!(signal, 1);
                    if n < 2 {
                        d.skip_value();
                    } else {
                        assert_eq!(d.get::<i32>()?, 42);
                    }
                    n += 1;
                    Ok(())
                })?,
                3
            );
        }
    }
    Ok(())
}

#[test]
fn json_enumerable_opens_the_source_only_once() -> Result<()> {
    let mut count = 0;
    let mut e = Net8JsonEncoder::new();
    e.add_enumerable(
        Some("ids"),
        || {
            count += 1;
            if count == 1 { vec![7, 8] } else { Vec::new() }
        },
        |out, i| {
            out.push(i)?;
            Ok(())
        },
    )?;
    assert_eq!(count, 1);
    e.add_list(Some("kept"), Some([7, 8]), |out, i| {
        out.push(i)?;
        Ok(())
    })?;
    e.add_dictionary(
        Some("flags"),
        Some([("ok", Some(true)), ("other", None)]),
        |out, i| {
            out.push(i)?;
            Ok(())
        },
    )?;
    assert_eq!(
        e.get_json(),
        r#"{"ids":[7,8],"kept":[7,8],"flags":{"ok":true,"other":null}}"#
    );
    Ok(())
}

#[test]
fn json_local_and_unspecified_dates_use_the_resolved_offset() -> Result<()> {
    use dbreeze::data_types::DateTimeOffset;
    let wall = DateTimeOffset {
        local: DateTime(621355968000000000 + 36_000_000_000),
        offset_minutes: 60,
    };
    let mut e = JsonEncoder::with_settings(JsonSettings {
        date_format: DateTimeStyle::Iso,
        ..Default::default()
    });
    e.add("l", JsonDate::Local(wall))?
        .add("u", JsonDate::Unspecified(wall))?;
    assert_eq!(
        e.finish(),
        r#"{"l":"1970-01-01T01:00:00.0000000+01:00","u":"1970-01-01T01:00:00.0000000"}"#
    );
    let mut e = JsonEncoder::with_settings(JsonSettings {
        date_format: DateTimeStyle::Javascript,
        ..Default::default()
    });
    e.add("u", JsonDate::Unspecified(wall))?;
    assert_eq!(e.finish(), r#"{"u":"1970-01-01T00:00:00.0000000Z"}"#);
    Ok(())
}

#[test]
fn clr_json_cursor_null_whitespace_and_invalid_tail() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut d = Net8JsonDecoder::new(Some("nope, 1 2, t r U e, xyz, +00017, -0, 256, 9"));
    assert!(d.check_null());
    assert_eq!(d.get::<i32>()?, 12);
    assert!(d.get::<bool>()?);
    assert!(!d.get::<bool>()?);
    assert_eq!(d.get::<u16>()?, 17);
    assert_eq!(d.get::<u16>()?, 0);
    assert_eq!(
        FieldError::from_io(&d.get::<u8>().unwrap_err()),
        Some(FieldError::Overflow)
    );
    assert_eq!(d.get::<u8>()?, 9);
    assert!(JsonDecoder::new("nope").get::<Option<i32>>().is_err());
    let mut d = Net8JsonDecoder::new(None);
    assert_eq!(
        FieldError::from_io(&d.get::<Option<i32>>().unwrap_err()),
        Some(FieldError::NullReference)
    );
    let mut d = Net8JsonDecoder::new(Some("\"x\\"));
    assert_eq!(
        FieldError::from_io(&d.get::<String>().unwrap_err()),
        Some(FieldError::IndexOutOfRange)
    );
    Ok(())
}
#[test]
fn clr_json_utf16_keys_and_empty_lists_use_the_dll_cursor() -> Result<()> {
    let mut list = Net8JsonDecoder::new(Some("[3,4,5]"));
    let mut values = Vec::new();
    assert_eq!(
        list.get_list(false, |i, d| {
            values.push((i, d.get::<i32>()?));
            Ok(())
        })?,
        3
    );
    assert_eq!(values, [(1, 3), (1, 4), (1, 5)]);
    let mut empty = Net8JsonDecoder::new(Some("[]"));
    assert_eq!(empty.get_list(false, |_, _| panic!())?, 0);
    let mut stalled = Net8JsonDecoder::new(Some("[42]"));
    assert!(stalled.get_list(false, |_, _| Ok(())).is_err());
    let keys = [123, 34, 0xd801, 34, 58, 34, 0xdc00, 34, 125];
    let mut obj = Net8JsonDecoder::from_utf16(Some(&keys));
    assert_eq!(
        obj.get_dictionary_utf16(false, |key, d| {
            assert_eq!(key.0, [0xd801]);
            assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xdc00));
            Ok(())
        })?,
        1
    );
    assert_eq!(obj.position(), keys.len());
    let mut skip = Net8JsonDecoder::new(Some(r#"["x]y",7],42"#));
    skip.skip_value();
    assert_eq!(skip.get::<i32>()?, 42);
    Ok(())
}

#[test]
fn clr_json_decimal_rounding_and_noncanonical_base64() -> Result<()> {
    use dbreeze::data_types::DecimalBits;
    let mut d = Net8JsonDecoder::new(Some(
        r#"5e-29,15e-29,25e-29,79228162514264337593543950335.4,-0.00,"Zh==",NaN,-Infinity,1e999"#,
    ));
    for n in [0, 2, 2] {
        assert_eq!(d.get::<DecimalBits>()?.0, [n, 0, 0, 28 << 16]);
    }
    assert_eq!(d.get::<DecimalBits>()?.0, [u32::MAX, u32::MAX, u32::MAX, 0]);
    assert_eq!(d.get::<DecimalBits>()?.0, [0, 0, 0, 0x80020000]);
    assert_eq!(d.get::<Option<Vec<u8>>>()?, Some(vec![102]));
    assert_eq!(d.get::<f32>()?.to_bits(), 0xffc00000);
    assert_eq!(d.get::<f64>()?, f64::NEG_INFINITY);
    assert_eq!(d.get::<f64>()?, f64::INFINITY);
    assert!(JsonDecoder::new(r#""Zh==""#).get::<Vec<u8>>().is_err());
    Ok(())
}

#[test]
fn clr_guid_x_component_sizes_and_timespan_interpretation() -> Result<()> {
    use dbreeze::utils::FieldError;
    let input = r#""{0x1,0x14455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}","{0x100000000,0x1,0x2,{0x0,0x1,0x2,0x3,0x4,0x5,0x6,0x7}}","24:00:00","24:00","1.2:3:4.5""#;
    let mut d = Net8JsonDecoder::new(Some(input));
    assert_eq!(
        d.get::<Guid>()?.0,
        [
            1, 0, 0, 0, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff
        ]
    );
    assert_eq!(
        FieldError::from_io(&d.get::<Guid>().unwrap_err()),
        Some(FieldError::Overflow)
    );
    assert_eq!(d.get::<TimeSpan>()?, TimeSpan(24 * 86400 * 10000000));
    assert_eq!(
        FieldError::from_io(&d.get::<TimeSpan>().unwrap_err()),
        Some(FieldError::Overflow)
    );
    assert_eq!(d.get::<TimeSpan>()?, TimeSpan(937845000000));
    Ok(())
}

#[test]
fn net8_json_dates_round_seven_digits_and_apply_offset() -> Result<()> {
    use std::{cell::Cell, rc::Rc};
    let settings = Rc::new(Cell::new(JsonSettings {
        date_format: DateTimeStyle::Iso,
        ..Default::default()
    }));
    let input = r#""1970-01-01T00:00:00.12345665Z","1970-01-01T01:00:00+01:00","12/31/1969 23:59:59","1969-12-31T23:59:59.99999999Z",0"#;
    let mut d = Net8JsonDecoder::with_settings(Some(input), settings.clone());
    let epoch = 621355968000000000;
    assert_eq!(d.get::<DateTime>()?, DateTime(epoch + 1234567));
    assert_eq!(d.get::<DateTime>()?, DateTime(epoch));
    assert_eq!(d.get::<DateTime>()?, DateTime(epoch - 10000000));
    assert_eq!(d.get::<DateTime>()?, DateTime(epoch));
    settings.set(JsonSettings {
        date_format: DateTimeStyle::EpochTime,
        ..Default::default()
    });
    assert_eq!(d.get::<DateTime>()?, DateTime(epoch));
    Ok(())
}

#[test]
fn clr_property_names_use_change_type_rules_and_preserve_error_position() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut d = Net8JsonDecoder::new(Some(r#"{" +01 ":true,"-0":false,"256":true}"#));
    let mut pairs = Vec::new();
    let err = d
        .get_dictionary_net8(false, |key: u8, value| {
            pairs.push((key, value.get::<bool>()?));
            Ok(())
        })
        .unwrap_err();
    assert_eq!(pairs, [(1, true), (0, false)]);
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Overflow));
    assert!(d.get::<bool>()?);
    let mut d = Net8JsonDecoder::new(Some(r#"{"trUE":1," FALSE ":2}"#));
    let mut flags = Vec::new();
    d.get_dictionary_net8(false, |flag: bool, d| {
        flags.push((flag, d.get::<i32>()?));
        Ok(())
    })?;
    assert_eq!(flags, [(true, 1), (false, 2)]);
    let name = |s: &str| Utf16String(s.encode_utf16().collect());
    assert_eq!(f64::from_property_name(name("1,234.5"))?, 1234.5);
    assert_eq!(
        Utf16Unit::from_property_name(Utf16String(vec![0xd800]))?.0,
        0xd800
    );
    assert!(Utf16Unit::from_property_name(name("🌍")).is_err());
    assert_eq!(
        FieldError::from_io(&Guid::from_property_name(name("x")).unwrap_err()),
        Some(FieldError::InvalidCast)
    );
    assert!(i32::from_property_name(name("1 2")).is_err());
    Ok(())
}

#[test]
fn clr_duration_formats_rounding_and_error_priority() -> Result<()> {
    use dbreeze::utils::FieldError;
    for (input, ticks) in [
        ("-10675199.02:48:05.4775808", i64::MIN),
        ("10675199:2:48:5.4775807", i64::MAX),
        ("24:0:1", (24 * 86400 + 60) * 10_000_000),
        ("1.02:03", (26 * 3600 + 180) * 10_000_000),
        (" -0:0:.00000005 ", -1),
        ("0:0:0.010000000", 100_000),
        ("0:0:0.099999999", 1_000_000),
        ("0:0:0.0268435455", 268_435),
        ("0:0:0.00000000000000000000000001", 0),
    ] {
        let text = format!("\"{input}\",true");
        let mut d = Net8JsonDecoder::new(Some(&text));
        assert_eq!(d.get::<TimeSpan>()?, TimeSpan(ticks), "{input}");
        assert!(d.get::<bool>()?);
    }
    for (input, error) in [
        ("0:0:0.12345678", FieldError::Overflow),
        ("0:0:0.0268435456", FieldError::Overflow),
        ("+268435455:", FieldError::Format),
        ("+268435456:", FieldError::Overflow),
        ("0:0:0:0:0:2147483648", FieldError::Overflow),
        ("0:0:0:0:0:0:2147483648", FieldError::Format),
        ("10675199.02:48:05.4775808", FieldError::Overflow),
        ("1:23:59:59.", FieldError::Format),
    ] {
        let text = format!("\"{input}\",true");
        let mut d = Net8JsonDecoder::new(Some(&text));
        assert_eq!(
            FieldError::from_io(&d.get::<TimeSpan>().unwrap_err()),
            Some(error),
            "{input}"
        );
        assert!(d.get::<bool>()?);
    }
    Ok(())
}

#[test]
fn clr_dates_resolve_relative_fields_and_extreme_zone_offsets() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::{cell::Cell, rc::Rc};
    let epoch = 621_355_968_000_000_000u64;
    let hour = 36_000_000_000u64;
    let settings = Rc::new(Cell::new(JsonSettings {
        date_format: DateTimeStyle::Iso,
        ..Default::default()
    }));
    let text = r#""2:03 PM","01/02","Thu, 01 Jan 1970 03:00:00 +0300","0001-01-01T00:00:00+01:00","0001-01-01T00:00:00+01:01","9999-12-31T23:59:59+00:00",true"#;
    let mut d = Net8JsonDecoder::with_settings(Some(text), settings);
    d.set_date_context(Some(DateTime(epoch + hour)), 60, 60)?;
    assert!(d.set_date_context(None, 0, 841).is_err());
    assert_eq!(
        d.get::<DateTime>()?,
        DateTime(epoch + 14 * hour + hour / 20)
    );
    assert_eq!(
        d.get::<Option<DateTime>>()?,
        Some(DateTime(epoch + 24 * hour))
    );
    assert_eq!(d.get::<DateTime>()?, DateTime(epoch));
    assert_eq!(d.get::<DateTime>()?, DateTime(0));
    assert_eq!(
        FieldError::from_io(&d.get::<DateTime>().unwrap_err()),
        Some(FieldError::Format)
    );
    assert_eq!(d.get::<DateTime>()?, DateTime(3_155_378_975_990_000_000));
    assert!(d.get::<bool>()?);
    let mut d = Net8JsonDecoder::new(Some(r#"{"01/02":true}"#));
    d.set_date_context(Some(DateTime(epoch)), 0, 0)?;
    let mut keys = vec![];
    d.get_dictionary_net8(false, |date: DateTime, d| {
        keys.push((date, d.get::<bool>()?));
        Ok(())
    })?;
    assert_eq!(keys, [(DateTime(epoch + 24 * hour), true)]);
    Ok(())
}

#[test]
fn legacy_numeric_dates_keep_millisecond_precision_and_field_boundaries() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::{cell::Cell, rc::Rc};
    let epoch = 621_355_968_000_000_000;
    for date_format in [DateTimeStyle::EpochTime, DateTimeStyle::Default] {
        let settings = JsonSettings {
            date_format,
            ..Default::default()
        };
        let token = |digits: &str| match date_format {
            DateTimeStyle::Default => format!("\"\\/Date({digits})\\/\""),
            _ => digits.to_owned(),
        };
        for (digits, ticks) in [
            ("2534023008000000000", 3_155_378_975_999_990_000),
            ("17825388105709551616", 0),
            ("18446744073709541616", epoch - 10_000),
            ("9999", epoch),
        ] {
            let wire = token(digits);
            let mut plain = JsonDecoder::with_settings(&wire, settings);
            assert_eq!(plain.get::<Option<DateTime>>()?, Some(DateTime(ticks)));
            plain.finish()?;
            let text = format!("{wire},{wire},null,7");
            let mut d = Net8JsonDecoder::with_settings(Some(&text), Rc::new(Cell::new(settings)));
            assert_eq!(d.get::<DateTime>()?, DateTime(ticks));
            assert_eq!(d.get::<Option<DateTime>>()?, Some(DateTime(ticks)));
            assert_eq!(d.get::<Option<DateTime>>()?, None);
            assert_eq!(d.get::<i32>()?, 7);
        }
        for digits in [
            "2534023008000000001",
            "18446744073709551615",
            "17825388105709541616",
        ] {
            let wire = token(digits);
            assert!(
                JsonDecoder::with_settings(&wire, settings)
                    .get::<DateTime>()
                    .is_err()
            );
            let text = format!("{wire},7");
            let mut d = Net8JsonDecoder::with_settings(Some(&text), Rc::new(Cell::new(settings)));
            assert_eq!(
                FieldError::from_io(&d.get::<DateTime>().unwrap_err()),
                Some(FieldError::ArgumentOutOfRange)
            );
            assert_eq!(d.get::<i32>()?, 7);
        }
    }
    for bad in [
        r#""abcdef2534023008000000000xy""#,
        r#""/Date(18446744073709541616xx""#,
    ] {
        assert!(field::<DateTime>(bad).is_err());
        let mut d = Net8JsonDecoder::new(Some(bad));
        assert_eq!(
            FieldError::from_io(&d.get::<DateTime>().unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    Ok(())
}

#[test]
fn clr_date_numbers_require_valid_digits_before_overflow() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut d = Net8JsonDecoder::new(Some(
        r#""/Date(-0)/","/Date(-)/","/Date(18446744073709551616d)/","/Date(18446744073709551616)/",true"#,
    ));
    assert_eq!(d.get::<DateTime>()?, DateTime(621_355_968_000_000_000));
    for expected in [FieldError::Format, FieldError::Format, FieldError::Overflow] {
        assert_eq!(
            FieldError::from_io(&d.get::<DateTime>().unwrap_err()),
            Some(expected)
        );
    }
    assert!(d.get::<bool>()?);
    Ok(())
}
