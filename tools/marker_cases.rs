use dbreeze::{
    DBreezeEngine, Result,
    data_types::{
        DataTypesConvertor as C, DateTime, DbAscii, DbEnum, DbObject, DbText, DbUnicode, DbUtf8,
        DecimalBits, EnumValue, Guid, Net8DataTypesConvertor as Types, RegistryField, Utf16String,
        Utf16Unit,
    },
    exceptions::{DBreezeErrorCode, DBreezeException},
    utils::FieldError,
};
use std::{any::TypeId, error::Error};
mod clr_raw;
use clr_raw::Raw;

#[derive(Clone, Copy)]
struct Code;
impl DbEnum for Code {
    type Repr = i32;
    fn to_repr(self) -> i32 {
        7
    }
    fn from_repr(v: i32) -> Option<Self> {
        (v == 7).then_some(Self)
    }
}

fn read(value: Result<impl Raw>) -> String {
    use std::fmt::Write;
    match value {
        Ok(v) => match v.raw() {
            None => "-".into(),
            Some(bytes) => {
                let mut out = String::with_capacity(bytes.len() * 2);
                for b in bytes {
                    write!(out, "{b:02X}").unwrap();
                }
                out
            }
        },
        Err(e) => {
            if e.to_string()
                .starts_with("DBreeze.Transaction.ObjectGetNewIdentity:")
            {
                return "Exception".into();
            }
            if let Some(error) = DBreezeException::from_io(&e) {
                match error.code {
                    DBreezeErrorCode::UnsupportedType => return "DBreezeException".into(),
                    DBreezeErrorCode::CustomDeserialization => {
                        return FieldError::from_io(
                            error
                                .source()
                                .unwrap()
                                .downcast_ref::<std::io::Error>()
                                .unwrap(),
                        )
                        .unwrap()
                        .exception_name()
                        .into();
                    }
                    DBreezeErrorCode::DatabaseNotOperable => {
                        return error
                            .source()
                            .unwrap()
                            .downcast_ref::<FieldError>()
                            .unwrap()
                            .exception_name()
                            .into();
                    }
                    _ => panic!("{e:?}"),
                }
            }
            FieldError::from_io(&e)
                .unwrap_or_else(|| panic!("{e:?}"))
                .exception_name()
                .into()
        }
    }
}

