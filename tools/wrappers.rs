use dbreeze::utils::biser::TimeSpan;
use dbreeze::{DBreezeEngine, Result, Scan, data_types::*};
const TABLE: &str = "wrapped";
struct WireOrder {
    id: i32,
    customer: String,
    date: DbDateTime,
    items: Items,
}
struct Items(Vec<Item>);
struct Item {
    sku: String,
    product: String,
    quantity: i32,
    price: Decimal,
}
fn member<T: XmlValue>(node: XmlElement<'_, '_>, name: &str) -> Result<T> {
    T::read_element(
        node.children()
            .find(|n| n.has_tag_name(name))
            .ok_or_else(|| std::io::Error::other(format!("missing {name}")))?,
    )
}
impl XmlValue for WireOrder {
    const ROOT: &'static str = "Order";
    fn write_attributes(&self, a: &mut XmlAttributes<'_>) -> Result<()> {
        a.write("id", &self.id.to_string())
    }
    fn write_content(&self, out: &mut String) -> Result<()> {
        XmlSerializator::element("CustomerName", &self.customer, out)?;
        XmlSerializator::element("OrderDate", &self.date, out)?;
        XmlSerializator::element("Items", &self.items, out)
    }
    fn read_element(n: XmlElement<'_, '_>) -> Result<Self> {
        Ok(Self {
            id: n
                .attribute("id")
                .unwrap_or_default()
                .parse()
                .map_err(std::io::Error::other)?,
            customer: member(n, "CustomerName")?,
            date: member(n, "OrderDate")?,
            items: member(n, "Items")?,
        })
    }
}
impl XmlValue for Items {
    const ROOT: &'static str = "Items";
    fn write_content(&self, out: &mut String) -> Result<()> {
        for item in &self.0 {
            XmlSerializator::element("Item", item, out)?;
        }
        Ok(())
    }
    fn read_element(n: XmlElement<'_, '_>) -> Result<Self> {
        n.children()
            .filter(|x| x.has_tag_name("Item"))
            .map(Item::read_element)
            .collect::<Result<Vec<Item>>>()
            .map(Self)
    }
}
impl XmlValue for Item {
    const ROOT: &'static str = "Item";
    fn write_attributes(&self, a: &mut XmlAttributes<'_>) -> Result<()> {
        a.write("sku", &self.sku)
    }
    fn write_content(&self, out: &mut String) -> Result<()> {
        XmlSerializator::element("ProductName", &self.product, out)?;
        XmlSerializator::element("Quantity", &self.quantity, out)?;
        XmlSerializator::element("Price", &self.price, out)
    }
    fn read_element(n: XmlElement<'_, '_>) -> Result<Self> {
        Ok(Self {
            sku: n
                .attribute("sku")
                .ok_or_else(|| std::io::Error::other("missing sku"))?
                .to_owned(),
            product: member(n, "ProductName")?,
            quantity: member(n, "Quantity")?,
            price: member(n, "Price")?,
        })
    }
}

