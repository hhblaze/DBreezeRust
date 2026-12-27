use dbreeze::{
    DBreezeEngine, Decode, Encode, Key, LockMode, Result, StorageMode,
    data_types::{DataTypesConvertor as C, DbEnum, EnumValue, to_index},
    exceptions::{DBreezeErrorCode, DBreezeException},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Code {
    Ok,
    Failed,
}
impl DbEnum for Code {
    type Repr = i16;
    fn to_repr(self) -> i16 {
        match self {
            Code::Ok => 7,
            Code::Failed => -3,
        }
    }
    fn from_repr(n: i16) -> Option<Self> {
        match n {
            7 => Some(Code::Ok),
            -3 => Some(Code::Failed),
            _ => None,
        }
    }
    fn clr_type_name() -> &'static str {
        "App.Code"
    }
}
type Value = EnumValue<Code>;

#[test]
fn unnamed_enum_values_round_trip_and_keep_integer_order() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["codes", "modes"])?;
    for v in [
        Value::from_raw(i16::MAX),
        Value::new(Code::Failed),
        Value::default(),
        Value::from(Code::Ok),
        Value::from_raw(i16::MIN),
    ] {
        assert_eq!(v.key_bytes(&mut [0; 16])?.as_ref(), v.raw().encode()?);
        tx.insert("codes", v, v)?;
    }
    tx.insert("modes", StorageMode::Memory, LockMode::Shared)?;
    tx.insert("modes", StorageMode::Disk, 321_i32)?;
    tx.commit()?;
    let all = tx
        .select_forward::<Value, Value>("codes")?
        .map(|row| {
            let row = row?;
            assert_eq!(row.value_net8()?, row.key);
            Ok((row.key.raw(), row.key.variant()))
        })
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(
        all,
        [
            (i16::MIN, None),
            (-3, Some(Code::Failed)),
            (0, None),
            (7, Some(Code::Ok)),
            (i16::MAX, None)
        ]
    );
    let missing = tx.select::<Value, Value>("codes", Value::from_raw(1))?;
    assert!(!missing.exists());
    assert_eq!(missing.key_net8()?.raw(), 0);
    assert_eq!(missing.value_net8()?.variant(), None);
    assert_eq!(
        tx.select::<_, LockMode>("modes", StorageMode::Memory)?
            .value_net8()?,
        LockMode::Shared
    );
    assert!(
        tx.select::<_, LockMode>("modes", StorageMode::Disk)?
            .value()
            .is_err()
    );
    let unknown = tx
        .select::<_, EnumValue<LockMode>>("modes", StorageMode::Disk)?
        .value_net8()?;
    assert_eq!(unknown.raw(), 321);
    assert!(unknown.variant().is_none());
    assert_eq!(unknown.encode()?, 321_i32.encode()?);
    Ok(())
}

#[test]
fn nullable_enums_use_the_exact_underlying_width_without_a_presence_byte() -> Result<()> {
    let value = Value::new(Code::Failed);
    assert_eq!(C::convert_back_net8::<Value>(None)?, Value::default());
    assert_eq!(C::convert_back_net8::<Option<Value>>(None)?, None);
    assert_eq!(C::convert_optional_key(Some(&None::<Value>))?, None);
    assert_eq!(C::convert_value(&None::<Value>)?, None);
    let mut bytes = value.encode()?;
    assert_eq!(bytes, [127, 253]);
    assert_eq!(C::convert_key(&Some(value))?, bytes);
    assert_eq!(C::convert_value(&Some(value))?.as_ref(), Some(&bytes));
    assert_eq!(
        C::convert_back_net8::<Option<Value>>(Some(&bytes))?,
        Some(value)
    );
    for data in [&[][..], &[1][..], &[0, 127, 253][..]] {
        let error = C::convert_back_net8::<Option<Value>>(Some(data)).unwrap_err();
        use dbreeze::utils::FieldError;
        assert_eq!(
            FieldError::from_io(&error),
            Some(FieldError::InvalidOperation)
        );
    }
    assert_eq!(to_index(2, &[&Some(value)])?, [2, 127, 253]);
    bytes.push(8);
    assert!(Value::decode(&bytes).is_err());
    assert_eq!(C::convert_back_net8::<Value>(Some(&bytes))?, value);
    Ok(())
}