fn inspect(c: &Types, mode: &str, stage: &str) {
    fn sample<T: RegistryField>(
        c: &Types,
        mode: &str,
        stage: &str,
        name: &str,
        marker: Option<TypeId>,
        v: T,
    ) where
        T::Output: Raw,
    {
        let state = match marker {
            None => "null",
            Some(m) if m == TypeId::of::<T>() => "native",
            _ => "other",
        };
        let back = |b: Option<&[u8]>| read(c.convert_back::<T>(b));
        println!(
            "{mode} {stage} {name} {state} {} {} {} {} {} {}",
            read(c.convert_key(Some(&v))),
            read(c.convert_value(Some(&v))),
            back(None),
            back(Some(&[])),
            back(Some(&[1, 128, 0, 0, 7])),
            back(Some(&[0; 16]))
        );
    }
    sample::<i8>(c, mode, stage, "TYPE_SBYTE", c.type_sbyte, 7);
    sample::<Option<i8>>(
        c,
        mode,
        stage,
        "TYPE_SBYTE_NULL",
        c.type_sbyte_null,
        Some(7),
    );
    sample::<u8>(c, mode, stage, "TYPE_BYTE", c.type_byte, 7);
    sample::<Option<u8>>(c, mode, stage, "TYPE_BYTE_NULL", c.type_byte_null, Some(7));
    sample::<i16>(c, mode, stage, "TYPE_SHORT", c.type_short, 7);
    sample::<Option<i16>>(
        c,
        mode,
        stage,
        "TYPE_SHORT_NULL",
        c.type_short_null,
        Some(7),
    );
    sample::<u16>(c, mode, stage, "TYPE_USHORT", c.type_ushort, 7);
    sample::<Option<u16>>(
        c,
        mode,
        stage,
        "TYPE_USHORT_NULL",
        c.type_ushort_null,
        Some(7),
    );
    sample::<i32>(c, mode, stage, "TYPE_INT", c.type_int, 7);
    sample::<Option<i32>>(c, mode, stage, "TYPE_INT_NULL", c.type_int_null, Some(7));
    sample::<u32>(c, mode, stage, "TYPE_UINT", c.type_uint, 7);
    sample::<Option<u32>>(c, mode, stage, "TYPE_UINT_NULL", c.type_uint_null, Some(7));
    sample::<i64>(c, mode, stage, "TYPE_LONG", c.type_long, 7);
    sample::<Option<i64>>(c, mode, stage, "TYPE_LONG_NULL", c.type_long_null, Some(7));
    sample::<u64>(c, mode, stage, "TYPE_ULONG", c.type_ulong, 7);
    sample::<Option<u64>>(
        c,
        mode,
        stage,
        "TYPE_ULONG_NULL",
        c.type_ulong_null,
        Some(7),
    );
    sample::<bool>(c, mode, stage, "TYPE_BOOL", c.type_bool, true);
    sample::<Option<bool>>(
        c,
        mode,
        stage,
        "TYPE_BOOL_NULL",
        c.type_bool_null,
        Some(true),
    );
    sample::<Utf16Unit>(c, mode, stage, "TYPE_CHAR", c.type_char, Utf16Unit(65));
    sample::<Option<Utf16Unit>>(
        c,
        mode,
        stage,
        "TYPE_CHAR_NULL",
        c.type_char_null,
        Some(Utf16Unit(65)),
    );
    sample::<DateTime>(
        c,
        mode,
        stage,
        "TYPE_DATETIME",
        c.type_datetime,
        DateTime(7),
    );
    sample::<Option<DateTime>>(
        c,
        mode,
        stage,
        "TYPE_DATETIME_NULL",
        c.type_datetime_null,
        Some(DateTime(7)),
    );
    sample::<DecimalBits>(
        c,
        mode,
        stage,
        "TYPE_DECIMAL",
        c.type_decimal,
        DecimalBits([7, 0, 0, 0]),
    );
    sample::<Option<DecimalBits>>(
        c,
        mode,
        stage,
        "TYPE_DECIMAL_NULL",
        c.type_decimal_null,
        Some(DecimalBits([7, 0, 0, 0])),
    );
    sample::<f32>(c, mode, stage, "TYPE_FLOAT", c.type_float, 7.0);
    sample::<Option<f32>>(
        c,
        mode,
        stage,
        "TYPE_FLOAT_NULL",
        c.type_float_null,
        Some(7.0),
    );
    sample::<f64>(c, mode, stage, "TYPE_DOUBLE", c.type_double, 7.0);
    sample::<Option<f64>>(
        c,
        mode,
        stage,
        "TYPE_DOUBLE_NULL",
        c.type_double_null,
        Some(7.0),
    );
    sample::<Guid>(c, mode, stage, "TYPE_GUID", c.type_guid, Guid([0; 16]));
    sample::<Utf16String>(
        c,
        mode,
        stage,
        "TYPE_STRING",
        c.type_string,
        Utf16String(vec![65]),
    );
    sample::<Vec<u8>>(
        c,
        mode,
        stage,
        "TYPE_BYTE_ARRAY",
        c.type_byte_array,
        vec![7],
    );
    sample::<DbText<DbAscii>>(
        c,
        mode,
        stage,
        "TYPE_DB_ASCII",
        c.type_db_ascii,
        DbText::new(Some(vec![65])),
    );
    sample::<DbText<DbUnicode>>(
        c,
        mode,
        stage,
        "TYPE_DB_UNICODE",
        c.type_db_unicode,
        DbText::new(Some(vec![65])),
    );
    sample::<DbText<DbUtf8>>(
        c,
        mode,
        stage,
        "TYPE_DB_UTF8",
        c.type_db_utf8,
        DbText::new(Some(vec![65])),
    );
    sample::<DbObject>(
        c,
        mode,
        stage,
        "TYPE_OBJECT",
        c.type_object,
        Box::new(7_i32) as DbObject,
    );
    let value = EnumValue::new(Code);
    println!(
        "{mode} {stage} enum {} {} {}",
        read(c.convert_key(Some(&value))),
        read(c.convert_value(Some(&value))),
        read(
            c.convert_back::<EnumValue<Code>>(Some(&[128, 0, 0, 7]))
                .map(EnumValue::raw)
        )
    );
    println!(
        "{mode} {stage} null {} {} {}",
        read(c.convert_key(Some(&None::<i32>))),
        read(c.convert_value(Some(&None::<i32>))),
        read(c.convert_value::<DbObject>(None))
    );
    let obj: DbObject = Box::new(7_i32);
    println!(
        "{mode} {stage} delegates {} {} {} {}",
        read(c.convert_value_with(Some(&obj), |_| Ok(Some(vec![42])))),
        read(
            c.convert_back_with::<DbObject>(Some(&[1]), |_| Ok(Some(Box::new(7_i32))))
                .map(|v| v.map(|b| *b.downcast::<i32>().unwrap()))
        ),
        read(c.convert_value_with(Some(&7_i32), |_| Ok(Some(vec![42])))),
        read(c.convert_back_with::<i32>(Some(&[128, 0, 0, 7]), |_| Ok(7)))
    );
}

