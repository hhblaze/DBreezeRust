//! Used as an ordinary integration test and by the disk exchange worker.
use dbreeze::{
    BlockAddress, DBreezeEngine, Result, Transaction,
    data_types::{DataTypesConvertor, to_index},
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
    objects::ObjectIndex,
    utils::BytesProcessing,
};

fn hex(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| "null".to_owned(), BytesProcessing::to_hex)
}

fn get(tx: &Transaction<'_>, table: &str, key: i32) -> Result<String> {
    Ok(hex(tx.select::<_, Vec<u8>>(table, key)?.value_bytes()?))
}

fn rejected<T>(r: Result<T>, code: Code) -> String {
    let err = r.err().expect("expected reference rejection");
    let e = DBreezeException::from_io(&err).unwrap();
    assert_eq!(e.code, code);
    format!("DBreezeException {e}")
}

pub fn read(db: &DBreezeEngine) -> Result<Vec<String>> {
    let t = db.get_transaction()?;
    let mut lines = Vec::new();
    for key in [1, 2, 9, 10] {
        lines.push(format!("part {key} {}", get(&t, "part", key)?));
    }
    lines.push(format!(
        "max {}",
        hex(t
            .select::<_, Vec<u8>>("part", vec![0u8; 65535])?
            .value_bytes()?)
    ));
    lines.push(format!("side {}", get(&t, "side", 1)?));
    let v = t.select_table("part", 3, 0)?.select::<Vec<u8>>(1)?;
    lines.push(format!("nested {}", hex(v.as_deref())));
    for row in t.select_forward::<Vec<u8>, BlockAddress>("boxed")? {
        let row = row?;
        lines.push(format!(
            "object {} {}",
            hex(Some(&row.key)),
            row.object_get::<String>()?.unwrap().entity
        ));
    }
    Ok(lines)
}

