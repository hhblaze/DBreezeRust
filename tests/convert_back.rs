use dbreeze::{
    Configuration, DBreezeEngine, Decode, Encode, Result,
    data_types::{
        DataTypesConvertor as C, DateTime, DbAscii, DbMJson, DbObject, DbText, DbUtf8, DecimalBits,
        EnumValue, Guid, Net8DataTypesConvertor as Types, Utf16String, Utf16Unit,
    },
    liana_trie::{DirectRow, LTrie},
    storage::{StorageLayer, TrieSettings},
    utils::FieldError,
};
use std::any::TypeId;

#[test]
fn markers_and_defaults_include_nullable_and_raw_types() -> Result<()> {
    assert_eq!(C::type_char(), TypeId::of::<Utf16Unit>());
    assert_eq!(C::type_char_null(), TypeId::of::<Option<Utf16Unit>>());
    assert_eq!(C::type_string(), TypeId::of::<Utf16String>());
    assert_eq!(C::type_db_utf8(), TypeId::of::<DbText<DbUtf8>>());
    assert_eq!(C::type_decimal(), TypeId::of::<DecimalBits>());
    assert_eq!(C::convert_back_net8::<i32>(None)?, 0);
    assert_eq!(C::convert_back_net8::<Option<i32>>(None)?, None);
    assert_eq!(C::convert_back_net8::<String>(None)?, None);
    assert_eq!(
        C::convert_back_net8::<String>(Some(b""))?,
        Some(String::new())
    );
    assert_eq!(C::convert_back_net8::<Vec<u8>>(Some(&[]))?, Some(vec![]));
    assert_eq!(C::convert_back_net8::<DateTime>(None)?, DateTime(0));
    assert_eq!(C::convert_back_net8::<Guid>(None)?, Guid([0; 16]));
    assert_eq!(
        C::convert_back_net8::<DecimalBits>(None)?,
        DecimalBits([0; 4])
    );
    assert_eq!(C::convert_back_net8::<Utf16Unit>(None)?, Utf16Unit(0));
    assert_eq!(
        C::convert_back_net8::<Utf16Unit>(Some(&[0, 216, 0, 220]))?,
        Utf16Unit(0xd800)
    );
    assert_eq!(
        C::convert_back_net8::<Option<Utf16Unit>>(Some(&[19, 0, 216]))?,
        Some(Utf16Unit(0xfffd))
    );
    assert_eq!(
        C::convert_back_net8::<Option<bool>>(Some(&[3]))?,
        Some(false)
    );
    assert_eq!(C::convert_back_net8::<Option<bool>>(Some(&[1, 2]))?, None);
    assert!(C::convert_back_net8::<bool>(Some(&[1, 2]))?);
    assert_eq!(
        C::convert_back_net8::<Option<u8>>(Some(&[33, 12]))?,
        Some(12)
    );
    assert_eq!(C::convert_back_net8::<u32>(Some(&[0, 0, 0, 2, 23]))?, 2);
    assert!(C::convert_back::<u32>(Some(&[0, 0, 0, 2, 23])).is_err());
    assert_eq!(C::convert_back::<u32>(None)?, None);
    for (error, kind) in [
        (
            C::convert_back_net8::<Guid>(Some(&[0; 17])).unwrap_err(),
            FieldError::Argument,
        ),
        (
            C::convert_back_net8::<i32>(Some(&[])).unwrap_err(),
            FieldError::IndexOutOfRange,
        ),
        (
            C::convert_back_net8::<DateTime>(Some(&[255; 8])).unwrap_err(),
            FieldError::ArgumentOutOfRange,
        ),
    ] {
        assert_eq!(FieldError::from_io(&error), Some(kind));
    }
    Ok(())
}