#[test]
fn nullable_enum_values_use_the_custom_pair_while_keys_remain_native() -> Result<()> {
    use dbreeze::data_types::{Net8CustomSerializator, Net8DataTypesConvertor};
    let c = Net8DataTypesConvertor::default();
    let mut codec = Net8CustomSerializator::default();
    let value = Some(Value::new(Code::Failed));
    let bytes = value.encode()?;
    assert_eq!(
        c.convert_value_with_codec(Some(&value), &codec)?,
        Some(bytes.clone())
    );
    assert_eq!(
        c.convert_back_with_codec::<Option<Value>>(Some(&bytes), &codec)?,
        value
    );
    codec.byte_array_serializator = Some(Box::new(|v| {
        assert!(v.unwrap().is::<Value>());
        Ok(Some(vec![0x12, 0x34]))
    }));
    let e = c
        .convert_back_with_codec::<Option<Value>>(Some(&bytes), &codec)
        .unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::UnsupportedType
    );
    codec.byte_array_deserializator = Some(Box::new(move |v, t| {
        assert_eq!(v, Some(&[0x12, 0x34][..]));
        assert_eq!(t, std::any::TypeId::of::<Option<Value>>());
        Ok(Some(Box::new(Value::new(Code::Failed))))
    }));
    let custom = c.convert_value_with_codec(Some(&value), &codec)?;
    assert_eq!(custom.as_deref(), Some(&[0x12, 0x34][..]));
    assert_eq!(
        c.convert_back_with_codec::<Option<Value>>(custom.as_deref(), &codec)?,
        value
    );
    assert_eq!(c.convert_key(Some(&value))?, Some(bytes));
    codec.byte_array_serializator = None;
    let e = c
        .convert_value_with_codec(Some(&value), &codec)
        .unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::UnsupportedType
    );
    assert_eq!(
        c.convert_value_with_codec(Some(&None::<Value>), &codec)?,
        None
    );
    assert_eq!(
        c.convert_back_with_codec::<Option<Value>>(None, &codec)?,
        None
    );
    Ok(())
}

#[test]
fn nullable_enum_keys_and_values_work_in_main_and_nested_tables() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["codes", "children"])?;
    let zero = Some(Value::default());
    let unnamed = Some(Value::from_raw(i16::MIN));
    tx.insert("codes", unnamed, zero)?;
    tx.insert("codes", zero, None::<Value>)?;
    tx.insert_table("children", 1, 0)?.insert(unnamed, zero)?;
    let e = tx.insert("codes", None::<Value>, zero).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::NullKey
    );
    tx.commit()?;
    let row = tx.select::<_, Option<Value>>("codes", unnamed)?;
    assert_eq!(row.key_net8()?, unnamed);
    assert_eq!(row.value_net8()?, zero);
    let nil = tx.select::<_, Option<Value>>("codes", zero)?;
    assert!(nil.exists());
    assert_eq!(nil.value_net8()?, None);
    assert_eq!(
        tx.select_table("children", 1, 0)?
            .select::<Value>(unnamed)?,
        zero
    );
    assert_eq!(tx.count("codes")?, 2);
    Ok(())
}

use dbreeze::{
    data_types::{DbMJson, DbXml, EnumProperty, JsonSerializator as Json, XmlNeighbourSelection64},
    vector::NeighbourSelection,
};
use std::collections::BTreeMap;

