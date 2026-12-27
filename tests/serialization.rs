use dbreeze::{Decode, Encode, Result, data_types::*};

#[test]
fn text_wrappers_keep_encodings_and_replace_incomplete_input() -> Result<()> {
    let mut utf8 = DbUtf8::from_bytes(&[0xFF, b'x']);
    assert_eq!(utf8.get(), "�x");
    utf8.set("Ж🐝");
    assert_eq!(utf8.to_string(), "Ж🐝");
    assert_eq!(DataTypesConvertor::convert_key(&utf8)?, "Ж🐝".as_bytes());
    assert_eq!(DbAscii::new(utf8.get()).get_bytes(), b"???");
    assert_eq!(DbUnicode::from_bytes(&[0, 216, 1]).get(), "��");
    assert_eq!(DbUnicode::new("x").get_bytes(), b"x\0");
    assert_eq!(DataTypesConvertor::convert_value(&None::<i32>)?, None);
    assert_eq!(DataTypesConvertor::convert_back::<DbUtf8>(None)?, None);
    assert_eq!(
        DataTypesConvertor::convert_back::<DbUtf8>(Some(&[]))?,
        Some(DbUtf8::new(""))
    );
    Ok(())
}
#[test]
fn malformed_data_can_be_inspected_before_typed_deserialization() -> Result<()> {
    let raw = DbMJson::<i32>::decode(b"{oops")?;
    assert_eq!(raw.serialized_object(), "{oops");
    assert_eq!(raw.encode()?, b"{oops");
    assert!(raw.get().is_err());
    assert!(
        DbXml::<i32>::from_serialized("<long>7</long>")
            .get()
            .is_err()
    );
    assert!(
        DbXml::<String>::from_serialized(
            "<!DOCTYPE x [<!ENTITY hi 'hello'>]><string>&hi;</string>"
        )
        .get()
        .is_err()
    );
    assert!(
        DbXml::<String>::from_serialized("<string><tag /></string>")
            .get()
            .is_err()
    );
    assert!(DbXml::new("bad\0xml".to_string()).is_err());
    assert!(DbXml::<String>::default().get()?.is_none());
    assert!(DbMJson::<String>::default().get()?.is_none());
    assert!(DbMJson::new(f64::NAN).is_err());
    let bad = DbMJson::new(vec![f64::INFINITY]).unwrap_err();
    assert_eq!(
        dbreeze::exceptions::DBreezeException::from_io(&bad)
            .unwrap()
            .code,
        dbreeze::exceptions::DBreezeErrorCode::MJsonSerialization
    );
    assert!(JsonSerializator::deserialize_mjson::<Vec<u8>>("\"%%%\"").is_err());
    Ok(())
}
#[test]
fn json_and_xml_use_different_string_rules() -> Result<()> {
    let text = "🐝\"+<&>\r\n".to_string();
    let j = DbMJson::new(text.clone())?;
    assert_eq!(
        j.serialized_object(),
        "\"\\uD83D\\uDC1D\\u0022\\u002B\\u003C\\u0026\\u003E\\r\\n\""
    );
    assert_eq!(j.get()?, Some(text.clone()));
    let x = DbXml::new(text)?;
    assert_eq!(
        x.serialized_object(),
        "<string>🐝\"+&lt;&amp;&gt;&#xD;\n</string>"
    );
    assert_eq!(x.get()?.as_deref(), Some("🐝\"+<&>\r\n"));
    assert_eq!(
        DbMJson::new(vec![251u8, 252, 253])?.serialized_object(),
        "\"+/z9\""
    );
    let array: Vec<Option<String>> = vec![Some("".into()), None, Some("🦀".into())];
    let x = DbXml::new(array.clone())?;
    assert_eq!(x.get()?, Some(array));
    Ok(())
}
#[test]
fn typed_callbacks_are_local_to_each_codec() -> Result<()> {
    let plain = CustomSerializator::<u32> {
        serializator: Some(|v| Ok(v.to_string())),
        deserializator: Some(|s| s.parse().map_err(std::io::Error::other)),
        ..Default::default()
    };
    let other = CustomSerializator::<u32> {
        deserializator: Some(|s| u32::from_str_radix(s, 16).map_err(std::io::Error::other)),
        ..Default::default()
    };
    let item = DbCustomSerializer::new(10, &plain)?;
    assert_eq!(item.get(&plain)?, Some(10));
    assert_eq!(item.get(&other)?, Some(16));
    assert!(DbCustomSerializer::new(99, &other).is_err());
    assert!(plain.serialize_bytes(&10).is_err());
    assert!(other.deserialize_bytes(&[0]).is_err());
    Ok(())
}
#[test]
fn explicit_xml_model_preserves_member_order() -> Result<()> {
    #[derive(Debug, PartialEq, Eq, Clone)]
    struct Order {
        number: i32,
        items: Vec<String>,
    }
    impl XmlValue for Order {
        const ROOT: &'static str = "Order";
        fn write_content(&self, out: &mut String) -> Result<()> {
            XmlSerializator::element("Number", &self.number, out)?;
            XmlSerializator::element("Items", &self.items, out)
        }
        fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
            let field = |name: &str| {
                node.children()
                    .find(|c| c.has_tag_name(name))
                    .ok_or_else(|| std::io::Error::other("missing field"))
            };
            Ok(Self {
                number: i32::read_element(field("Number")?)?,
                items: Vec::<String>::read_element(field("Items")?)?,
            })
        }
    }
    let dto = Order {
        number: 42,
        items: vec!["A&B".into(), "".into()],
    };
    let raw = DbXml::new(dto.clone())?;
    assert!(
        raw.serialized_object().ends_with(
            "<Number>42</Number><Items><string>A&amp;B</string><string /></Items></Order>"
        )
    );
    assert_eq!(raw.get()?, Some(dto));
    Ok(())
}