#[test]
fn clr_rows_decode_stored_keys_and_share_the_value_cache() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "single", "double", "ascii"])?;
    tx.insert_null("records", 1_i32)?;
    tx.insert("records", 2_i32, [0x80_u8, 0, 0, 7, 0x33])?;
    tx.insert("single", 1.0000001_f32, 91)?;
    tx.insert("double", f64::MAX, 92)?;
    tx.insert("ascii", DbAscii::new("東京"), 93)?;
    tx.commit()?;
    let missing = tx.select::<i32, i32>("records", 10)?;
    assert!(!missing.exists());
    assert_eq!(missing.key, 10);
    assert_eq!(missing.key_net8()?, 0);
    assert_eq!(missing.value_net8()?, 0);
    assert_eq!(missing.value()?, None);
    let null = tx.select::<i32, i32>("records", 1)?;
    assert!(null.exists());
    assert_eq!(null.key_net8()?, 1);
    assert_eq!(null.value_net8()?, 0);
    assert_eq!(null.value()?, None);
    let full = tx.select::<i32, i32>("records", 2)?;
    assert!(!full.is_value_loaded());
    assert_eq!(full.key_net8()?, 2);
    assert!(!full.is_value_loaded());
    assert_eq!(full.value_net8()?, 7);
    assert!(full.is_value_loaded());
    assert!(full.value().is_err());
    assert_eq!(full.value_net8()?, 7);
    let direct = tx.select_direct::<i32, i32>("records", full.link_to_value().unwrap())?;
    assert_eq!(direct.key_net8()?, 2);
    assert_eq!(direct.value_net8()?, 7);
    let single = tx.select::<f32, i32>("single", 1.0000001)?;
    assert_eq!(single.key, 1.0000001);
    assert_eq!(single.key_net8()?, 1.0);
    let double = tx.select::<f64, i32>("double", f64::MAX)?;
    assert_eq!(double.key_net8()?, f64::MAX);
    assert_eq!(
        tx.select::<_, i32>("double", double.key_net8()?)?.value()?,
        Some(92)
    );
    let ascii = tx.select::<DbAscii, i32>("ascii", DbAscii::new("東京"))?;
    assert_eq!(ascii.key_net8()?, Some(DbAscii::new("??")));
    Ok(())
}

#[test]
fn direct_rows_accept_extra_field_bytes_and_retain_negative_zero() -> Result<()> {
    let mut tree = LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings { pointer_length: 5 },
        Configuration::default(),
    )?)?;
    let key = 7_i32.encode()?;
    let minus = DecimalBits([0, 0, 0, 0x8007_0000]);
    let mut data = minus.encode()?;
    data.push(88);
    tree.add(&key, Some(&data), false)?;
    tree.commit()?;
    for lazy in [true, false] {
        let r = DirectRow::<i32, DecimalBits>::from_raw(tree.get_key(&key, true, lazy)?)?;
        assert_eq!(r.key_net8()?, 7);
        assert!(r.value().is_err());
        assert_eq!(r.value_net8()?, minus);
        let empty = DirectRow::<i32, i32>::from_raw(tree.get_key(&8_i32.encode()?, true, lazy)?)?;
        assert_eq!(empty.key_net8()?, 0);
        assert_eq!(empty.value_net8()?, 0);
        assert_eq!(empty.value()?, None);
    }
    assert!(DecimalBits::decode(&data).is_err());
    Ok(())
}

#[test]
fn builtins_work_before_initialization_and_do_not_need_a_fallback() -> Result<()> {
    let c = Types::default();
    let mut other = c.clone();
    other.initialize()?;
    assert_eq!(c.convert_key(Some(&-7_i64))?, Some((-7_i64).encode()?));
    assert_eq!(c.convert_key(Some(&vec![1, 2]))?, Some(vec![1, 2]));
    assert_eq!(c.convert_back::<Vec<u8>>(Some(&[1]))?, Some(vec![1]));
    assert_eq!(c.convert_back::<i32>(None)?, 0);
    assert_eq!(c.convert_value(Some(&None::<i32>))?, None);
    assert_eq!(c.convert_value(Some(&1_i64))?, Some(1_i64.encode()?));
    assert_eq!(c.convert_key(Some(&1_i32))?, Some(1_i32.encode()?));
    assert_eq!(c.convert_back::<i32>(Some(&[0; 4]))?, i32::MIN);
    assert_eq!(
        c.convert_back_with::<Utf16String>(Some(b"A"), |_| panic!())?,
        Some(Utf16String(vec![65]))
    );
    assert_eq!(other.convert_key(Some(&1_i32))?, Some(1_i32.encode()?));
    let json = DbMJson::<u32>::from_serialized("7");
    assert_eq!(c.convert_value(Some(&json))?, Some(vec![55]));
    assert_eq!(c.convert_back::<DbMJson<u32>>(Some(b"7"))?, Some(json));
    Ok(())
}

