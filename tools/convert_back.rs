use dbreeze::{
    Result,
    data_types::{
        DataTypesConvertor as C, DateTime, DbAscii, DbObject, DbText, DbUnicode, DbUtf8,
        DecimalBits, FromDbValue, Guid, Utf16String, Utf16Unit,
    },
    exceptions::{DBreezeErrorCode, DBreezeException},
    utils::FieldError,
};
use std::{
    any::TypeId,
    collections::HashSet,
    io::{BufWriter, Write},
};

mod clr_raw;
use clr_raw::Raw;

fn classify(result: Result<impl Raw>) -> (i16, Vec<u8>) {
    let tag = match result {
        Ok(v) => match v.raw() {
            Some(data) => return (i16::try_from(data.len()).unwrap(), data),
            None => -1,
        },
        Err(error) => match FieldError::from_io(&error) {
            Some(FieldError::IndexOutOfRange) => -2,
            Some(FieldError::ArgumentOutOfRange) => -3,
            Some(FieldError::Argument) => -4,
            Some(FieldError::Overflow) => -5,
            _ if DBreezeException::from_io(&error)
                .is_some_and(|e| e.code == DBreezeErrorCode::UnsupportedType) =>
            {
                -6
            }
            _ => panic!("{error:?}"),
        },
    };
    (tag, Vec::new())
}
fn block<T: FromDbValue + 'static>(
    out: &mut impl Write,
    seen: &mut HashSet<TypeId>,
    name: &str,
    marker: TypeId,
) -> Result<()>
where
    T::Output: Raw,
{
    assert_eq!(TypeId::of::<T>(), marker);
    assert!(seen.insert(marker));
    let mut body = Vec::new();
    let mut count = 0;
    let mut read = |field: Option<&[u8]>| {
        let (tag, data) = classify(C::convert_back_net8::<T>(field));
        count += 1;
        body.extend_from_slice(&tag.to_le_bytes());
        body.extend_from_slice(&data);
    };
    read(None);
    read(Some(&[]));
    for len in 1..=20 {
        let mut field = vec![0; len];
        for first in 0..=255u8 {
            for (i, b) in field.iter_mut().enumerate() {
                *b = (first as usize + 173 * i) as u8
            }
            read(Some(&field));
            field.fill(first);
            read(Some(&field));
        }
    }
    read(Some(&[0, 216, 0, 220]));
    read(Some(&[1, 0, 216, 0, 220]));
    read(Some(&[0xC0, 0x80, 0xF0, 0x9F, 0x90]));
    writeln!(out, "{name}\t{count}\t{}", body.len())?;
    out.write_all(&body)
}
impl Raw for String {
    fn raw(self) -> Option<Vec<u8>> {
        Some(self.encode_utf16().flat_map(u16::to_le_bytes).collect())
    }
}
impl Raw for DbAscii {
    fn raw(self) -> Option<Vec<u8>> {
        self.0.raw()
    }
}