#[test]
fn nullable_mjson_distinguishes_null_empty_and_nonempty_byte_arrays() -> Result<()> {
    for (bytes, wire) in [
        (None, "null"),
        (Some(vec![]), "\"\""),
        (Some(vec![251u8, 252, 253]), "\"+/z9\""),
        (Some(vec![0u8]), "\"AA==\""),
    ] {
        let w = DbMJson::new(bytes.clone())?;
        assert_eq!(w.serialized_object(), wire);
        assert_eq!(w.get()?, Some(bytes));
    }
    assert_eq!(DbMJson::<Option<Vec<u8>>>::default().get()?, None);
    for invalid in ["", "null true", "[]", "[1,2,3]", "\"%%%\"", "1"] {
        assert!(
            JsonSerializator::deserialize_mjson::<Option<Vec<u8>>>(invalid).is_err(),
            "{invalid}"
        );
    }
    assert!(DbMJson::new(Some(f32::INFINITY)).is_err());
    assert!(DbMJson::new(Some(f64::NEG_INFINITY)).is_err());
    assert!(DbMJson::new(vec![None, Some(f32::NAN)]).is_err());
    assert!(DbMJson::new(vec![Some(f64::NAN), None]).is_err());
    Ok(())
}

#[test]
fn mjson_matches_net8_unicode_fields_without_folding_dictionary_keys() -> Result<()> {
    use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
    use std::{collections::HashMap, fmt};
    const FIELDS: &[&str] = &["Σ", "µ", "K", "Å", "Ёж", "𐐀", "ß", "I", "S"];
    struct Fields([u8; 9]);
    impl<'de> Visitor<'de> for Fields {
        type Value = Fields;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("object with integer fields")
        }
        fn visit_map<A: MapAccess<'de>>(
            mut self,
            mut map: A,
        ) -> std::result::Result<Self, A::Error> {
            while let Some((key, value)) = map.next_entry::<String, u8>()? {
                if let Some(i) = FIELDS.iter().position(|name| *name == key) {
                    self.0[i] = value;
                }
            }
            Ok(self)
        }
    }
    impl<'de> Deserialize<'de> for Fields {
        fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            d.deserialize_struct("PropertyNames", FIELDS, Fields([0; 9]))
        }
    }
    let mut cases = 0;
    for line in include_str!("ordinal.txt")
        .lines()
        .filter_map(|s| s.strip_prefix("json "))
    {
        let (json, expected) = line.split_once(' ').unwrap();
        let Fields(values) = JsonSerializator::deserialize_mjson(json)?;
        assert_eq!(
            values
                .map(|v| char::from(b'0' + v))
                .iter()
                .collect::<String>(),
            expected,
            "{json}"
        );
        let map: HashMap<String, u8> = JsonSerializator::deserialize_mjson(json)?;
        assert_eq!(map.len(), 9);
        assert!(map.keys().all(|k| json.contains(&format!("\"{k}\""))));
        cases += 1;
    }
    assert_eq!(cases, 3);
    Ok(())
}