fn direct(codec: &CustomSerializator<i32>) -> Result<()> {
    use dbreeze::utils::{BytesProcessing as B, StringProcessing as S};
    for b in [
        None,
        Some(&[][..]),
        Some(&[0]),
        Some(&[255]),
        Some(&[0, 216, 1]),
        Some(&[0, 216, 0, 220]),
        Some(&[0xf0, 0x9f, 0x90, 0x9d]),
        Some(&[0xf0, 0x9f, 0x90]),
        Some(&[0xed, 0xa0, 0x80]),
        Some(&[0xc1, 0x81]),
    ] {
        assert_eq!(
            DataTypesConvertor::convert_back::<String>(b)?,
            b.map(S::utf8_string)
        );
        macro_rules! field {
            ($t:ty,$decoder:expr) => {{
                let mut value = DataTypesConvertor::convert_back::<$t>(b)?;
                assert_eq!(value.as_ref().map(ToString::to_string), b.map($decoder));
                let hex = value
                    .as_ref()
                    .map_or_else(|| "null".to_owned(), |v| B::to_hex(&v.get_bytes()));
                if let Some(v) = value.as_mut() {
                    v.set("Å🐝");
                    assert_eq!(v.get(), "Å🐝");
                }
                hex
            }};
        }
        println!(
            "text {} {} {}",
            field!(DbAscii, S::ascii_string),
            field!(DbUtf8, S::utf8_string),
            field!(DbUnicode, S::unicode_string)
        );
    }
    for id in [i32::MIN, 0, i32::MAX] {
        let w = DbCustomSerializer::new(id, codec)?;
        let text = codec.serialize_custom(&id)?;
        assert_eq!(w.serialized_object(), text);
        assert_eq!(codec.deserialize_custom(&text)?, id);
        println!("custom {text}");
    }
    for value in [None, Some(""), Some("Ж🐝"), Some("<+\\\r\n")] {
        let wire = JsonSerializator::serialize_mjson(&value)?;
        assert_eq!(
            JsonSerializator::deserialize_mjson::<Option<String>>(&wire)?.as_deref(),
            value
        );
        println!("json {wire}");
    }
    assert!(codec.deserialize_custom("id=bad").is_err());
    Ok(())
}
fn clr_rows(db: &DBreezeEngine, mode: &str) -> Result<()> {
    use dbreeze::{Decode, Key, Transaction, utils::BytesProcessing};
    const VALUES: &str = "clr-values";
    let input: [Option<&[u16]>; 12] = [
        None,
        Some(&[]),
        Some(&[0]),
        Some(&[65, 0x416, 0xd83d, 0xdc1d]),
        Some(&[0xd800]),
        Some(&[0xdc00]),
        Some(&[0xfffd]),
        Some(&[0xd801, 0xdfff]),
        Some(&[97, 0xd800, 98]),
        Some(&[0xdfff, 0xdc00, 0xd800]),
        Some(&[0xfeff, 0, 90]),
        Some(&[97, 98, 99, 100]),
    ];
    let units = [
        0, 65, 0x416, 128, 0x7ff, 0x800, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xfffd, 0xffff,
    ];
    if mode != "clr-read" {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&[VALUES, "chars", "ascii", "utf8", "utf16", "string"])?;
        let edit = mode == "clr-edit";
        for i in 0..input.len() {
            if edit && i % 3 == 2 {
                continue;
            }
            let key = 10 * i as i32;
            let source = if edit { input.len() - 1 - i } else { i };
            let s = input[source];
            let unit = Utf16Unit(units[source]);
            let ascii = DbText::<DbAscii>::new(s.map(<[u16]>::to_vec));
            let utf8 = DbText::<DbUtf8>::new(s.map(<[u16]>::to_vec));
            let utf16 = DbText::<DbUnicode>::new(s.map(<[u16]>::to_vec));
            tx.insert(VALUES, key, &ascii)?;
            tx.insert(VALUES, key + 1, &utf8)?;
            tx.insert(VALUES, key + 2, &utf16)?;
            if let Some(raw) = s {
                tx.insert(VALUES, key + 3, Utf16String(raw.to_vec()))?;
            } else {
                tx.insert_null(VALUES, key + 3)?;
            }
            tx.insert(VALUES, key + 4, unit)?;
            tx.insert(VALUES, key + 5, s.map(|_| unit))?;
            tx.insert("chars", unit, i as i32)?;
            if let Some(value) = s.filter(|v| !v.is_empty()) {
                tx.insert("ascii", ascii, i as i32)?;
                tx.insert("utf8", utf8, i as i32)?;
                tx.insert("utf16", utf16, i as i32)?;
                tx.insert("string", Utf16String(value.to_vec()), i as i32)?;
            }
        }
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    fn show(units: &[u16]) -> String {
        use std::fmt::Write;
        let mut s = String::from("[");
        for u in units {
            write!(s, "{u:04X}").unwrap();
        }
        s.push(']');
        s
    }
    fn text<E: DbTextEncoding>(r: &Transaction<'_>, k: i32) -> Result<Option<String>> {
        Ok(r.select::<_, DbText<E>>(VALUES, k)?
            .value()?
            .and_then(|v| v.get().map(show)))
    }
    for row in tx.scan::<i32, Vec<u8>>(VALUES, Scan::default())? {
        let row = row?;
        let key = row.key;
        let decoded = match key % 10 {
            0 => text::<DbAscii>(&tx, key)?,
            1 => text::<DbUtf8>(&tx, key)?,
            2 => text::<DbUnicode>(&tx, key)?,
            3 => tx
                .select::<_, Utf16String>(VALUES, key)?
                .value()?
                .map(|s| show(&s.0)),
            4 => tx
                .select::<_, Utf16Unit>(VALUES, key)?
                .value()?
                .map(|u| show(&[u.0])),
            _ => tx
                .select::<_, Option<Utf16Unit>>(VALUES, key)?
                .value()?
                .flatten()
                .map(|u| show(&[u.0])),
        };
        let hex = row
            .value()?
            .as_deref()
            .map_or_else(|| "null".to_owned(), BytesProcessing::to_hex);
        println!(
            "record {key} {hex} {}",
            decoded.as_deref().unwrap_or("null")
        );
    }
    fn keys<K: Key + Decode>(
        tx: &Transaction<'_>,
        table: &str,
        read: impl Fn(&K) -> String,
    ) -> Result<()> {
        for row in tx.scan::<K, i32>(table, Scan::default())? {
            let row = row?;
            let value = row.value()?.unwrap();
            assert_eq!(tx.select::<_, i32>(table, &row.key)?.value()?, Some(value));
            println!("key {table} {} {value}", read(&row.key));
        }
        Ok(())
    }
    keys::<Utf16Unit>(&tx, "chars", |u| show(&[u.0]))?;
    keys::<DbText<DbAscii>>(&tx, "ascii", |v| show(v.get().unwrap()))?;
    keys::<DbText<DbUtf8>>(&tx, "utf8", |v| show(v.get().unwrap()))?;
    keys::<DbText<DbUnicode>>(&tx, "utf16", |v| show(v.get().unwrap()))?;
    keys::<Utf16String>(&tx, "string", |s| show(&s.0))
}

