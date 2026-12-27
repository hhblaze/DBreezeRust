//! CLR defaults and array conversion are distinct from strict row decoding.
use super::{
    DataTypesConvertor, DateTime, DbAscii, DbCustomSerializer, DbMJson, DbObject, DbText,
    DbTextEncoding, DbUnicode, DbUtf8, DbXml, Decimal, DecimalBits, Decode, Guid, Utf16String,
    Utf16Unit,
};
use crate::{
    Result,
    utils::{FieldError, FromDbBytes},
};

/// Decode a complete value using the DBreeze.Net8 ConvertBack rules.
/// Each CLR value type has its own default for a missing payload.
/// Reference types produce `Option<Self>`. Nullable fields use `Option<T>`
/// directly, without an extra outer Option.
pub trait FromDbValue: Decode {
    type Output;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self::Output>;
}

macro_rules! scalars {
    ($($t:ty => $zero:expr),+ $(,)?) => {$(
        impl FromDbValue for $t{
            type Output=Self;
            fn from_db_value(bytes:Option<&[u8]>)->Result<Self>{
                bytes.map_or(Ok($zero),Self::from_db_bytes)
            }
        }
        impl FromDbValue for Option<$t>{
            type Output=Self;
            fn from_db_value(bytes:Option<&[u8]>)->Result<Self>{
                Self::from_optional_db_bytes(bytes)
            }
        }
    )+};
}
scalars! {
    u8=>0,i8=>0,i16=>0,u16=>0,i32=>0,u32=>0,i64=>0,u64=>0,
    bool=>false,char=>'\0',f32=>0.0,f64=>0.0,DateTime=>DateTime(0),
    Decimal=>Decimal{coefficient:0,scale:0},DecimalBits=>DecimalBits([0;4]),
}
impl FromDbValue for Utf16Unit {
    type Output = Self;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
        bytes.map_or(Ok(Self(0)), Self::decode)
    }
}
impl FromDbValue for Option<Utf16Unit> {
    type Output = Self;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
        bytes.map_or(Ok(None), Self::decode)
    }
}
impl FromDbValue for Guid {
    type Output = Self;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
        match bytes {
            None => Ok(Guid([0; 16])),
            Some(data) => Ok(Guid(data.try_into().map_err(|_| FieldError::Argument)?)),
        }
    }
}

macro_rules! reference {
    () => {
        type Output = Option<Self>;
        fn from_db_value(bytes: Option<&[u8]>) -> Result<Self::Output> {
            bytes.map(Self::decode).transpose()
        }
    };
}
impl FromDbValue for String {
    reference!();
}
impl FromDbValue for Utf16String {
    reference!();
}
impl FromDbValue for Vec<u8> {
    reference!();
}
impl FromDbValue for DbObject {
    reference!();
}
impl FromDbValue for DbUtf8 {
    reference!();
}
impl FromDbValue for DbAscii {
    reference!();
}
impl FromDbValue for DbUnicode {
    reference!();
}
impl<E: DbTextEncoding> FromDbValue for DbText<E> {
    reference!();
}
impl<T> FromDbValue for DbMJson<T> {
    reference!();
}
impl<T> FromDbValue for DbCustomSerializer<T> {
    reference!();
}
impl<T> FromDbValue for DbXml<T> {
    reference!();
}

impl DataTypesConvertor {
    /// Apply CLR defaults and the original field reader. For an explicit
    /// distinction between a null record and a stored default value use
    /// [Self::convert_back] or examine the original bytes instead.
    pub fn convert_back_net8<T: FromDbValue>(bytes: Option<&[u8]>) -> Result<T::Output> {
        T::from_db_value(bytes)
    }
}