fn display(value: Result<impl Raw>) -> String {
    let (tag, data) = classify(value);
    if tag < 0 {
        tag.to_string()
    } else {
        dbreeze::utils::BytesProcessing::to_hex(&data)
    }
}
fn show<K: FromDbValue, V: FromDbValue>(name: &str, row: dbreeze::Row<'_, K, V>)
where
    K::Output: Raw,
    V::Output: Raw,
{
    let value = display(row.value_net8());
    assert_eq!(value, display(row.value_net8()));
    println!(
        "{name} {} {} {value}",
        u8::from(row.exists()),
        display(row.key_net8())
    );
}
fn disk(op: &str, path: &str) -> Result<()> {
    let engine = dbreeze::DBreezeEngine::open(path)?;
    let mut tx = engine.get_transaction()?;
    let data: [Option<&[u8]>; 16] = [
        None,
        Some(&[]),
        Some(&[0]),
        Some(&[1]),
        Some(&[2]),
        Some(&[255]),
        Some(&[0x80, 0, 0, 23]),
        Some(&[0x81, 0, 0, 0, 7]),
        Some(&[0, 216, 0, 220]),
        Some(&[0, 216]),
        Some(&[0xf0, 0x9f, 0x90]),
        Some(&[255; 8]),
        Some(&[0; 9]),
        Some(&[0; 15]),
        Some(&[0; 16]),
        Some(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]),
    ];
    if op == "create" || op == "edit" {
        tx.synchronize_tables(&["data", "parent", "single", "double", "ascii"])?;
        for parent in [false, true] {
            let mut list = data;
            if op == "edit" {
                list.reverse();
            }
            for (i, payload) in list.iter().enumerate() {
                let id = i as i32 + 1;
                let remove = op == "edit" && id % 3 == 0;
                if parent {
                    let mut t = tx.insert_table("parent", 10, 0)?;
                    if remove {
                        t.remove_key(id)?;
                    } else if let Some(bytes) = payload {
                        t.insert(id, *bytes)?;
                    } else {
                        t.insert(id, None::<i32>)?;
                    }
                } else if remove {
                    tx.remove_key("data", id)?;
                } else if let Some(bytes) = payload {
                    tx.insert("data", id, *bytes)?;
                } else {
                    tx.insert_null("data", id)?;
                }
            }
        }
        tx.insert("single", 1.0000001_f32, 5)?;
        tx.insert("double", f64::MAX, 6)?;
        tx.insert("ascii", DbAscii::new("東京"), 7)?;
        tx.commit()?;
    } else {
        assert_eq!(op, "read");
    }
    for lazy in [true, false] {
        tx.values_lazy_loading_is_on = lazy;
        let mut nested = tx.select_table("parent", 10, 0)?;
        nested.values_lazy_loading_is_on = lazy;
        macro_rules! probe {
            ($label:literal,$ty:ty) => {
                for id in 1..=17 {
                    show($label, tx.select::<i32, $ty>("data", id)?);
                    show($label, nested.select_row::<i32, $ty>(id)?);
                }
            };
        }
        probe!("TYPE_SBYTE", i8);
        probe!("TYPE_SBYTE_NULL", Option<i8>);
        probe!("TYPE_BYTE", u8);
        probe!("TYPE_BYTE_NULL", Option<u8>);
        probe!("TYPE_SHORT", i16);
        probe!("TYPE_SHORT_NULL", Option<i16>);
        probe!("TYPE_USHORT", u16);
        probe!("TYPE_USHORT_NULL", Option<u16>);
        probe!("TYPE_INT", i32);
        probe!("TYPE_INT_NULL", Option<i32>);
        probe!("TYPE_UINT", u32);
        probe!("TYPE_UINT_NULL", Option<u32>);
        probe!("TYPE_LONG", i64);
        probe!("TYPE_LONG_NULL", Option<i64>);
        probe!("TYPE_ULONG", u64);
        probe!("TYPE_ULONG_NULL", Option<u64>);
        probe!("TYPE_BOOL", bool);
        probe!("TYPE_BOOL_NULL", Option<bool>);
        probe!("TYPE_CHAR", Utf16Unit);
        probe!("TYPE_CHAR_NULL", Option<Utf16Unit>);
        probe!("TYPE_DATETIME", DateTime);
        probe!("TYPE_DATETIME_NULL", Option<DateTime>);
        probe!("TYPE_DECIMAL", DecimalBits);
        probe!("TYPE_DECIMAL_NULL", Option<DecimalBits>);
        probe!("TYPE_FLOAT", f32);
        probe!("TYPE_FLOAT_NULL", Option<f32>);
        probe!("TYPE_DOUBLE", f64);
        probe!("TYPE_DOUBLE_NULL", Option<f64>);
        probe!("TYPE_GUID", Guid);
        probe!("TYPE_STRING", Utf16String);
        probe!("TYPE_BYTE_ARRAY", Vec<u8>);
        probe!("TYPE_DB_ASCII", DbText<DbAscii>);
        probe!("TYPE_DB_UNICODE", DbText<DbUnicode>);
        probe!("TYPE_DB_UTF8", DbText<DbUtf8>);
        probe!("TYPE_OBJECT", DbObject);
        show("single", tx.select::<f32, i32>("single", 1.0000001)?);
        show("double", tx.select::<f64, i32>("double", f64::MAX)?);
        show(
            "ascii",
            tx.select::<DbAscii, i32>("ascii", DbAscii::new("東京"))?,
        );
        show(
            "absent",
            tx.select::<String, String>("data", "absent".to_owned())?,
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    if let Some(op) = args.next() {
        return disk(&op, &args.next().unwrap());
    }
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut seen = HashSet::new();
    block::<i8>(&mut out, &mut seen, "TYPE_SBYTE", C::type_sbyte())?;
    block::<Option<i8>>(&mut out, &mut seen, "TYPE_SBYTE_NULL", C::type_sbyte_null())?;
    block::<u8>(&mut out, &mut seen, "TYPE_BYTE", C::type_byte())?;
    block::<Option<u8>>(&mut out, &mut seen, "TYPE_BYTE_NULL", C::type_byte_null())?;
    block::<i16>(&mut out, &mut seen, "TYPE_SHORT", C::type_short())?;
    block::<Option<i16>>(&mut out, &mut seen, "TYPE_SHORT_NULL", C::type_short_null())?;
    block::<u16>(&mut out, &mut seen, "TYPE_USHORT", C::type_ushort())?;
    block::<Option<u16>>(
        &mut out,
        &mut seen,
        "TYPE_USHORT_NULL",
        C::type_ushort_null(),
    )?;
    block::<i32>(&mut out, &mut seen, "TYPE_INT", C::type_int())?;
    block::<Option<i32>>(&mut out, &mut seen, "TYPE_INT_NULL", C::type_int_null())?;
    block::<u32>(&mut out, &mut seen, "TYPE_UINT", C::type_uint())?;
    block::<Option<u32>>(&mut out, &mut seen, "TYPE_UINT_NULL", C::type_uint_null())?;
    block::<i64>(&mut out, &mut seen, "TYPE_LONG", C::type_long())?;
    block::<Option<i64>>(&mut out, &mut seen, "TYPE_LONG_NULL", C::type_long_null())?;
    block::<u64>(&mut out, &mut seen, "TYPE_ULONG", C::type_ulong())?;
    block::<Option<u64>>(&mut out, &mut seen, "TYPE_ULONG_NULL", C::type_ulong_null())?;
    block::<bool>(&mut out, &mut seen, "TYPE_BOOL", C::type_bool())?;
    block::<Option<bool>>(&mut out, &mut seen, "TYPE_BOOL_NULL", C::type_bool_null())?;
    block::<Utf16Unit>(&mut out, &mut seen, "TYPE_CHAR", C::type_char())?;
    block::<Option<Utf16Unit>>(&mut out, &mut seen, "TYPE_CHAR_NULL", C::type_char_null())?;
    block::<DateTime>(&mut out, &mut seen, "TYPE_DATETIME", C::type_datetime())?;
    block::<Option<DateTime>>(
        &mut out,
        &mut seen,
        "TYPE_DATETIME_NULL",
        C::type_datetime_null(),
    )?;
    block::<DecimalBits>(&mut out, &mut seen, "TYPE_DECIMAL", C::type_decimal())?;
    block::<Option<DecimalBits>>(
        &mut out,
        &mut seen,
        "TYPE_DECIMAL_NULL",
        C::type_decimal_null(),
    )?;
    block::<f32>(&mut out, &mut seen, "TYPE_FLOAT", C::type_float())?;
    block::<Option<f32>>(&mut out, &mut seen, "TYPE_FLOAT_NULL", C::type_float_null())?;
    block::<f64>(&mut out, &mut seen, "TYPE_DOUBLE", C::type_double())?;
    block::<Option<f64>>(
        &mut out,
        &mut seen,
        "TYPE_DOUBLE_NULL",
        C::type_double_null(),
    )?;
    block::<Guid>(&mut out, &mut seen, "TYPE_GUID", C::type_guid())?;
    block::<Utf16String>(&mut out, &mut seen, "TYPE_STRING", C::type_string())?;
    block::<Vec<u8>>(&mut out, &mut seen, "TYPE_BYTE_ARRAY", C::type_byte_array())?;
    block::<DbText<DbAscii>>(&mut out, &mut seen, "TYPE_DB_ASCII", C::type_db_ascii())?;
    block::<DbText<DbUnicode>>(&mut out, &mut seen, "TYPE_DB_UNICODE", C::type_db_unicode())?;
    block::<DbText<DbUtf8>>(&mut out, &mut seen, "TYPE_DB_UTF8", C::type_db_utf8())?;
    block::<DbObject>(&mut out, &mut seen, "TYPE_OBJECT", C::type_object())?;
    out.flush()
}