// Typed contract for the original DbXmlMemberTests.XmlAppointment model.
struct Appointment {
    id: i32,
    day: DateOnly,
    clock: Option<TimeOnly>,
    title: Option<String>,
    days: Vec<Option<DateOnly>>,
    skip: Option<DateOnly>,
}
impl XmlValue for Appointment {
    const ROOT: &'static str = "appointment";
    fn write_attributes(&self, attrs: &mut XmlAttributes<'_>) -> Result<()> {
        attrs.write("id", &self.id.to_string())
    }
    fn write_content(&self, out: &mut String) -> Result<()> {
        XmlSerializator::element("day", &self.day, out)?;
        XmlSerializator::element("Clock", &self.clock, out)?;
        if let Some(title) = &self.title {
            XmlSerializator::element("Title", title, out)?;
        }
        out.push_str("<dates>");
        for day in &self.days {
            XmlSerializator::element("d", day, out)?;
        }
        out.push_str("</dates>");
        if let Some(day) = self.skip {
            XmlSerializator::element("Skip", &day, out)?;
        }
        Ok(())
    }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        let mut item = Self {
            id: node
                .attribute("id")
                .unwrap_or("0")
                .parse()
                .map_err(std::io::Error::other)?,
            day: DateOnly(723243),
            clock: None,
            title: None,
            days: vec![],
            skip: None,
        };
        for child in node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "day" => item.day = DateOnly::read_element(child)?,
                "Clock" => item.clock = Option::<TimeOnly>::read_element(child)?,
                "Title" => item.title = Some(String::read_element(child)?),
                "dates" => {
                    item.days = child
                        .children()
                        .filter(|n| n.has_tag_name("d"))
                        .map(Option::<DateOnly>::read_element)
                        .collect::<Result<_>>()?;
                }
                "Skip" => item.skip = Some(DateOnly::read_element(child)?),
                _ => {}
            }
        }
        Ok(item)
    }
}

