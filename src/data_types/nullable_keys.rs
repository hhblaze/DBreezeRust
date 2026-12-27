//! Null CLR references do not denote the empty key. A populated
//! `Nullable<T>` is a distinct (unsupported) key type, even for an integer.
use super::{
    DateTime, DbAscii, DbObject, DbUnicode, DbUtf8, Decimal, DecimalBits, Decode, Encode,
    FromDbValue, Guid, Key, Utf16String, Utf16Unit,
};
use crate::{
    Result,
    exceptions::{DBreezeErrorCode, DBreezeException},
    utils::FieldError,
};
use std::borrow::Cow;

fn unsupported<T>(name: &str) -> Result<T> {
    Err(DBreezeException::throw(DBreezeErrorCode::UnsupportedType, name, None)?.into())
}

macro_rules! nullable_keys {
    ($($t:ty=>$name:literal),+$(,)?)=>{$(
        impl Key for Option<$t>{
            fn is_null_key(&self)->bool{self.is_none()}
            fn encode_key(&self)->Result<Vec<u8>>{
                if self.is_none(){return Err(FieldError::ArgumentNull.into())}
                unsupported(concat!("System.Nullable`1[System.",$name,"]"))
            }
        }
    )+}
}
nullable_keys!(
    u8=>"Byte",i8=>"SByte",u16=>"UInt16",i16=>"Int16",u32=>"UInt32",i32=>"Int32",
    u64=>"UInt64",i64=>"Int64",f32=>"Single",f64=>"Double",bool=>"Boolean",
    Utf16Unit=>"Char",char=>"Char",DateTime=>"DateTime",Decimal=>"Decimal",
    DecimalBits=>"Decimal",Guid=>"Guid",
);

// Guid? has no entry in DBreeze.Net8's nullable converter dictionary.
// In an object array a non-null Guid? is boxed as Guid.
const NULLABLE_GUID: &str = "System.Nullable`1[System.Guid]";
impl Encode for Option<Guid> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.encode_key()
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        if self.is_none() {
            Ok(None)
        } else {
            unsupported(NULLABLE_GUID)
        }
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(Encode::encode).transpose()
    }
    boxed_nullable!();
}
impl Decode for Option<Guid> {
    fn decode(_bytes: &[u8]) -> Result<Self> {
        unsupported(NULLABLE_GUID)
    }
}
impl FromDbValue for Option<Guid> {
    type Output = Self;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
        bytes.map_or(Ok(None), |_| unsupported(NULLABLE_GUID))
    }
}

macro_rules! references{
    ($($t:ty),+$(,)?)=>{$(
        impl Encode for Option<$t>{
            fn encode(&self)->Result<Vec<u8>>{self.encode_key()}
            fn encode_value(&self)->Result<Option<Vec<u8>>>{self.as_ref().map_or(Ok(None), Encode::encode_value)}
            boxed_nullable!();
        }
        impl Key for Option<$t>{
            fn matches_reloaded_key(&self)->bool{self.as_ref().is_some_and(Key::matches_reloaded_key)}
            fn is_null_key(&self)->bool{self.is_none()}
            fn encode_key(&self)->Result<Vec<u8>>{
                self.as_ref().ok_or(FieldError::ArgumentNull)?.encode_key()
            }
            fn key_bytes<'a>(&'a self,scratch:&'a mut [u8;16])->Result<Cow<'a,[u8]>>{
                self.as_ref().ok_or(FieldError::ArgumentNull)?.key_bytes(scratch)
            }
        }
    )+}
}
references!(
    String,
    &str,
    Vec<u8>,
    &[u8],
    Utf16String,
    DbAscii,
    DbUnicode,
    DbUtf8
);
macro_rules! owned {
    ($($t:ty),+$(,)?)=>{$(
        impl Decode for Option<$t>{
            fn decode(bytes:&[u8])->Result<Self>{<$t>::decode(bytes).map(Some)}
            fn decode_merge_key(bytes:&mut Vec<u8>)->Result<Self>{<$t>::decode_merge_key(bytes).map(Some)}
        }
        impl FromDbValue for Option<$t>{
            type Output=Self;
            fn from_db_value(bytes:Option<&[u8]>)->Result<Self>{bytes.map(<$t>::decode).transpose()}
        }
    )+}
}
owned!(
    String,
    Vec<u8>,
    Utf16String,
    DbAscii,
    DbUnicode,
    DbUtf8,
    DbObject
);
impl Key for Option<DbObject> {
    fn is_null_key(&self) -> bool {
        self.is_none()
    }
    fn encode_key(&self) -> Result<Vec<u8>> {
        self.as_ref().ok_or(FieldError::ArgumentNull)?.encode_key()
    }
}