#[test]
fn reassigned_marker_fields_leave_all_builtin_codecs_available() -> Result<()> {
    let mut c = Types::default();
    c.type_int = c.type_uint;
    c.type_byte_array = None;
    for _ in 0..2 {
        c.initialize()?;
        assert_eq!(c.type_int, Some(C::type_uint()));
        assert_eq!(c.type_byte_array, None);
        assert_eq!(c.convert_back::<u32>(Some(&[0, 0, 0, 7]))?, 7);
        assert_eq!(c.convert_back::<i32>(Some(&[0; 4]))?, i32::MIN);
        assert_eq!(
            c.convert_value_with(Some(&7_u32), |_| panic!())?,
            Some(7_u32.encode()?)
        );
        assert_eq!(c.convert_key(Some(&7_u32))?, Some(7_u32.encode()?));
    }
    Ok(())
}

#[test]
fn nullable_and_enum_types_ignore_swapped_public_markers() -> Result<()> {
    let mut c = Types::default();
    std::mem::swap(&mut c.type_int, &mut c.type_int_null);
    c.initialize()?;
    assert_eq!(c.convert_value(Some(&1_i32))?, Some(1_i32.encode()?));
    assert!(c.convert_key(Some(&Some(1_i32))).is_err());
    assert_eq!(c.convert_key(Some(&1_i32))?, Some(1_i32.encode()?));
    assert_eq!(c.convert_back::<i32>(Some(&[128, 0, 0, 7]))?, 7);
    assert_eq!(
        c.convert_back::<Option<i32>>(Some(&[1, 128, 0, 0, 7]))?,
        Some(7)
    );
    let value = EnumValue::<dbreeze::StorageMode>::from_raw(1_i32);
    assert_eq!(c.convert_value(Some(&value))?, Some(1_i32.encode()?));
    assert_eq!(c.convert_key(Some(&value))?, Some(1_i32.encode()?));
    Ok(())
}

#[test]
fn object_guard_uses_the_declared_type_even_after_marker_changes() -> Result<()> {
    let mut c = Types::default();
    c.initialize()?;
    let value: DbObject = Box::new(1_i32);
    assert!(c.convert_value_with(Some(&value), |_| panic!()).is_err());
    c.type_object = c.type_int;
    assert!(c.convert_value_with(Some(&value), |_| panic!()).is_err());
    assert_eq!(
        c.convert_value_with(Some(&1_i32), |_| panic!())?,
        Some(1_i32.encode()?)
    );
    assert!(
        c.convert_back_with::<DbObject>(Some(&[4]), |_| panic!())
            .is_err()
    );
    Ok(())
}

#[test]
fn identity_checks_the_concrete_type_and_preserves_a_counter_of_another_width() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut c = Types::default();
    c.initialize()?;
    c.type_long = c.type_int;
    let mut tx = db.get_transaction()?;
    assert!(
        tx.object_get_new_identity_net8::<u8>("bad", None, 1, &c)
            .is_err()
    );
    assert!(!db.scheme().if_user_table_exists("bad")?);
    assert_eq!(
        tx.object_get_new_identity_net8::<i32>("id", None, 0, &c)?,
        1
    );
    tx.rollback();
    assert_eq!(tx.count("id")?, 0);
    assert_eq!(
        tx.object_get_new_identity_net8::<i64>("id", None, 123, &c)?,
        123
    );
    for committed in [false, true] {
        if committed {
            tx.commit()?;
        }
        let e = tx
            .object_get_new_identity_net8::<i32>("id", None, 7, &c)
            .unwrap_err();
        assert_eq!(FieldError::from_io(&e), Some(FieldError::InvalidOperation));
        let e = tx
            .object_get_new_identity_as::<u16>("id", None, 1)
            .unwrap_err();
        assert_eq!(FieldError::from_io(&e), Some(FieldError::InvalidOperation));
    }
    tx.commit()?;
    assert_eq!(
        tx.select::<_, Vec<u8>>("id", vec![0])?.value()?,
        Some(123_i64.encode()?)
    );
    assert_eq!(
        tx.object_get_new_identity_net8::<i64>("id", None, 1, &c)?,
        124
    );
    tx.rollback();
    assert_eq!(tx.object_get_new_identity_as::<i64>("id", None, 1)?, 124);
    Ok(())
}
