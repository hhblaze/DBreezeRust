use dbreeze::{
    Encode, Result,
    data_types::{
        DateTime, DbAscii, DbText, DbUnicode, DbUtf8, DecimalBits, Guid, Utf16Unit, to_index,
    },
    objects::ObjectIndex,
    utils::{BytesProcessing as B, FieldError},
};
use std::borrow::Cow;

#[test]
fn empty_wrapper_is_a_present_component_but_supplies_no_bytes() -> Result<()> {
    let ascii = DbText::<DbAscii>::new(None);
    let unicode = DbText::<DbUnicode>::new(None);
    let utf8 = DbText::<DbUtf8>::new(None);
    for value in [&ascii as &dyn Encode, &unicode, &utf8] {
        assert_eq!(value.encode_value()?, None);
        assert!(value.encode().is_err());
        assert_eq!(value.encode_boxed()?, Some(Vec::new()));
        assert_eq!(B::to_bytes(&[value])?, Some(vec![]));
        assert_eq!(B::to_bytes_with_first(value, &[&1u8])?, Some(vec![1]));
        assert_eq!(to_index(2, &[&7u8, value, &Some(8i16)])?, [2, 7, 128, 8]);
        let index = ObjectIndex::from_parts(3, &[value])?;
        assert!(index.append_primary);
        assert_eq!(index.bytes(), [3]);
    }
    let missing = None::<i32>;
    assert_eq!(B::to_bytes(&[])?, None);
    assert_eq!(B::to_bytes_with_first(&missing, &[&f32::NAN])?, None);
    assert!(!ObjectIndex::from_parts(3, &[&missing, &f32::NAN])?.append_primary);
    for error in [
        B::to_bytes(&[&missing]).unwrap_err(),
        B::to_bytes_with_first(&utf8, &[&missing]).unwrap_err(),
        to_index(1, &[&missing]).unwrap_err(),
    ] {
        assert_eq!(FieldError::from_io(&error), Some(FieldError::NullReference));
    }
    Ok(())
}

#[test]
fn boxed_slices_agree_with_component_conversion_and_use_scratch_storage() -> Result<()> {
    let mut scratch = [0; 16];
    let parts: &[&dyn Encode] = &[
        &-1i8,
        &7u8,
        &i16::MIN,
        &0u16,
        &i32::MAX,
        &9u32,
        &-12i64,
        &u64::MAX,
        &Some(-4i16),
        &Some(1u8),
        &Some(i32::MIN),
        &Some(9999u64),
        &Some(true),
        &false,
        &Utf16Unit(0xd800),
        &Some(Utf16Unit(0xdc00)),
        &'水',
        &DateTime(20),
        &Guid([38; 16]),
        &DecimalBits([1, 0, 0, 0x8002_0000]),
        &Some(1.25_f64),
        &0.0_f32,
        &"hello",
        &String::from("ж"),
        &[1u8, 2],
        &vec![4u8, 5],
        &&[0u8, 5][..],
    ];
    let mut expected = Vec::new();
    for part in parts {
        let owned = part.encode_boxed()?.unwrap();
        let borrowed = part.boxed_bytes(&mut scratch)?.unwrap();
        assert!(matches!(borrowed, Cow::Borrowed(_)));
        assert_eq!(borrowed.as_ref(), owned);
        expected.extend(owned);
    }
    assert_eq!(B::to_bytes(parts)?, Some(expected.clone()));
    assert_eq!(
        B::to_bytes_with_first(parts[0], &parts[1..])?,
        Some(expected.clone())
    );
    assert_eq!(ObjectIndex::from_parts(3, parts)?.key, expected);
    expected.insert(0, 3);
    assert_eq!(to_index(3, parts)?, expected);
    Ok(())
}