pub fn write(db: &DBreezeEngine) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    macro_rules! emit {
        ($op:expr,$v:expr) => {
            lines.push(format!("{} {}", $op, $v))
        };
    }
    for value in [false, true] {
        emit!(
            "key",
            rejected(
                DataTypesConvertor::convert_key(&value),
                Code::UnsupportedType
            )
        );
        emit!(
            "value",
            hex(DataTypesConvertor::convert_value(&value)?.as_deref())
        );
        emit!("index", hex(Some(&to_index(1, &[&value, &Some(7i16)])?)));
        let mut tx = db.get_transaction()?;
        emit!(
            "select missing",
            format!(
                "{:02X}",
                u8::from(tx.select::<_, i32>("absent", value)?.exists())
            )
        );
        emit!(
            "sort",
            rejected(
                tx.insert_random_key_sorter("bool", value, 17),
                Code::UnsupportedType
            )
        );
        emit!(
            "remove",
            rejected(
                tx.remove_random_key_sorter("bool", value),
                Code::UnsupportedType
            )
        );
        emit!(
            "insert",
            rejected(tx.insert("bool", value, 17), Code::UnsupportedType)
        );
        emit!(
            "created",
            format!(
                "{:02X}",
                u8::from(db.scheme().if_user_table_exists("bool")?)
            )
        );
        emit!(
            "select",
            rejected(tx.select::<_, i32>("bool", value), Code::UnsupportedType)
        );
    }
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["part", "side"])?;
        tx.insert("part", 1, "abc")?;
        tx.insert("side", 1, "123")?;
        tx.insert_table("part", 3, 0)?.insert(1, "abc")?;
        tx.commit()?;
        let large = vec![0u8; 65536];
        tx.insert("part", 1, "a1")?;
        emit!(
            "long insert",
            rejected(tx.insert("part", &large, 0), Code::KeyTooLong)
        );
        emit!("long after", get(&tx, "part", 1)?);
        tx.insert("part", 1, "a2")?;
        emit!(
            "long partial",
            rejected(tx.insert_part("part", &large, 0, 0), Code::KeyTooLong)
        );
        emit!("long after", get(&tx, "part", 1)?);
        tx.insert("part", 1, "a3")?;
        emit!(
            "long remove",
            rejected(tx.remove_key("part", &large), Code::KeyTooLong)
        );
        emit!("long after", get(&tx, "part", 1)?);
        tx.insert("part", 1, "a4")?;
        emit!(
            "long select",
            hex(tx.select::<_, Vec<u8>>("part", &large)?.value_bytes()?)
        );
        emit!("long after", get(&tx, "part", 1)?);
        let first = DataTypesConvertor::convert_key(&1i32)?;
        let changed = tx.change_key("part", &large, &first)?.is_some();
        emit!("long change old", format!("{:02X}", u8::from(changed)));
        emit!("long after", get(&tx, "part", 1)?);
        emit!(
            "long change new",
            rejected(tx.change_key("part", first, large), Code::KeyTooLong)
        );
        emit!("long after", get(&tx, "part", 1)?);
        tx.insert("part", 1, "a5")?;
        emit!(
            "type fail",
            rejected(tx.insert("part", false, 1), Code::UnsupportedType)
        );
        emit!("type after", get(&tx, "part", 1)?);
        let range = tx
            .insert_part("part", 1, None::<bool>, u32::MAX)
            .unwrap_err();
        assert_eq!(range.kind(), std::io::ErrorKind::InvalidData);
        emit!("part range", "01");
        emit!("part after range", get(&tx, "part", 1)?);
        tx.insert("side", 1, "456")?;
        tx.insert("part", 1, "def")?;
        tx.insert("part", 9, "new")?;
        emit!("part before", get(&tx, "part", 1)?);
        emit!(
            "part",
            rejected(
                tx.insert_part("part", 1, None::<i32>, 1),
                Code::NullPartialValue
            )
        );
        emit!("part immediate", get(&tx, "part", 1)?);
        emit!("part sibling", get(&tx, "side", 1)?);
        emit!(
            "part new",
            rejected(
                tx.insert_part("part", 2, None::<bool>, 0),
                Code::NullPartialValue
            )
        );
        emit!("part after", get(&tx, "part", 1)?);
        emit!("part count", format!("{:02X}", tx.count("part")?));
        {
            let mut t = tx.insert_table("part", 3, 0)?;
            t.insert(1, "ghi")?;
            emit!("nested before", hex(t.select::<Vec<u8>>(1)?.as_deref()));
            emit!(
                "nested part",
                rejected(t.insert_part(1, None::<i32>, 1), Code::NullPartialValue)
            );
            emit!("nested after", hex(t.select::<Vec<u8>>(1)?.as_deref()));
            emit!(
                "nested key",
                rejected(t.insert(true, 1), Code::UnsupportedType)
            );
            emit!(
                "nested select",
                rejected(t.select::<Vec<u8>>(true), Code::UnsupportedType)
            );
        }
        tx.insert("part", 10, "later")?;
        tx.insert("part", vec![0u8; 65535], "max")?;
        emit!(
            "max key",
            hex(tx
                .select::<_, Vec<u8>>("part", vec![0u8; 65535])?
                .value_bytes()?)
        );
        tx.commit()?;
        emit!("part committed", get(&tx, "part", 1)?);
        emit!("part retained", get(&tx, "part", 9)?);
        emit!("part final", get(&tx, "part", 10)?);
        emit!("part side", get(&tx, "side", 1)?);
    }
    {
        let mut tx = db.get_transaction()?;
        tx.object_insert(
            "boxed",
            "OK",
            ObjectIndex::new(1, Some(7i16))?,
            &[
                ObjectIndex::from_parts(2, &[&false, &Some(-1i32), &"ё"])?,
                ObjectIndex::from_parts(3, &[&true, &Some(u16::MAX)])?.unique(),
                ObjectIndex::from_parts(4, &[&None::<i32>, &"abc"])?,
            ],
        )?;
        tx.commit()?;
        for row in tx.select_forward::<Vec<u8>, BlockAddress>("boxed")? {
            emit!("object", hex(Some(&row?.key)));
        }
    }
    fn index(i: impl TryInto<u8>) -> String {
        match to_index(i, &[&Some(255u8), &Some(-1i32), &false, &"ё"]) {
            Ok(bytes) => hex(Some(&bytes)),
            Err(e) => format!("Exception {e}"),
        }
    }
    for i in [i32::MIN, -1, 0, 1, 2, 254, 255, 256, i32::MAX] {
        emit!(format!("int {i}"), index(i));
        if let Ok(n) = u8::try_from(i) {
            emit!(format!("byte {n}"), index(n));
        }
    }
    emit!("index empty", hex(Some(&to_index(1, &[])?)));
    emit!("index null", hex(Some(&to_index(1, &[])?)));
    assert!(to_index(1, &[&None::<i32>]).is_err());
    emit!("index missing", "null element");
    Ok(lines)
}