#[test]
fn signed_json_integer_minus_zero_is_distinct_from_fraction_or_exponent() -> Result<()> {
    macro_rules! signed{($($t:ty),+) => { $(
        assert_eq!(Json::deserialize_mjson::<$t>(" \r\n-0\t")?,0);
        assert_eq!(Json::deserialize_mjson::<Vec<Option<$t>>>("[null,-0,1]")?,[None,Some(0),Some(1)]);
        assert_eq!(Json::deserialize_mjson::<$t>(&<$t>::MIN.to_string())?,<$t>::MIN);
        assert_eq!(Json::deserialize_mjson::<$t>(&<$t>::MAX.to_string())?,<$t>::MAX);
        for bad in ["-0.0","0e0","-00","\"-0\"","+0","-0-0","null","false","[0]","{}"]{
            assert!(Json::deserialize_mjson::<$t>(bad).is_err(),"{bad}");
        }
    )+}}
    signed!(i8, i16, i32, i64);
    assert!(Json::deserialize_mjson::<u32>("-0").is_err());
    assert_eq!(
        Json::deserialize_mjson::<StorageMode>("-0")?,
        StorageMode::Disk
    );
    assert!(Json::deserialize_mjson::<StorageMode>("-1").is_err());
    assert_eq!(
        Json::deserialize_mjson::<EnumValue<StorageMode>>("-1")?.raw(),
        -1
    );
    Ok(())
}

#[test]
fn enum_json_uses_names_only_in_property_position() -> Result<()> {
    let values = vec![
        None,
        Some(Value::new(Code::Failed)),
        Some(Value::from_raw(i16::MAX)),
    ];
    let wrapper = DbMJson::new(values.clone())?;
    assert_eq!(wrapper.serialized_object(), "[null,-3,32767]");
    assert_eq!(wrapper.get()?, Some(values));
    type Property = EnumProperty<StorageMode>;
    type Map = BTreeMap<Property, EnumValue<StorageMode>>;
    let read: Map = Json::deserialize_mjson(r#"{" -1 ":2,"dIsK":-1,"DISK, MEMORY":0,"+2":1}"#)?;
    assert_eq!(read[&Property::from(StorageMode::Disk)].raw(), -1);
    assert_eq!(
        Json::serialize_mjson(&read)?,
        r#"{"-1":2,"DISK":-1,"MEMORY":0,"RemoteInstance":1}"#
    );
    for bad in ["unknown", "0, MEMORY", "MEMORY,", "2147483648", ""] {
        assert!(Json::deserialize_mjson::<Map>(&format!(r#"{{"{bad}":0}}"#)).is_err());
    }
    Ok(())
}

#[test]
fn xml_enums_preserve_clr_case_and_nested_type_parameters() -> Result<()> {
    assert_eq!(
        DbXml::new(StorageMode::Disk)?.serialized_object(),
        "<eStorage>DISK</eStorage>"
    );
    for s in [" DISK ", "0", "disk", "", "unknown"] {
        assert!(
            DbXml::<StorageMode>::from_serialized(format!("<eStorage>{s}</eStorage>"))
                .get()
                .is_err()
        );
    }
    assert!(DbXml::new(EnumValue::<StorageMode>::from_raw(-1)).is_err());
    let modes = vec![
        Some(StorageMode::RemoteInstance),
        None,
        Some(StorageMode::Memory),
    ];
    let wrapped = DbXml::new(modes.clone())?;
    assert!(
        wrapped
            .serialized_object()
            .contains("<eStorage xsi:nil=\"true\" />")
    );
    assert_eq!(wrapped.get()?, Some(modes));
    let single = DbXml::new(NeighbourSelection::Simple)?;
    let double = DbXml::new(XmlNeighbourSelection64(NeighbourSelection::Simple))?;
    assert_eq!(
        single.serialized_object().replace("OfSingle", "OfDouble"),
        double.serialized_object()
    );
    assert!(
        DbXml::<NeighbourSelection>::from_serialized(double.serialized_object())
            .get()
            .is_err()
    );
    Ok(())
}