#[test]
fn custom_boxed_converters_keep_their_own_null_and_encoding_rules() -> Result<()> {
    struct Special(bool);
    impl Encode for Special {
        fn encode(&self) -> Result<Vec<u8>> {
            Ok(vec![5])
        }
        fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
            Ok(self.0.then(|| vec![8, 9]))
        }
    }
    let present = Special(true);
    let absent = Special(false);
    assert_eq!(to_index(1, &[&&present, &2u8])?, [1, 8, 9, 2]);
    assert_eq!(B::to_bytes_with_first(&absent, &[&present])?, None);
    assert_eq!(B::to_bytes(&[&"a", &"bc"])?, B::to_bytes(&[&"ab", &"c"])?);
    Ok(())
}

#[test]
fn erased_arrays_dispatch_on_runtime_type_but_standalone_objects_do_not() -> Result<()> {
    use dbreeze::data_types::{DataTypesConvertor as C, DbMJson, DbObject, EnumValue};
    let boxed: DbObject = Box::new(1_i32);
    assert!(C::convert_value(&boxed).is_err());
    assert!(C::convert_key(&boxed).is_err());
    assert_eq!(boxed.encode_boxed()?, Some(vec![128, 0, 0, 1]));
    let nullable: DbObject = Box::new(Some(-3_i16));
    let name: DbObject = Box::new(String::from("élan"));
    let bytes: DbObject = Box::new(vec![5u8, 6]);
    let e: DbObject = Box::new(EnumValue::<dbreeze::StorageMode>::from_raw(57));
    let json = C::box_encoded(DbMJson::<i32>::from_serialized("15"));
    let keys = to_index(2, &[&Some(boxed), &nullable, &name, &bytes, &e, &json])?;
    assert_eq!(
        keys,
        to_index(2, &[&1_i32, &-3_i16, &"élan", &[5u8, 6], &57_i32, &"15"])?
    );
    let absent: DbObject = Box::new(None::<String>);
    assert_eq!(B::to_bytes_with_first(&absent, &[&3_u8])?, None);
    assert!(B::to_bytes(&[&absent]).is_err());
    let plain: DbObject = Box::new(());
    assert!(B::to_bytes(&[&plain]).is_err());
    Ok(())
}

#[test]
fn live_custom_value_can_return_null_bytes_and_preserves_call_order() -> Result<()> {
    use dbreeze::data_types::{CustomSerializator, DataTypesConvertor as C};
    use std::cell::RefCell;
    let calls = RefCell::new(Vec::new());
    let encode = |n: &u8| {
        calls.borrow_mut().push(*n);
        Ok((*n > 0).then(|| vec![*n]))
    };
    let zero = C::custom_value(0, encode);
    let five = C::custom_value(5, encode);
    assert_eq!(C::convert_value(&zero)?, None);
    assert_eq!(B::to_bytes_with_first(&zero, &[])?, Some(vec![]));
    assert_eq!(B::to_bytes(&[&five, &zero, &five])?, Some(vec![5, 5]));
    assert_eq!(to_index(1, &[&zero, &five])?, [1, 5]);
    assert!(to_index(0, &[&zero]).is_err());
    assert!(B::to_bytes(&[&zero, &None::<u8>, &five]).is_err());
    assert_eq!(*calls.borrow(), [0, 0, 5, 0, 5, 0, 5, 0]);
    let codec = CustomSerializator::<u16> {
        byte_array_serializator: Some(|x| Ok(x.to_le_bytes().to_vec())),
        ..Default::default()
    };
    assert_eq!(
        to_index(2, &[&codec.binary_value(&0x3456)])?,
        [2, 0x56, 0x34]
    );
    Ok(())
}

#[test]
fn oversize_object_lists_defer_length_errors_until_all_serializers_run() {
    let buf = vec![0u8; 65536];
    let mut list = vec![&buf as &dyn Encode; 65536];
    for n in [32768, 65536] {
        assert_eq!(
            FieldError::from_io(&B::to_bytes(&list[..n]).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
        assert_eq!(
            FieldError::from_io(&to_index(1, &list[..n]).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    list.push(&None::<i32>);
    assert_eq!(
        FieldError::from_io(&B::to_bytes(&list).unwrap_err()),
        Some(FieldError::NullReference)
    );
}