fn identities() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut c = Types::default();
    c.initialize()?;
    macro_rules! counter {
        ($t:ty,$f:ident) => {{
            let name = stringify!($f).to_uppercase();
            let mut tx = db.get_transaction()?;
            let value = read(tx.object_get_new_identity_net8::<$t>(&name, Some(&[0]), 0, &c));
            let saved = c.$f;
            c.$f = Some(C::type_byte());
            let failed = read(tx.object_get_new_identity_net8::<u8>(&name, Some(&[1]), 7, &c));
            c.$f = saved;
            println!("identities {name} results {value} {failed}");
            tx.commit()?;
            drop(tx);
            let tx = db.get_transaction()?;
            let data =
                |key: u8| -> Result<_> { tx.select::<_, Vec<u8>>(&name, vec![key])?.value() };
            println!(
                "identities {name} stored {} {}",
                read(data(0)),
                read(data(1))
            );
        }};
    }
    counter!(i64, type_long);
    counter!(i32, type_int);
    counter!(u64, type_ulong);
    counter!(u32, type_uint);
    counter!(i16, type_short);
    counter!(u16, type_ushort);
    let mut tx = db.get_transaction()?;
    c.type_long = Some(C::type_int());
    let failed = read(tx.object_get_new_identity_net8::<i32>("redirect", None, 1, &c));
    assert_eq!(c.type_long, Some(C::type_int()));
    tx.commit()?;
    println!(
        "identities TYPE_LONG priority {failed} {}",
        read(tx.select::<_, Vec<u8>>("redirect", vec![0])?.value())
    );
    Ok(())
}

use dbreeze::data_types::{Net8CustomSerializator as Codec, Net8DbCustomSerializer as Wrapper};
use std::{any::Any, cell::Cell};