#[test]
fn converters_and_failed_writes_match_the_reference() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    assert_eq!(
        write(&db)?,
        include_str!("key-types.txt").lines().collect::<Vec<_>>()
    );
    assert_eq!(
        read(&db)?,
        include_str!("key-read.txt").lines().collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn invalid_keys_do_not_leak_into_collections_or_sorted_batches() -> Result<()> {
    use dbreeze::{Key, Scan};
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let key = &true;
    rejected(Key::encode_key(&key), Code::UnsupportedType);
    rejected(
        tx.insert_hash_set("x", None, [true], true),
        Code::UnsupportedType,
    );
    rejected(
        tx.insert_dictionary("x", None, [(false, 1)], true),
        Code::UnsupportedType,
    );
    rejected(Scan::default().start(true, true), Code::UnsupportedType);
    rejected(Scan::default().prefix(false), Code::UnsupportedType);
    tx.insert("x", 1, true)?;
    rejected(tx.change_key("x", true, false), Code::UnsupportedType);
    assert_eq!(tx.select::<_, bool>("x", 1)?.value()?, Some(true));
    tx.insert_random_key_sorter("x", 2, false)?;
    rejected(
        tx.insert_part("x", 3, None::<u16>, 0),
        Code::NullPartialValue,
    );
    tx.rollback();
    tx.commit()?;
    assert_eq!(tx.count("x")?, 0);
    Ok(())
}

#[test]
fn converter_errors_precede_table_rollback() -> Result<()> {
    struct Fails;
    impl dbreeze::Encode for Fails {
        fn encode(&self) -> Result<Vec<u8>> {
            Err(DBreezeException::from_code(Code::KeyTooLong)?.into())
        }
    }
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", 1, 2)?;
    rejected(tx.insert("t", 1, Fails), Code::KeyTooLong);
    rejected(tx.insert_part("t", 1, Fails, 1), Code::KeyTooLong);
    assert!(tx.insert_part("t", 2, None::<bool>, u32::MAX).is_err());
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("t", 1)?.value()?, Some(2));
    Ok(())
}

#[test]
fn lookup_bytes_agree_with_custom_and_borrowed_key_encoders() -> Result<()> {
    use dbreeze::{Encode, Key, data_types::Guid};
    use std::borrow::Cow;
    fn borrowed(key: &dyn Key) -> Result<()> {
        let mut scratch = [0x55; 16];
        let bytes = key.key_bytes(&mut scratch)?;
        assert!(matches!(bytes, Cow::Borrowed(_)));
        assert_eq!(bytes.as_ref(), key.encode_key()?);
        Ok(())
    }
    for key in [
        &i8::MIN as &dyn Key,
        &i16::MIN,
        &i32::MIN,
        &i64::MIN,
        &u8::MAX,
        &u16::MAX,
        &u32::MAX,
        &u64::MAX,
        &-1_i32,
        &0_i64,
    ] {
        borrowed(key)?;
    }
    borrowed(&"🐝")?;
    borrowed(&String::from("a\0b"))?;
    borrowed(&[7u8; 37])?;
    borrowed(&vec![19u8; 25])?;
    borrowed(&&[0, 255, 1][..])?;
    borrowed(&Guid([87; 16]))?;
    struct Custom;
    impl Encode for Custom {
        fn encode(&self) -> Result<Vec<u8>> {
            Ok(vec![1])
        }
    }
    impl Key for Custom {
        fn encode_key(&self) -> Result<Vec<u8>> {
            Ok(vec![2])
        }
    }
    let custom = &Custom;
    let mut scratch = [0; 16];
    assert!(matches!(custom.key_bytes(&mut scratch)?, Cow::Owned(_)));
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.insert("key", 1u8, "wrong")?;
    t.insert("key", 2u8, "correct")?;
    t.commit()?;
    assert_eq!(
        t.select::<_, String>("key", custom)?.value()?.as_deref(),
        Some("correct")
    );
    rejected(t.select::<_, i32>("key", false), Code::UnsupportedType);
    Ok(())
}