#[test]
fn decimal_tokens_preserve_scale_and_all_96_bits() -> Result<()> {
    use std::collections::BTreeMap;
    let high = (1i128 << 96) - 1;
    let samples = [
        (high, 0, "79228162514264337593543950335"),
        (-high, 0, "-79228162514264337593543950335"),
        (0, 5, "0.00000"),
        (-123400, 4, "-12.3400"),
        (1, 28, "0.0000000000000000000000000001"),
    ];
    for (coefficient, scale, token) in samples {
        let v = Decimal { coefficient, scale };
        let m = BTreeMap::from([("d".to_owned(), vec![None, Some(v)])]);
        let j = DbMJson::new(m.clone())?;
        assert_eq!(j.serialized_object(), format!(r#"{{"d":[null,{token}]}}"#));
        assert_eq!(j.get()?, Some(m));
        let x = DbXml::new(v)?;
        assert_eq!(x.serialized_object(), format!("<decimal>{token}</decimal>"));
        assert_eq!(x.get()?, Some(v));
    }
    for bad in [
        "null",
        "1e29",
        "79228162514264337593543950336",
        "\"1.2\"",
        "false",
        "[]",
        "{}",
    ] {
        assert!(
            DbMJson::<Decimal>::from_serialized(bad).get().is_err(),
            "{bad}"
        );
    }
    for invalid in [
        Decimal {
            coefficient: high + 1,
            scale: 0,
        },
        Decimal {
            coefficient: 1,
            scale: 29,
        },
    ] {
        assert!(DbMJson::new(invalid).is_err());
        assert!(DbXml::new(invalid).is_err());
    }
    Ok(())
}

#[test]
fn date_kinds_offsets_and_100ns_roundtrip_in_both_serializers() -> Result<()> {
    let t = DateTime(621355968000000100);
    let stamp = DbDateTime {
        value: t,
        utc: true,
    };
    let raw = "1970-01-01T00:00:00.00001";
    let j = DbMJson::new(stamp)?;
    assert_eq!(j.serialized_object(), format!("\"{raw}Z\""));
    assert_eq!(j.get()?, Some(stamp));
    assert_eq!(
        DbXml::new(t)?.serialized_object(),
        format!("<dateTime>{raw}</dateTime>")
    );
    for (offset_minutes, suffix) in [
        (0, "+00:00"),
        (330, "+05:30"),
        (-210, "-03:30"),
        (-840, "-14:00"),
        (840, "+14:00"),
    ] {
        let dto = DateTimeOffset {
            local: t,
            offset_minutes,
        };
        let j = DbMJson::new(dto)?;
        let x = DbXml::new(dto)?;
        assert_eq!(j.serialized_object(), format!("\"{raw}{suffix}\""));
        let xml_suffix = if offset_minutes == 0 { "Z" } else { suffix };
        assert_eq!(
            x.serialized_object(),
            format!("<dateTimeOffset>{raw}{xml_suffix}</dateTimeOffset>")
        );
        assert_eq!(j.get()?, Some(dto));
        assert_eq!(x.get()?, Some(dto));
    }
    for s in [
        "0001-01-01T00:00:00+00:01",
        "1970-01-01T00:00:00",
        "1970-01-01T00:00:00+14:01",
        "9999-12-31T23:59:59-01:00",
        "1900-02-29T00:00:00Z",
        "🐝",
        "",
    ] {
        assert!(
            DbMJson::<DateTimeOffset>::from_serialized(format!("\"{s}\""))
                .get()
                .is_err(),
            "{s}"
        );
    }
    assert!(
        DbXml::new(DateTimeOffset {
            local: DateTime(0),
            offset_minutes: 1
        })
        .is_err()
    );
    assert!(
        DbMJson::new(DateTimeOffset {
            local: DateTime(u64::MAX),
            offset_minutes: -1
        })
        .is_err()
    );
    Ok(())
}

#[test]
fn durations_support_the_full_signed_tick_range() -> Result<()> {
    use dbreeze::utils::biser::TimeSpan;
    for (ticks, wire) in [
        (0, "PT0S"),
        (1, "PT0.0000001S"),
        (-3000000, "-PT0.3S"),
        (i64::MAX, "P10675199DT2H48M5.4775807S"),
        (i64::MIN, "-P10675199DT2H48M5.4775808S"),
        (-864000000000, "-P1D"),
        (600000000, "PT1M"),
    ] {
        let t = TimeSpan(ticks);
        let x = DbXml::new(t)?;
        assert_eq!(
            x.serialized_object(),
            format!("<TimeSpan>{wire}</TimeSpan>")
        );
        assert_eq!(x.get()?, Some(t));
        assert_eq!(DbMJson::new(t)?.get()?, Some(t));
    }
    for s in [
        "P",
        "PT",
        "PT0.00000001S",
        "PT1M2M",
        "P10675199DT2H48M5.4775808S",
        "P18446744073709551615D",
        "P1DT",
    ] {
        assert!(
            DbXml::<TimeSpan>::from_serialized(format!("<TimeSpan>{s}</TimeSpan>"))
                .get()
                .is_err(),
            "{s}"
        );
    }
    Ok(())
}

#[test]
fn nested_bytes_are_base64_and_nested_floats_cannot_turn_into_null() -> Result<()> {
    use std::collections::BTreeMap;
    let values = vec![
        None,
        Some(DbByteArray(vec![])),
        Some(DbByteArray(vec![251, 252, 253])),
    ];
    let j = DbMJson::new(values.clone())?;
    assert_eq!(j.serialized_object(), r#"[null,"","+/z9"]"#);
    assert_eq!(j.get()?, Some(values.clone()));
    let x = DbXml::new(values.clone())?;
    assert!(x.serialized_object().ends_with(r#"<base64Binary xsi:nil="true" /><base64Binary /><base64Binary>+/z9</base64Binary></ArrayOfBase64Binary>"#));
    assert_eq!(x.get()?, Some(values));
    assert!(
        DbMJson::<Vec<DbByteArray>>::from_serialized(r#"["%%%"]"#)
            .get()
            .is_err()
    );
    let dictionary = BTreeMap::from([("x", vec![f64::INFINITY])]);
    assert!(DbMJson::new(dictionary).is_err());
    assert!(DbMJson::new(vec![None, Some(vec![None, Some(f32::NAN)])]).is_err());
    assert!(DbMJson::new((123, Some(f64::NEG_INFINITY))).is_err());
    assert_eq!(
        DbMJson::new((123, Some(0.5f64)))?.serialized_object(),
        "[123,0.5]"
    );
    assert!(DbXml::new('🐝').is_err());
    assert!(DbMJson::new('🐝').is_err());
    assert_eq!(DbXml::new('Ж')?.serialized_object(), "<char>1046</char>");
    Ok(())
}

#[test]
fn xml_string_preserves_wire_and_matches_net8_whitespace_reading() -> Result<()> {
    for (s, expected) in [
        ("<string> </string>", " "),
        ("<string> \t\r\n</string>", " \t\n"),
        ("<string xml:space=\"preserve\"> </string>", " "),
        ("<string>&#32;</string>", " "),
        ("<string><![CDATA[ ]]></string>", " "),
        ("<string>\u{00a0}</string>", "\u{00a0}"),
        ("<string> a\r\n </string>", " a\n "),
    ] {
        let x = DbXml::<String>::from_serialized(s);
        assert_eq!(x.get()?.as_deref(), Some(expected), "{s}");
        assert_eq!(x.encode()?, s.as_bytes());
    }
    let x = DbXml::new(vec![None, Some(42i32)])?;
    assert!(
        x.serialized_object()
            .ends_with(r#"<int xsi:nil="true" /><int>42</int></ArrayOfInt>"#)
    );
    assert_eq!(x.get()?, Some(vec![None, Some(42)]));
    assert!(DbXml::new(None::<i32>).is_err());
    Ok(())
}

#[test]
fn dbxml_preserves_whitespace_at_the_root_and_inside_lists() -> Result<()> {
    use dbreeze::utils::FieldError;
    let text = " \t\r\n\u{00a0}".to_owned();
    let root = DbXml::new(Some(text.clone()))?;
    assert_eq!(
        root.serialized_object(),
        "<string xml:space=\"preserve\"> \t&#xD;\n\u{00a0}</string>"
    );
    assert_eq!(root.get()?, Some(Some(text.clone())));
    let strings = vec![Some(text), Some("\r\r\n\n".into()), Some("".into()), None];
    let list = DbXml::new(strings.clone())?;
    assert!(!list.serialized_object().contains("xml:space"));
    assert_eq!(list.get()?, Some(strings));
    for (value, error) in [
        ("\u{b}", FieldError::Argument),
        ("\u{c}", FieldError::Argument),
        ("abc\u{c}", FieldError::InvalidOperation),
    ] {
        let err = DbXml::new_net8(value.to_owned()).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(error));
    }
    Ok(())
}

#[test]
fn dbxml_dates_keep_seven_time_digits_and_distinguish_legacy_empty_from_nil() -> Result<()> {
    use dbreeze::utils::FieldError;
    let dates = vec![None, Some(DateOnly(737483)), Some(DateOnly(3652058))];
    let xml = DbXml::new(dates.clone())?;
    assert!(xml.serialized_object().ends_with(
        r#"<DateOnly xsi:nil="true" /><DateOnly>2020-02-29</DateOnly><DateOnly>9999-12-31</DateOnly></ArrayOfDateOnly>"#
    ));
    assert_eq!(xml.get()?, Some(dates));
    let times = vec![TimeOnly(0), TimeOnly(1), TimeOnly(863_999_999_999)];
    let xml = DbXml::new(times.clone())?;
    assert!(xml.serialized_object().ends_with(
        "<TimeOnly>00:00:00.0000000</TimeOnly><TimeOnly>00:00:00.0000001</TimeOnly><TimeOnly>23:59:59.9999999</TimeOnly></ArrayOfTimeOnly>"
    ));
    assert_eq!(xml.get()?, Some(times));
    let legacy = DbXml::<Vec<Option<DateOnly>>>::from_serialized(
        r#"<ArrayOfDateOnly xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><DateOnly /><DateOnly xsi:nil="true" /></ArrayOfDateOnly>"#,
    );
    assert_eq!(legacy.get()?, Some(vec![Some(DateOnly(0)), None]));
    assert_eq!(
        DbXml::<Option<TimeOnly>>::from_serialized("<TimeOnly> </TimeOnly>").get_net8()?,
        Some(TimeOnly(0))
    );
    assert_eq!(DbXml::<Option<Vec<TimeOnly>>>::from_serialized(
        r#"<ArrayOfTimeOnly xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:nil="true"/>"#
    ).get_net8()?, None);
    for value in ["2021-02-29", "0000-01-01", "2020-02-29 "] {
        let err = DbXml::<DateOnly>::from_serialized(format!("<DateOnly>{value}</DateOnly>"))
            .get_net8()
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
    }
    for bad in ["<DateOnly/>", "<TimeOnly xmlns=\"urn:test\"/>", "invalid"] {
        let xml = format!("<ArrayOfTimeOnly>{bad}</ArrayOfTimeOnly>");
        assert!(DbXml::<Vec<TimeOnly>>::from_serialized(xml).get().is_err());
    }
    assert!(DbXml::new(TimeOnly(864_000_000_000)).is_err());
    assert!(DbXml::new(DateOnly(3652059)).is_err());
    Ok(())
}

#[test]
fn mjson_calendar_values_keep_their_own_fraction_format() -> Result<()> {
    let dates = vec![DateOnly(0), DateOnly(737483), DateOnly(3652058)];
    let j = DbMJson::new(dates.clone())?;
    assert_eq!(
        j.serialized_object(),
        r#"["0001-01-01","2020-02-29","9999-12-31"]"#
    );
    assert_eq!(j.get()?, Some(dates));
    let times = vec![TimeOnly(0), TimeOnly(1_234_000), TimeOnly(863_999_999_999)];
    let j = DbMJson::new(times.clone())?;
    assert_eq!(
        j.serialized_object(),
        r#"["00:00:00","00:00:00.1234000","23:59:59.9999999"]"#
    );
    assert_eq!(j.get()?, Some(times));
    assert!(DbMJson::new(DateOnly(3652059)).is_err());
    assert!(DbMJson::new(TimeOnly(864_000_000_000)).is_err());
    assert!(
        DbMJson::<DateOnly>::from_serialized(r#""1900-02-29""#)
            .get()
            .is_err()
    );
    assert!(
        DbMJson::<TimeOnly>::from_serialized(r#""24:00:00""#)
            .get()
            .is_err()
    );
    Ok(())
}

#[test]
fn mjson_depth_limit_counts_containers_and_skips_quoted_delimiters() -> Result<()> {
    struct Nested(u8, bool);
    impl serde::Serialize for Nested {
        fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
            if self.0 == 0 {
                if self.1 {
                    [0u8; 0].serialize(s)
                } else {
                    s.serialize_u8(1)
                }
            } else {
                [Nested(self.0 - 1, self.1)].serialize(s)
            }
        }
    }
    let raw = format!("{}1{}", "[".repeat(64), "]".repeat(64));
    assert_eq!(
        DbMJson::new(Nested(63, false))?.serialized_object(),
        &raw[1..raw.len() - 1]
    );
    assert!(DbMJson::new(Nested(64, false)).is_err());
    assert!(DbMJson::new(Nested(65, false)).is_err());
    assert_eq!(
        DbMJson::new(Nested(63, true))?.serialized_object(),
        raw.replace('1', "")
    );
    assert!(DbMJson::new(Nested(64, true)).is_err());
    assert!(
        DbMJson::<serde::de::IgnoredAny>::from_serialized(format!("[{raw}]"))
            .get()
            .is_err()
    );
    assert!(
        DbMJson::<serde::de::IgnoredAny>::from_serialized(raw)
            .get()?
            .is_some()
    );
    let text = "[[\"\\{{{}}".repeat(128);
    assert_eq!(DbMJson::new(text.clone())?.get()?, Some(text));
    assert!(DbMJson::<char>::from_serialized(r#""🐝""#).get().is_err());
    Ok(())
}

#[test]
fn xml_attributes_are_checked_escaped_and_preserved_for_optional_items() -> Result<()> {
    #[derive(Debug, PartialEq, Clone)]
    struct Item(String);
    impl XmlValue for Item {
        const ROOT: &'static str = "Item";
        fn write_attributes(&self, a: &mut XmlAttributes<'_>) -> Result<()> {
            a.write("sku", &self.0)?;
            match self.0.as_str() {
                "duplicate" => a.write("sku", "again"),
                "bad name" => a.write("bad name", ""),
                "xmlns" => a.write("xmlns", ""),
                _ => Ok(()),
            }
        }
        fn write_content(&self, _: &mut String) -> Result<()> {
            Ok(())
        }
        fn read_element(n: XmlElement<'_, '_>) -> Result<Self> {
            Ok(Self(n.attribute("sku").unwrap().to_owned()))
        }
    }
    let item = Item("x\r\n\t\"'&<>Ж".into());
    let x = DbXml::new(Some(item.clone()))?;
    assert!(
        x.serialized_object()
            .ends_with(r#" sku="x&#xD;&#xA;&#x9;&quot;'&amp;&lt;&gt;Ж" />"#)
    );
    assert_eq!(x.get()?, Some(Some(item)));
    for bad in ["duplicate", "bad name", "xmlns", "bad\0"] {
        assert!(DbXml::new(Item(bad.into())).is_err());
    }
    Ok(())
}

#[test]
fn clr_handlers_are_read_at_the_point_of_use() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    use dbreeze::utils::FieldError;
    use std::{any::TypeId, cell::Cell};
    let writes = Cell::new(0);
    let mut codec = Net8CustomSerializator {
        serializator: Some(Box::new(|v| {
            assert_eq!(v.unwrap().downcast_ref::<i32>(), Some(&31));
            writes.set(writes.get() + 1);
            Ok(Some(Utf16String(vec![0xd800, 0x30])))
        })),
        deserializator: Some(Box::new(|s, t| {
            assert_eq!(t, TypeId::of::<Option<i32>>());
            assert_eq!(s, Some([0xd800, 0x30].as_slice()));
            Ok(Some(Box::new(45i32)))
        })),
        ..Default::default()
    };
    let value = Net8DbCustomSerializer::new(Some(&Some(31i32)), &codec)?;
    assert_eq!(value.get(&codec)?, Some(45));
    let bytes = value.encode()?;
    assert_eq!(bytes, "�0".as_bytes());
    assert_eq!(value.serialized_object().unwrap(), [0xd800, 0x30]);
    codec.deserializator = None;
    let err = value.get(&codec).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        DBreezeErrorCode::CustomDeserialization
    );
    codec.deserializator = Some(Box::new(|_, _| Ok(None)));
    assert_eq!(value.get(&codec)?, None);
    assert_eq!(writes.get(), 1);
    let empty = Net8DbCustomSerializer::<i32>::default();
    assert_eq!(empty.get(&codec)?, 0);
    let null = Net8DbCustomSerializer::<i32>::from_serialized(None);
    assert_eq!(
        FieldError::from_io(&null.encode().unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    assert!(null.get(&codec).is_err());
    Ok(())
}

#[test]
fn clr_binary_failure_bypasses_the_custom_text_error_wrapper() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut types = Net8DataTypesConvertor::default();
    let codec = Net8CustomSerializator {
        byte_array_serializator: Some(Box::new(|_| Err(FieldError::Format.into()))),
        byte_array_deserializator: Some(Box::new(|_, _| Ok(Some(Box::new(5i32))))),
        ..Default::default()
    };
    assert_eq!(
        types.convert_back_with_codec::<i32>(Some(&[128, 0, 0, 7]), &codec)?,
        7
    );
    assert_eq!(types.convert_back_with_codec::<i32>(None, &codec)?, 0);
    assert_eq!(
        FieldError::from_io(
            &types
                .convert_value_with_codec(Some(&Some(Guid([1; 16]))), &codec)
                .unwrap_err()
        ),
        Some(FieldError::Format)
    );
    types.initialize()?;
    let b = types.convert_value_with_codec(Some(&7i32), &codec)?;
    assert_eq!(
        types.convert_back_with_codec::<i32>(b.as_deref(), &codec)?,
        7
    );
    let err = types
        .convert_back_with_codec::<Option<Guid>>(Some(&[]), &codec)
        .unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::InvalidCast));
    assert_eq!(types.convert_key(Some(&7i32))?, b);
    assert_eq!(
        types.convert_back_with_codec::<i32>(b.as_deref(), &codec)?,
        7
    );
    Ok(())
}

#[test]
fn custom_reference_can_roundtrip_through_a_table() -> Result<()> {
    #[derive(Debug, PartialEq)]
    struct Ref(u16);
    let codec = Net8CustomSerializator {
        serializator: Some(Box::new(|v| {
            Ok(v.map(|v| Utf16String(vec![v.downcast_ref::<Ref>().unwrap().0])))
        })),
        deserializator: Some(Box::new(|s, t| {
            assert_eq!(t, std::any::TypeId::of::<Ref>());
            Ok(s.map(|s| Box::new(Ref(s[0])) as DbObject))
        })),
        ..Default::default()
    };
    let db = dbreeze::DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        let w = Net8DbCustomSerializer::<Ref>::from_object(Some(&Ref(312)), &codec)?;
        tx.insert("wrappers", 3i32, w)?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let w = tx
        .select::<_, Net8DbCustomSerializer<Ref>>("wrappers", 3i32)?
        .value()?
        .unwrap();
    assert_eq!(w.get_reference(&codec)?, Some(Ref(312)));
    Ok(())
}

#[test]
fn xml_string_boundaries_follow_xml_serializer() -> Result<()> {
    use dbreeze::utils::FieldError;
    for (wire, expected) in [
        ("<string>&#32;</string>", " "),
        ("<string>&#x20;</string>", " "),
        ("<string xml:space=\"preserve\">&#x20;</string>", " "),
        ("<string> <![CDATA[ ]]> </string>", "   "),
        ("<string>\r&#13;<![CDATA[\r]]>&amp;</string>", "\n\r\n&"),
        (
            "<string lang=\"a>b\">a&#x20; <![CDATA[ ]]>z</string>",
            "a   z",
        ),
    ] {
        let value = DbXml::<Option<String>>::from_serialized(wire);
        assert_eq!(value.get_net8()?.as_deref(), Some(expected), "{wire}");
        assert_eq!(value.serialized_object(), wire);
    }
    let invalid = DbXml::<String>::from_serialized("<string>a<!--comment-->b</string>");
    assert_eq!(
        FieldError::from_io(&invalid.get_net8().unwrap_err()),
        Some(FieldError::InvalidOperation)
    );
    assert_eq!(
        DbXml::<f64>::new_net8(f64::NAN)?.get_net8()?.to_bits(),
        0xfff8000000000000
    );
    assert_eq!(
        DbXml::<f32>::new_net8(f32::NAN)?.get_net8()?.to_bits(),
        0xffc00000
    );
    Ok(())
}

#[test]
fn wrapper_defaults_and_nullable_text_are_distinct() -> Result<()> {
    use dbreeze::utils::FieldError;
    assert_eq!(DbMJson::<i32>::default().get_net8()?, 0);
    assert_eq!(DbXml::<i32>::default().get_net8()?, 0);
    assert_eq!(DbMJson::from_utf16(None)?.serialized_object(), "null");
    assert_eq!(
        DbMJson::from_utf16(Some(&[]))?.get_net8()?,
        Some(String::new())
    );
    assert_eq!(
        DbMJson::from_utf16(Some(&[0xdfff]))?.get_net8()?.as_deref(),
        Some("�")
    );
    assert_eq!(
        FieldError::from_io(&DbXml::from_utf16(None).unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    assert!(JsonSerializator::deserialize_mjson_net8::<Option<i32>>(None).is_err());
    assert!(JsonSerializator::deserialize_mjson_net8::<i32>(Some(&[])).is_err());
    Ok(())
}