impl Raw for EnumValue<Code> {
    fn raw(self) -> Option<Vec<u8>> {
        self.raw().raw()
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
fn utf(s: &str) -> Utf16String {
    Utf16String(s.encode_utf16().collect())
}
fn render<T: Raw + 'static>(value: Result<T>) -> String {
    match value {
        Ok(v) => {
            let bytes = if let Some(obj) = (&v as &dyn Any).downcast_ref::<Option<DbObject>>() {
                obj.as_ref().and_then(|b| {
                    if let Some(i) = b.downcast_ref::<i32>() {
                        i.raw()
                    } else if let Some(e) = b.downcast_ref::<EnumValue<Code>>() {
                        e.raw().raw()
                    } else if let Some(s) = b.downcast_ref::<Utf16String>() {
                        s.clone().raw()
                    } else {
                        b.downcast_ref::<Guid>().unwrap().raw()
                    }
                })
            } else {
                v.raw()
            };
            bytes.map_or("-".into(), |bytes| format!("+{}", hex(&bytes)))
        }
        Err(e) => {
            if let Some(db) = DBreezeException::from_io(&e) {
                let reason = db
                    .source()
                    .map(|e| {
                        FieldError::from_io(e.downcast_ref::<std::io::Error>().unwrap())
                            .unwrap()
                            .exception_name()
                    })
                    .unwrap_or("-");
                format!("db/{reason}")
            } else {
                FieldError::from_io(&e)
                    .unwrap_or_else(|| panic!("{e:?}"))
                    .exception_name()
                    .into()
            }
        }
    }
}

fn boxing() {
    macro_rules! source {
        ($name:ident,$ty:ty) => {{
            #[derive(Clone, Copy)]
            struct $name;
            impl DbEnum for $name {
                type Repr = $ty;
                fn to_repr(self) -> $ty {
                    (-3i64) as $ty
                }
                fn from_repr(_: $ty) -> Option<Self> {
                    Some(Self)
                }
            }
            let codec = Codec {
                deserializator: Some(Box::new(|_, _| {
                    Ok(Some(Codec::box_enum(EnumValue::new($name))))
                })),
                ..Default::default()
            };
            let name = stringify!($name);
            target!(codec, name, i8, u8, i16, u16, i32, u32, i64, u64);
            println!(
                "boxing {name} enum {} {}",
                read(codec.deserialize_custom::<EnumValue<Code>>(None)),
                read(codec.deserialize_custom::<Option<EnumValue<Code>>>(None))
            );
        }};
    }
    macro_rules! target{
        ($c:ident,$name:ident,$($ty:ty),+) => {$(
            println!("boxing {} {} {} {}",$name,stringify!($ty),read($c.deserialize_custom::<$ty>(None)),read($c.deserialize_custom::<Option<$ty>>(None)));
        )+}
    }
    source!(E8, i8);
    source!(U8, u8);
    source!(E16, i16);
    source!(U16, u16);
    source!(E32, i32);
    source!(U32, u32);
    source!(E64, i64);
    source!(U64, u64);
}

fn handlers() -> Result<()> {
    let mut types = Types::default();
    for phase in 0..3 {
        if phase == 1 {
            types.initialize()?;
        }
        if phase == 2 {
            types.type_object = Some(TypeId::of::<Option<Guid>>());
        }
        for mode in 0..8 {
            let writes = Cell::new(0);
            let reads = Cell::new(0);
            let encode = |v: Option<&dyn Any>| -> Result<Option<Utf16String>> {
                writes.set(writes.get() + 1);
                let kind = match v {
                    None => "-",
                    Some(v) if v.is::<i32>() => "i",
                    Some(v) if v.is::<EnumValue<Code>>() => "c",
                    Some(v) if v.is::<Guid>() => "g",
                    Some(v) if v.is::<Utf16String>() => "s",
                    Some(v) if v.is::<Vec<u8>>() => "b",
                    _ => "o",
                };
                Ok(match mode {
                    1 => None,
                    2 => Some(utf("")),
                    3 => return Err(FieldError::Format.into()),
                    4 => Some(Utf16String(vec![0xd800, 0, 0xd83d, 0xdc1d, 0xdfff])),
                    _ => Some(utf(&format!("{kind}{mode}"))),
                })
            };
            let decode = |s: Option<&[u16]>, t: TypeId| -> Result<Option<DbObject>> {
                reads.set(reads.get() + 1);
                let obj: DbObject = match mode {
                    1 => return Ok(None),
                    2 => Box::new(s.map_or(-1, |v| v.len() as i32)),
                    3 => return Err(FieldError::Format.into()),
                    4 => Box::new(Utf16String(
                        [&utf("ꙮ").0[..], s.unwrap_or_default()].concat(),
                    )),
                    5 => Codec::box_enum(EnumValue::new(Code)),
                    6 => Box::new(Guid([0; 16])),
                    _ if t == TypeId::of::<Utf16String>() => {
                        return Ok(s.map(|s| Box::new(Utf16String(s.to_vec())) as DbObject));
                    }
                    _ if t == TypeId::of::<Option<EnumValue<Code>>>()
                        || t == TypeId::of::<EnumValue<Code>>() =>
                    {
                        Codec::box_enum(EnumValue::new(Code))
                    }
                    _ if t == TypeId::of::<Option<Guid>>() => Box::new(Guid([0; 16])),
                    _ if t == TypeId::of::<Vec<u8>>() => Box::new(vec![7u8]),
                    _ => Box::new(42i32),
                };
                Ok(Some(obj))
            };
            let mut codec = Codec::default();
            if mode != 0 {
                codec.serializator = Some(Box::new(encode));
                codec.deserializator = Some(Box::new(decode));
                codec.byte_array_serializator = Some(Box::new(|v| {
                    Ok(encode(v)?.map(|s| String::from_utf16_lossy(&s.0).into_bytes()))
                }));
                codec.byte_array_deserializator = Some(Box::new(|bytes, t| {
                    decode(Some(&utf(&hex(bytes.unwrap())).0), t)
                }));
            }
            let name = format!("handlers {phase} {mode}");
            let flag = |x: bool| if x { "True" } else { "False" };
            println!(
                "{name} fields {} {} {} {}",
                flag(codec.serializator.is_some()),
                flag(codec.deserializator.is_some()),
                flag(codec.byte_array_serializator.is_some()),
                flag(codec.byte_array_deserializator.is_some())
            );
            fn sample<T: RegistryField>(
                types: &Types,
                codec: &mut Codec,
                name: &str,
                label: &str,
                value: Option<&T>,
                writes: &Cell<i32>,
                reads: &Cell<i32>,
            ) -> Result<()>
            where
                T::Output: Raw + 'static,
            {
                println!(
                    "{name} {label} encode {} {} {} {}",
                    render(codec.serialize_custom(value.and_then(RegistryField::boxed_ref))),
                    render(types.convert_key(value)),
                    render(types.convert_value_with_codec(value, codec)),
                    writes.get()
                );
                for s in [
                    None,
                    Some(&[][..]),
                    Some(&utf("Я🐝").0[..]),
                    Some(&[0xd87f]),
                ] {
                    println!(
                        "{name} {label} decode {} {}",
                        render(codec.deserialize_custom::<T>(s)),
                        reads.get()
                    );
                }
                for b in [
                    None,
                    Some(&[][..]),
                    Some(&[1, 128, 0, 0, 7]),
                    Some(&[0; 16]),
                ] {
                    println!(
                        "{name} {label} bytes {} {}",
                        render(types.convert_back_with_codec::<T>(b, codec)),
                        reads.get()
                    );
                }
                for kind in 0..3 {
                    let w = match kind {
                        0 => Ok(Wrapper::<T>::default()),
                        1 => Wrapper::new(value, codec),
                        _ => Wrapper::from_object(value.and_then(RegistryField::boxed_ref), codec),
                    };
                    let result = match w {
                        Err(e) => render::<Vec<u8>>(Err(e)),
                        Ok(w) => {
                            let mut result = format!(
                                "{} {} {} {}",
                                render(Ok(w.serialized_object().map(|s| Utf16String(s.to_vec())))),
                                render(types.convert_key(Some(&w))),
                                render(types.convert_value_with_codec(Some(&w), codec)),
                                render(w.get(codec))
                            );
                            let saved = codec.deserializator.take();
                            result.push(' ');
                            result.push_str(&render(w.get(codec)));
                            codec.deserializator = saved;
                            result
                        }
                    };
                    println!(
                        "{name} {label} wrap {kind} {result} {} {}",
                        writes.get(),
                        reads.get()
                    );
                }
                for b in [
                    None,
                    Some(&[][..]),
                    Some(&[0, 255, 194, 128]),
                    Some(&[237, 160, 128, 65]),
                ] {
                    let result = match types.convert_back_with_codec::<Wrapper<T>>(b, codec)? {
                        None => "null".into(),
                        Some(w) => format!(
                            "{} {} {}",
                            render(Ok(w.serialized_object().map(|s| Utf16String(s.to_vec())))),
                            render(w.get(codec)),
                            render(types.convert_value_with_codec(Some(&w), codec))
                        ),
                    };
                    println!("{name} {label} load {result} {}", reads.get());
                }
                Ok(())
            }
            macro_rules! run {
                ($l:literal,$v:expr) => {
                    sample(&types, &mut codec, &name, $l, $v, &writes, &reads)?
                };
            }
            run!("i", Some(&7i32));
            run!("nullable", Some(&Some(7i32)));
            run!("absent", Some(&None::<i32>));
            run!("text", Some(&utf("ab")));
            run!("null", None::<&Utf16String>);
            run!("object", Some(&(Box::new(7i32) as DbObject)));
            run!("array", Some(&vec![42u8, 32]));
            run!("guid", Some(&Some(Guid([0; 16]))));
            run!("enum", Some(&EnumValue::new(Code)));
            run!("optional", Some(&Some(EnumValue::new(Code))));
            run!("empty", Some(&None::<EnumValue<Code>>));
        }
    }
    Ok(())
}

fn run(mode: &str) -> Result<()> {
    if mode == "boxing" {
        boxing();
        return Ok(());
    }
    if mode == "handlers" {
        return handlers();
    }
    if mode == "identities" {
        return identities();
    }
    let mut c = Types::default();
    inspect(&c, mode, "cold");
    macro_rules! fields{
        ($($field:ident),+)=>{{
            match mode{
                "normal"=>{},
                "duplicate"=>c.type_int=c.type_uint,
                "swap"=>std::mem::swap(&mut c.type_int,&mut c.type_uint),
                "nullable"=>std::mem::swap(&mut c.type_int,&mut c.type_int_null),
                "custom"=>{c.type_int=Some(TypeId::of::<std::time::Duration>()); c.type_object=Some(C::type_int())},
                $(s if s.eq_ignore_ascii_case(stringify!($field))=>c.$field=None,)+
                _=>panic!("{mode}"),
            }
            println!("{mode} init {}",read(c.initialize().map(|_|1u8)));
            inspect(&c,mode,"opened");
            $(c.$field=Some(C::$field());)+
            println!("{mode} retry {}",read(c.initialize().map(|_|1u8)));
            inspect(&c,mode,"restored");
            $(c.$field=None;)+
            inspect(&c,mode,"live");
        }}
    }
    fields!(
        type_sbyte,
        type_sbyte_null,
        type_byte,
        type_byte_null,
        type_short,
        type_short_null,
        type_ushort,
        type_ushort_null,
        type_int,
        type_int_null,
        type_uint,
        type_uint_null,
        type_long,
        type_long_null,
        type_ulong,
        type_ulong_null,
        type_bool,
        type_bool_null,
        type_char,
        type_char_null,
        type_datetime,
        type_datetime_null,
        type_decimal,
        type_decimal_null,
        type_float,
        type_float_null,
        type_double,
        type_double_null,
        type_guid,
        type_string,
        type_byte_array,
        type_db_ascii,
        type_db_unicode,
        type_db_utf8,
        type_object
    );
    Ok(())
}

fn main() -> Result<()> {
    for mode in std::env::args().skip(1) {
        run(&mode)?
    }
    Ok(())
}
