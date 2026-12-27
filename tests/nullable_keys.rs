use dbreeze::{
    DBreezeEngine, Encode, Key, Result, StorageMode,
    data_types::{
        DataTypesConvertor as C, DateTime, DbAscii, DbText, DbUnicode, DbUtf8, Decimal,
        DecimalBits, EnumValue, Guid, Utf16String, Utf16Unit,
    },
    exceptions::{DBreezeErrorCode, DBreezeException},
    utils::BytesProcessing,
};
fn unsupported<T>(result: Result<T>) {
    let e = result.err().expect("expected unsupported nullable key");
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::UnsupportedType
    );
}
fn null_key<T>(result: Result<T>) {
    let e = result.err().expect("expected KEY_CANT_BE_NULL");
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::NullKey
    );
}
#[test]
fn nullable_scalar_is_neither_a_supported_key_nor_a_boxed_nullable_field() -> Result<()> {
    fn field<T: Key + Copy>(v: T) -> Result<()>
    where
        Option<T>: Key,
    {
        assert_eq!(C::convert_optional_key(Some(&&None::<T>))?, None);
        unsupported(C::convert_optional_key(Some(&Some(v))));
        unsupported(C::convert_key(&Some(v)));
        assert_eq!(BytesProcessing::to_bytes(&[&Some(v)])?, Some(v.encode()?));
        Ok(())
    }
    field(i8::MIN)?;
    field(i16::MIN)?;
    field(i32::MIN)?;
    field(i64::MAX)?;
    field(u8::MAX)?;
    field(u16::MAX)?;
    field(0u32)?;
    field(u64::MAX)?;
    field(true)?;
    field(17f32)?;
    field(-30f64)?;
    field('A')?;
    field(Utf16Unit(0xd800))?;
    field(Decimal {
        coefficient: -4,
        scale: 1,
    })?;
    field(DecimalBits([0; 4]))?;
    field(DateTime(7))?;
    field(Guid([8; 16]))?;
    let mode = EnumValue::from(StorageMode::Disk);
    assert_eq!(C::convert_key(&Some(mode))?, C::convert_key(&mode)?);
    assert_eq!(C::convert_value(&None::<Guid>)?, None);
    assert_eq!(C::convert_back_net8::<Option<Guid>>(None)?, None);
    unsupported(C::convert_value(&Some(Guid([0; 16]))));
    unsupported(C::convert_back_net8::<Option<Guid>>(Some(&[1; 16])));
    Ok(())
}
#[test]
fn null_search_and_remove_never_touch_the_empty_key() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", "", 42)?;
    tx.insert_table("t", "nested", 0)?.insert("", 52)?;
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("t", Some(""))?.value()?, Some(42));
    assert!(!tx.select::<_, i32>("missing", Some(1))?.exists());
    unsupported(tx.select::<_, i32>("t", Some(1)));
    macro_rules! miss {
        ($k:expr) => {{
            let key = $k;
            assert!(key.is_null_key());
            assert_eq!(C::convert_optional_key(Some(&key))?, None);
            assert!(!tx.select::<_, i32>("t", &key)?.exists());
            assert_eq!(tx.remove_returning("t", &key)?, None);
            assert!(!tx.remove_key("t", &key)?);
            assert!(
                tx.select_table("t", "nested", 0)?
                    .select::<i32>(&key)?
                    .is_none()
            );
            let mut table = tx.insert_table("t", "nested", 0)?;
            assert_eq!(table.select::<i32>(&key)?, None);
            assert!(!table.select_row::<_, i32>(&key)?.exists());
            assert!(!table.remove_key(&key)?);
            assert_eq!(table.remove_returning(&key)?, None);
            null_key(table.insert(&key, 2));
            null_key(table.insert_part(&key, 3, 0));
        }};
    }
    miss!(None::<i32>);
    miss!(None::<Guid>);
    miss!(None::<EnumValue<StorageMode>>);
    miss!(None::<String>);
    miss!(None::<&str>);
    miss!(None::<Utf16String>);
    miss!(None::<DbAscii>);
    miss!(None::<Vec<u8>>);
    miss!(None::<&[u8]>);
    miss!(DbText::<DbUnicode>::new(None));
    miss!(DbText::<DbUtf8>::new(None));
    miss!(DbText::<DbAscii>::new(None));
    tx.commit()?;
    assert_eq!(
        tx.select::<_, i32>("t", Vec::<u8>::new())?.value()?,
        Some(42)
    );
    assert_eq!(
        tx.select_table("t", "nested", 0)?.select::<i32>("")?,
        Some(52)
    );
    Ok(())
}

#[test]
fn null_insert_preserves_prior_edits_and_skips_value_conversion() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["t", "other"])?;
    tx.insert("t", 1, 1)?;
    tx.insert("other", 1, 2)?;
    tx.commit()?;
    tx.insert("t", 1, 3)?;
    tx.insert("other", 1, 4)?;
    unsupported(tx.insert("t", Some(1), 5));
    assert_eq!(tx.select::<_, i32>("t", 1)?.value()?, Some(3));
    null_key(tx.insert("t", None::<i32>, 7));
    assert_eq!(tx.select::<_, i32>("t", 1)?.value()?, Some(3));
    assert_eq!(tx.select::<_, i32>("other", 1)?.value()?, Some(4));
    tx.insert("t", 1, 8)?;
    struct Reject;
    impl Encode for Reject {
        fn encode(&self) -> Result<Vec<u8>> {
            Err(std::io::Error::other("value conversion"))
        }
    }
    null_key(tx.insert("t", None::<String>, Reject));
    null_key(tx.insert_part("t", None::<String>, 3, 0));
    assert_eq!(tx.select::<_, i32>("t", 1)?.value()?, Some(8));
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("t", 1)?.value()?, Some(8));
    assert_eq!(tx.select::<_, i32>("other", 1)?.value()?, Some(4));
    Ok(())
}
#[test]
fn invalid_write_keys_do_not_register_tables_or_delete_rows() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    null_key(tx.change_key("missing", None, Some("absent")));
    null_key(tx.change_key_net8("missing", Some("absent"), None));
    null_key(tx.insert("missing", None::<i32>, 1));
    null_key(tx.insert_null("missing", None::<String>));
    null_key(tx.insert_part("missing", None::<String>, None::<i32>, u32::MAX));
    assert!(!db.scheme().if_user_table_exists("missing")?);
    tx.insert("t", "", 7)?;
    tx.insert("t", "key", 8)?;
    tx.insert_table("t", "parent", 0)?.insert(1, 11)?;
    tx.commit()?;
    tx.insert("t", "prior", 9)?;
    null_key(tx.change_key("t", None, Some("dest")));
    for source in ["key", "absent", "", "parent"] {
        null_key(tx.change_key("t", Some(source), None));
        null_key(tx.change_key_net8("t", Some(source), None));
    }
    tx.commit()?;
    assert_eq!(tx.count("t")?, 4);
    assert_eq!(tx.select::<_, i32>("t", "")?.value()?, Some(7));
    assert_eq!(tx.select::<_, i32>("t", "key")?.value()?, Some(8));
    assert_eq!(tx.select::<_, i32>("t", "prior")?.value()?, Some(9));
    assert_eq!(
        tx.select_table("t", "parent", 0)?.select::<i32>(1)?,
        Some(11)
    );
    Ok(())
}
