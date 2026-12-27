use dbreeze::{data_types::*, *};
use std::fmt::Write;

fn hex(bytes: Option<&[u8]>) -> String {
    match bytes {
        None => "null".into(),
        Some([]) => "empty".into(),
        Some(data) => data.iter().map(|b| format!("{b:02X}")).collect(),
    }
}

fn emit<T: Encode + Decode>(
    tx: &mut Transaction<'_>,
    report: &mut String,
    name: &str,
    value: T,
    key: bool,
) -> Result<()> {
    let key_bytes = if key {
        hex(Some(&value.encode()?))
    } else {
        "-".into()
    };
    tx.insert("scalars", name, &value)?;
    let row = tx.select::<_, T>("scalars", name)?;
    assert!(row.exists(), "{name}");
    let payload = row.value_bytes()?;
    assert_eq!(payload, value.encode_value()?.as_deref(), "{name}");
    let restored = match row.value()? {
        Some(decoded) => decoded.encode_value()?,
        None => None,
    };
    writeln!(
        report,
        "{name} {key_bytes} {} {}",
        hex(payload),
        hex(restored.as_deref())
    )
    .unwrap();
    Ok(())
}

#[test]
fn nullable_collection_and_sorter_values_preserve_row_presence() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["parent", "values", "sorted"])?;
    let rows = [(1, None), (2, Some(0i32)), (3, Some(-1))];
    tx.insert_dictionary("values", None, rows, true)?;
    tx.insert_table("parent", 1, 0)?
        .insert_dictionary(rows, true)?;
    tx.insert_random_key_sorter("sorted", 1, Some(1i32))?;
    tx.remove_random_key_sorter("sorted", 1)?;
    tx.insert_random_key_sorter("sorted", 1, None::<i32>)?;
    tx.insert_random_key_sorter("sorted", 2, None::<i32>)?;
    tx.remove_random_key_sorter("sorted", 2)?;
    tx.commit()?;
    let expected = [(1, None), (2, Some(Some(0i32))), (3, Some(Some(-1)))].into();
    assert_eq!(
        tx.select_dictionary::<i32, Option<i32>>("values", None)?,
        expected
    );
    let nested = tx.select_table("parent", 1, 0)?;
    assert_eq!(nested.select_dictionary::<i32, Option<i32>>()?, expected);
    let r = tx.select::<_, Option<i32>>("sorted", 1)?;
    assert!(r.exists());
    assert_eq!(r.value_bytes()?, None);
    assert!(!tx.select::<_, Option<i32>>("sorted", 2)?.exists());
    db.resources().insert("test", Some(42i32))?;
    assert_eq!(
        db.resources().select::<Option<i32>>("test")?,
        Some(Some(42))
    );
    db.resources().insert("test", None::<i32>)?;
    assert_eq!(db.resources().select::<Option<i32>>("test")?, None);
    assert_eq!(None::<i32>.encode()?, [0; 5]);
    assert_eq!(None::<i32>.encode_value()?, None);
    Ok(())
}

#[test]
fn scalar_encodings_match_the_reference_converters() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut report = String::new();
    macro_rules! fields {
        ($name:literal,$ty:ty,$items:expr) => {{
            for (i, value) in $items.into_iter().enumerate() {
                let v: $ty = value;
                emit(
                    &mut tx,
                    &mut report,
                    &format!("{}-{i}", $name),
                    v,
                    $name != "bool",
                )?;
                emit(
                    &mut tx,
                    &mut report,
                    &format!("{}?-{i}", $name),
                    Some(v),
                    false,
                )?;
            }
            emit(
                &mut tx,
                &mut report,
                concat!($name, "?-null"),
                None::<$ty>,
                false,
            )?;
        }};
    }
    fields!("i8", i8, [i8::MIN, -1, 0, 1, i8::MAX]);
    fields!("u8", u8, [0, 1, 128, 255]);
    fields!("i16", i16, [i16::MIN, -1, 0, 1, i16::MAX]);
    fields!("u16", u16, [0, 1, 0xF123, u16::MAX]);
    fields!("i32", i32, [i32::MIN, -1, 0, 1, i32::MAX]);
    fields!("u32", u32, [0, 1, 0xFF123456, u32::MAX]);
    fields!("i64", i64, [i64::MIN, -1, 0, 1, i64::MAX]);
    fields!("u64", u64, [0, 1, 0xFA123456789ABCDE, u64::MAX]);
    fields!("bool", bool, [false, true]);
    fields!("char", char, ['\0', 'A', 'Ж', '水', '\u{ffff}']);
    fields!(
        "date",
        DateTime,
        [
            DateTime(0),
            DateTime(638712864000000000),
            DateTime(3155378975999999999)
        ]
    );
    fields!("f32", f32, [0.0, 1.0, -1.0, 123.456, 1e-32]);
    fields!("f64", f64, [0.0, 1.0, -1.0, 123.456, 1e-300]);
    fields!(
        "decimal",
        Decimal,
        [
            (0, 0),
            (-1, 0),
            (123450, 3),
            (1, 3),
            ((1i128 << 96) - 1, 0),
            (1 - (1i128 << 96), 0)
        ]
        .map(|(coefficient, scale)| Decimal { coefficient, scale })
    );
    let guid = Guid(0x33221100554477668899AABBCCDDEEFFu128.to_be_bytes());
    emit(&mut tx, &mut report, "guid", guid, true)?;
    let text = "ABC\0東京 Ж 🚀";
    emit(&mut tx, &mut report, "string", text.to_owned(), true)?;
    emit(&mut tx, &mut report, "utf8", DbUtf8::from(text), true)?;
    emit(&mut tx, &mut report, "ascii", DbAscii(text.into()), true)?;
    emit(
        &mut tx,
        &mut report,
        "unicode",
        DbUnicode(text.into()),
        true,
    )?;
    emit(&mut tx, &mut report, "binary", vec![0u8, 128, 255], true)?;
    emit(&mut tx, &mut report, "empty", Vec::<u8>::new(), true)?;
    tx.commit()?;
    let expected = include_str!("scalar-vectors.txt");
    assert_eq!(tx.count("scalars")?, expected.lines().count() as u64);
    for (actual, expected) in report.lines().zip(expected.lines()) {
        assert_eq!(actual, expected);
    }
    Ok(())
}