fn calendar(db: &DBreezeEngine, phase: &str) -> Result<()> {
    use dbreeze::utils::BytesProcessing;
    if phase == "inputs" {
        for value in [
            "",
            " \t",
            "0001-01-01",
            "2020-02-29",
            "1900-02-29",
            " 2020-02-29 ",
            "23:59:59",
            "23:59:59.1",
            "23:59:59.9999999",
            "24:00:00.0000000",
            "00:00:00.0000001",
            "00:00:00.00000000",
        ] {
            fn read<T: XmlValue>(value: &str) -> Result<()> {
                let xml = format!("<{0}>{value}</{0}>", T::ROOT);
                match XmlSerializator::deserialize_xml::<T>(&xml) {
                    Ok(parsed) => println!("{}", XmlSerializator::serialize_xml(&parsed)?),
                    Err(_) => println!("invalid"),
                }
                Ok(())
            }
            read::<DateOnly>(value)?;
            read::<TimeOnly>(value)?;
        }
        return Ok(());
    }
    const T: &str = "appointments";
    let mut tx = db.get_transaction()?;
    let leap = DateOnly(737483);
    let days = vec![Some(leap), None, Some(DateOnly(3652058))];
    let times = vec![Some(TimeOnly(0)), None, Some(TimeOnly(863_999_999_999))];
    let dates = vec![None, Some(leap), Some(DateOnly(0))];
    if phase == "seed" {
        tx.insert(
            T,
            1,
            DbXml::new(Appointment {
                id: 71,
                day: leap,
                clock: Some(TimeOnly(1)),
                title: Some(" \t\r\n".into()),
                days: days.clone(),
                skip: None,
            })?,
        )?;
        tx.insert(T, 2, "<appointment id=\"2\" />")?;
        tx.insert(T, 3, "<appointment id=\"3\"><day /><Clock /></appointment>")?;
        tx.insert(T, 4, DbXml::new(times.clone())?)?;
        tx.insert(T, 5, DbXml::new(dates.clone())?)?;
        tx.commit()?;
    }
    let read = |id: i32| -> Result<Appointment> {
        Ok(tx
            .select::<_, DbXml<Appointment>>(T, id)?
            .value()?
            .unwrap()
            .get()?
            .unwrap())
    };
    let mut item = read(1)?;
    let done = phase == "check";
    assert_eq!(item.id, 71);
    assert_eq!(item.day, leap);
    assert_eq!(item.title.as_deref(), Some(" \t\r\n"));
    assert_eq!(item.clock, (!done).then_some(TimeOnly(1)));
    assert_eq!(item.skip, done.then_some(leap));
    assert_eq!(item.days, days);
    assert_eq!(read(2)?.day, DateOnly(723243));
    let old = read(3)?;
    assert_eq!(old.day, DateOnly(0));
    assert_eq!(old.clock, Some(TimeOnly(0)));
    assert_eq!(
        tx.select::<_, DbXml<Vec<Option<TimeOnly>>>>(T, 4)?
            .value()?
            .unwrap()
            .get()?,
        Some(times)
    );
    assert_eq!(
        tx.select::<_, DbXml<Vec<Option<DateOnly>>>>(T, 5)?
            .value()?
            .unwrap()
            .get()?,
        Some(dates)
    );
    if phase == "edit" {
        item.clock = None;
        item.skip = Some(leap);
        tx.insert(T, 1, DbXml::new(item)?)?;
        tx.commit()?;
    }
    for id in 1..=5 {
        println!(
            "{}",
            BytesProcessing::to_hex(&tx.select::<_, Vec<u8>>(T, id)?.value()?.unwrap())
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let e = DBreezeEngine::open(&args[2])?;
    if let Some(phase) = mode.strip_prefix("calendar-") {
        return calendar(&e, phase);
    }
    if mode.starts_with("clr-") {
        return clr_rows(&e, mode);
    }
    let codec = CustomSerializator::<i32> {
        serializator: Some(|id| Ok(format!("id={id}"))),
        deserializator: Some(|s| {
            s.strip_prefix("id=")
                .unwrap()
                .parse()
                .map_err(std::io::Error::other)
        }),
        byte_array_serializator: Some(|id| Ok(id.to_le_bytes().to_vec())),
        byte_array_deserializator: Some(|b| Ok(i32::from_le_bytes(b.try_into().unwrap()))),
    };
    direct(&codec)?;
    if matches!(mode, "create" | "extend") {
        let mut t = e.get_transaction()?;
        macro_rules! pair {
            ($id:expr,$v:expr) => {{
                let input = $v;
                t.insert(TABLE, $id, DbMJson::new(input.clone())?)?;
                t.insert(TABLE, $id + 100, DbXml::new(input)?)?;
            }};
        }
        let guid = Guid([3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15]);
        let max = (1i128 << 96) - 1;
        let last = 3155378975999999999;
        let dec = |coefficient, scale| Decimal { coefficient, scale };
        let epoch = 621355968000000000u64;
        let utc = |n: u64| DbDateTime {
            value: DateTime(epoch + n),
            utc: true,
        };
        let zone = |n: u64, offset_minutes| DateTimeOffset {
            local: DateTime(epoch + n),
            offset_minutes,
        };
        if mode == "create" {
            pair!(1, "<> \r\n & +=' \" \u{60} / Ж 🐝\t".to_owned());
            pair!(2, String::new());
            pair!(3, -42i32);
            pair!(4, 1.25E21f64);
            pair!(5, -1.02E-7f32);
            pair!(6, true);
            pair!(
                7,
                vec![
                    Some("hello".to_string()),
                    Some("".into()),
                    Some("Привет<42>".into()),
                    None,
                    Some("A\r\nx".into())
                ]
            );
            pair!(8, vec![-1i32, 2]);
            pair!(9, Vec::<String>::new());
            pair!(10, vec![251u8, 252, 253]);
            pair!(11, vec![1.2f32, 1e9, -1e-8, -0.0]);
            pair!(12, vec![1.2f64, 1e17, -1e-8, -0.0]);
            t.insert(
                TABLE,
                13,
                DbMJson::new((0..128).map(|c| c as u8 as char).collect::<String>())?,
            )?;
            t.insert(TABLE, 14, DbCustomSerializer::new(-23, &codec)?)?;
            t.insert(TABLE, 15, codec.serialize_bytes(&-250)?)?;
            t.insert(TABLE, 16, DbMJson::<String>::default())?;
            t.insert(TABLE, 17, DbXml::<String>::default())?;
            t.insert(TABLE, 18, DbCustomSerializer::<i32>::default())?;
            t.insert(TABLE, 19, DbAscii::new("AЯ🐝"))?;
            t.insert(TABLE, 20, DbUtf8::new("AЯ🐝"))?;
            t.insert(TABLE, 21, DbUnicode::new("AЯ🐝"))?;
            t.insert(TABLE, 43, DbMJson::new(None::<Vec<u8>>)?)?;
            t.insert(TABLE, 44, DbMJson::new(Some(Vec::<u8>::new()))?)?;
            t.insert(TABLE, 45, DbMJson::new(Some(vec![251u8, 252, 253]))?)?;
            pair!(46, guid);
            pair!(47, dec(-123400, 4));
            pair!(48, DateTime(0));
            pair!(49, 'Ж');
            pair!(50, TimeSpan(i64::MIN));
            pair!(51, zone(0, 0));
            pair!(52, utc(0));
            pair!(53, vec![Some(guid), None, Some(Guid([0; 16]))]);
            pair!(
                54,
                vec![
                    Some(dec(-max, 0)),
                    None,
                    Some(dec(0, 5)),
                    Some(dec(1, 28)),
                    Some(dec(max, 0))
                ]
            );
            pair!(
                55,
                vec![
                    Some(utc(1)),
                    None,
                    Some(DbDateTime {
                        value: DateTime(last),
                        utc: false
                    }),
                    Some(DbDateTime {
                        value: DateTime(0),
                        utc: false
                    })
                ]
            );
            pair!(
                56,
                vec![
                    Some(TimeSpan(i64::MIN)),
                    Some(TimeSpan(0)),
                    None,
                    Some(TimeSpan(-864000000000)),
                    Some(TimeSpan(600000000)),
                    Some(TimeSpan(1234000)),
                    Some(TimeSpan(i64::MAX))
                ]
            );
            pair!(
                57,
                vec![
                    Some(zone(0, -210)),
                    None,
                    Some(DateTimeOffset {
                        local: DateTime(0),
                        offset_minutes: 0
                    }),
                    Some(DateTimeOffset {
                        local: DateTime(last),
                        offset_minutes: 0
                    })
                ]
            );
            pair!(
                58,
                vec![
                    None,
                    Some(DbByteArray(vec![])),
                    Some(DbByteArray(vec![251, 252, 253])),
                    Some(DbByteArray(vec![255]))
                ]
            );
            pair!(
                59,
                vec![
                    Some('+'),
                    None,
                    Some('A'),
                    Some('Ж'),
                    Some('\0'),
                    Some('\u{ffff}')
                ]
            );
            pair!(60, vec![Some(true), None, Some(false)]);
            pair!(61, Some(42i32));
            pair!(62, vec![Some(i8::MIN), None, Some(0), Some(i8::MAX)]);
            pair!(63, vec![Some(u8::MIN), None, Some(0), Some(u8::MAX)]);
            pair!(64, vec![Some(i16::MIN), None, Some(0), Some(i16::MAX)]);
            pair!(65, vec![Some(u16::MIN), None, Some(0), Some(u16::MAX)]);
            pair!(66, vec![Some(i32::MIN), None, Some(0), Some(i32::MAX)]);
            pair!(67, vec![Some(u32::MIN), None, Some(0), Some(u32::MAX)]);
            pair!(68, vec![Some(i64::MIN), None, Some(0), Some(i64::MAX)]);
            pair!(69, vec![Some(u64::MIN), None, Some(0), Some(u64::MAX)]);
            pair!(70, vec![Some(f32::MIN), None, Some(0.0), Some(f32::MAX)]);
            pair!(71, vec![Some(f64::MIN), None, Some(0.0), Some(f64::MAX)]);
            t.insert(
                TABLE,
                172,
                DbXml::new(vec![
                    Some(f64::NEG_INFINITY),
                    None,
                    Some(f64::NAN),
                    Some(f64::INFINITY),
                ])?,
            )?;
            t.insert(
                TABLE,
                173,
                DbXml::new(vec![
                    Some(f32::NAN),
                    None,
                    Some(f32::NEG_INFINITY),
                    Some(f32::INFINITY),
                ])?,
            )?;
            t.insert(TABLE, 74, DbXml::new(" \t\r\n".to_owned())?)?;
            t.insert(TABLE, 75, DbXml::new(DateOnly(737483))?)?;
            t.insert(TABLE, 76, DbXml::new(TimeOnly(863_999_999_999))?)?;
            t.insert(TABLE, 77, DbMJson::new(DateOnly(737483))?)?;
            t.insert(TABLE, 78, DbMJson::new(TimeOnly(863_999_999_999))?)?;
            t.insert(
                TABLE,
                79,
                DbXml::new(vec![
                    Some(" ".to_owned()),
                    Some(" \tx \t".to_owned()),
                    Some("\u{00a0}".to_owned()),
                    None,
                ])?,
            )?;
            let mut key = 22;
            for b in [
                &[255u8][..],
                &[0, 216, 1],
                &[0, 216],
                &[0, 220],
                &[0, 216, 0, 216],
                &[255, 254, 1],
                &[0, 0],
            ] {
                t.insert(TABLE, key, DbUtf8::from_bytes(b))?;
                t.insert(TABLE, key + 1, DbAscii::from_bytes(b))?;
                t.insert(TABLE, key + 2, DbUnicode::from_bytes(b))?;
                key += 3;
            }
        } else {
            pair!(46, Guid([0; 16]));
            pair!(47, dec(max, 0));
            pair!(48, DateTime(last));
            pair!(49, '+');
            pair!(50, TimeSpan(i64::MAX));
            pair!(51, zone(123400, 330));
            pair!(52, utc(100));
            pair!(54, vec![None, Some(dec(1000, 3))]);
            pair!(
                58,
                vec![Some(DbByteArray(vec![])), Some(DbByteArray(vec![0])), None]
            );
            pair!(1, "updated\r\n🐝".to_string());
            pair!(8, vec![i32::MIN, 0, i32::MAX]);
            t.insert(TABLE, 43, DbMJson::new(Some(vec![0u8]))?)?;
            t.insert(TABLE, 45, DbMJson::new(None::<Vec<u8>>)?)?;
            t.insert(TABLE, 14, DbCustomSerializer::new(55, &codec)?)?;
            t.insert(TABLE, 15, codec.serialize_bytes(&i32::MAX)?)?;
        }
        let mut order = WireOrder {
            id: if mode == "create" { 17 } else { -42 },
            customer: "Żółw <🐝>".into(),
            date: utc(100),
            items: Items(vec![]),
        };
        if mode == "create" {
            order.items.0.push(Item {
                sku: "x\r\n\t\"'&<>Ж".into(),
                product: "A&B".into(),
                quantity: 1,
                price: dec(2340, 2),
            });
            order.items.0.push(Item {
                sku: String::new(),
                product: String::new(),
                quantity: 5,
                price: dec(max, 0),
            });
        }
        t.insert(TABLE, 180, DbXml::new(order)?)?;
        t.commit()?;
    }
    let tx = e.get_transaction()?;
    macro_rules! verify {
        ($id:literal,$ty:ty) => {{
            let j = tx
                .select::<i32, DbMJson<$ty>>(TABLE, $id)?
                .value()?
                .unwrap();
            let x = tx
                .select::<i32, DbXml<$ty>>(TABLE, $id + 100)?
                .value()?
                .unwrap();
            assert_eq!(DbMJson::new(j.get()?.unwrap())?, j);
            assert_eq!(DbXml::new(x.get()?.unwrap())?, x);
        }};
    }
    verify!(1, String);
    verify!(2, String);
    verify!(3, i32);
    verify!(4, f64);
    verify!(5, f32);
    verify!(6, bool);
    verify!(7, Vec<Option<String>>);
    verify!(8, Vec<i32>);
    verify!(9, Vec<String>);
    verify!(10, Vec<u8>);
    verify!(11, Vec<f32>);
    verify!(12, Vec<f64>);
    verify!(46, Guid);
    verify!(47, Decimal);
    verify!(48, DateTime);
    verify!(49, char);
    verify!(50, TimeSpan);
    verify!(51, DateTimeOffset);
    verify!(52, DbDateTime);
    verify!(53, Vec<Option<Guid>>);
    verify!(54, Vec<Option<Decimal>>);
    verify!(55, Vec<Option<DbDateTime>>);
    verify!(56, Vec<Option<TimeSpan>>);
    verify!(57, Vec<Option<DateTimeOffset>>);
    verify!(58, Vec<Option<DbByteArray>>);
    verify!(59, Vec<Option<char>>);
    verify!(60, Vec<Option<bool>>);
    verify!(61, Option<i32>);
    verify!(62, Vec<Option<i8>>);
    verify!(63, Vec<Option<u8>>);
    verify!(64, Vec<Option<i16>>);
    verify!(65, Vec<Option<u16>>);
    verify!(66, Vec<Option<i32>>);
    verify!(67, Vec<Option<u32>>);
    verify!(68, Vec<Option<i64>>);
    verify!(69, Vec<Option<u64>>);
    verify!(70, Vec<Option<f32>>);
    verify!(71, Vec<Option<f64>>);
    macro_rules! special {
        ($id:literal,$ty:ty) => {{
            let x = tx
                .select::<i32, DbXml<Vec<Option<$ty>>>>(TABLE, $id)?
                .value()?
                .unwrap();
            assert_eq!(DbXml::new(x.get()?.unwrap())?, x);
        }};
    }
    special!(172, f64);
    special!(173, f32);
    assert_eq!(
        tx.select::<_, DbXml<String>>(TABLE, 74)?
            .value()?
            .unwrap()
            .get()?
            .as_deref(),
        Some(" \t\r\n")
    );
    assert_eq!(
        tx.select::<_, DbXml<DateOnly>>(TABLE, 75)?
            .value()?
            .unwrap()
            .get()?,
        Some(DateOnly(737483))
    );
    assert_eq!(
        tx.select::<_, DbXml<TimeOnly>>(TABLE, 76)?
            .value()?
            .unwrap()
            .get()?,
        Some(TimeOnly(863_999_999_999))
    );
    assert_eq!(
        tx.select::<_, DbMJson<DateOnly>>(TABLE, 77)?
            .value()?
            .unwrap()
            .get()?,
        Some(DateOnly(737483))
    );
    assert_eq!(
        tx.select::<_, DbMJson<TimeOnly>>(TABLE, 78)?
            .value()?
            .unwrap()
            .get()?,
        Some(TimeOnly(863_999_999_999))
    );
    let words = tx
        .select::<_, DbXml<Vec<Option<String>>>>(TABLE, 79)?
        .value()?
        .unwrap()
        .get()?
        .unwrap();
    assert_eq!(
        words,
        vec![
            Some(" ".into()),
            Some(" \tx \t".into()),
            Some("\u{00a0}".into()),
            None
        ]
    );
    let order = tx
        .select::<i32, DbXml<WireOrder>>(TABLE, 180)?
        .value()?
        .unwrap();
    let parsed = order.get()?.unwrap();
    assert_eq!(parsed.items.0.len(), if mode == "create" { 2 } else { 0 });
    assert_eq!(
        DbXml::new(parsed)?.serialized_object(),
        order.serialized_object()
    );
    let custom = tx
        .select::<_, DbCustomSerializer<i32>>(TABLE, 14)?
        .value()?
        .unwrap()
        .get(&codec)?
        .unwrap();
    for id in [43, 44, 45] {
        let m = tx
            .select::<_, DbMJson<Option<Vec<u8>>>>(TABLE, id)?
            .value()?
            .unwrap();
        assert_eq!(
            JsonSerializator::serialize_mjson(&m.get()?.unwrap())?,
            m.serialized_object()
        );
    }
    let binary = codec.deserialize_bytes(&tx.select::<_, Vec<u8>>(TABLE, 15)?.value()?.unwrap())?;
    assert!(
        tx.select::<_, DbMJson<String>>(TABLE, 16)?
            .value()?
            .unwrap()
            .get()?
            .is_none()
    );
    assert!(
        tx.select::<_, DbXml<String>>(TABLE, 17)?
            .value()?
            .unwrap()
            .get()?
            .is_none()
    );
    assert!(
        tx.select::<_, DbCustomSerializer<i32>>(TABLE, 18)?
            .value()?
            .unwrap()
            .get(&codec)?
            .is_none()
    );
    for r in tx.scan::<i32, Vec<u8>>(TABLE, Scan::default())? {
        let r = r?;
        print!("{} ", r.key);
        for b in r.value()?.unwrap() {
            print!("{b:02X}");
        }
        println!();
    }
    println!("stamp {custom} {binary}");
    Ok(())
}
