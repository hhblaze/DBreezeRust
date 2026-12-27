//! Named DBreeze text encodings and full-row conversion.
use super::{Decode, Encode, Key};
use crate::Result;

pub struct DataTypesConvertor;

/// The System.Object type marker. Standalone conversions reject it.
/// Object arrays instead dispatch on the runtime type. Use
/// [DataTypesConvertor::box_encoded] to retain a generic or custom codec.
pub type DbObject = Box<dyn std::any::Any>;
fn unsupported_object<T>() -> Result<T> {
    use crate::exceptions::{DBreezeErrorCode, DBreezeException};
    Err(DBreezeException::throw(DBreezeErrorCode::UnsupportedType, "System.Object", None)?.into())
}
fn runtime_codec(value: &dyn std::any::Any) -> Result<&dyn Encode> {
    use super::{DateTime, DbText, Decimal, DecimalBits, EnumValue, Guid, Utf16String, Utf16Unit};
    use crate::{
        LockMode, StorageMode,
        exceptions::DBreezeErrorCode,
        utils::biser::{
            Compression,
            json::{DateTimeStyle, JsonStringStyle},
        },
        vector::{NeighbourSelection, TurboQuantMode},
    };
    if let Some(codec) = value.downcast_ref::<Box<dyn Encode>>() {
        return Ok(codec.as_ref());
    }
    macro_rules! recognize {
        ($($ty:ty),+$(,)?)=>{$(
            if let Some(known)=value.downcast_ref::<$ty>(){return Ok(known)}
        )+}
    }
    macro_rules! nullable {
        ($($ty:ty),+$(,)?)=>{recognize!($($ty,Option<$ty>),+)}
    }
    nullable!(
        i32,
        i64,
        u8,
        String,
        Vec<u8>,
        u32,
        u64,
        i8,
        u16,
        i16,
        bool,
        char,
        Utf16Unit,
        f32,
        f64,
        DateTime,
        Decimal,
        DecimalBits,
        Guid,
        DbAscii,
        DbUnicode,
        DbUtf8,
        Utf16String,
        &'static str,
        &'static [u8]
    );
    recognize!(DbText<DbAscii>, DbText<DbUtf8>, DbText<DbUnicode>);
    macro_rules! enums {
        ($($ty:ty),+)=>{recognize!($($ty,EnumValue<$ty>,Option<EnumValue<$ty>>),+)}
    }
    enums!(
        StorageMode,
        LockMode,
        DBreezeErrorCode,
        Compression,
        DateTimeStyle,
        JsonStringStyle,
        TurboQuantMode,
        NeighbourSelection
    );
    unsupported_object()
}
impl Encode for DbObject {
    fn encode(&self) -> Result<Vec<u8>> {
        unsupported_object()
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        runtime_codec(self.as_ref())?.encode_boxed()
    }
    fn boxed_bytes<'a>(
        &'a self,
        scratch: &'a mut [u8; 16],
    ) -> Result<Option<std::borrow::Cow<'a, [u8]>>> {
        runtime_codec(self.as_ref())?.boxed_bytes(scratch)
    }
}
impl Key for DbObject {}
impl Encode for Option<DbObject> {
    boxed_nullable!();
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map_or(Ok(None), Encode::encode_boxed)
    }
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(self.encode_value()?.unwrap_or_default())
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(Encode::encode).transpose()
    }
}
impl Decode for DbObject {
    fn decode(_bytes: &[u8]) -> Result<Self> {
        unsupported_object()
    }
}
impl DataTypesConvertor {
    /// Store the concrete codec alongside a type-erased object array element.
    /// A heterogeneous slice of &dyn Encode needs no extra box.
    pub fn box_encoded(value: impl Encode + 'static) -> DbObject {
        Box::new(Box::new(value) as Box<dyn Encode>)
    }
    pub fn type_object() -> std::any::TypeId {
        std::any::TypeId::of::<DbObject>()
    }
}
impl DataTypesConvertor {
    pub fn convert_key<T: Key + ?Sized>(key: &T) -> Result<Vec<u8>> {
        key.encode_key()
    }
    /// Convert a possibly null key without confusing a null array with
    /// a valid zero-length key. Table operations require a non-null key.
    pub fn convert_optional_key<T: Key + ?Sized>(key: Option<&T>) -> Result<Option<Vec<u8>>> {
        key.map_or(Ok(None), Key::encode_optional_key)
    }
    pub fn convert_value<T: Encode + ?Sized>(value: &T) -> Result<Option<Vec<u8>>> {
        value.encode_value()
    }
    pub fn convert_back<T: Decode>(bytes: Option<&[u8]>) -> Result<Option<T>> {
        bytes.map(T::decode).transpose()
    }
}

macro_rules! text_type {
    ($name:ident) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub String);
        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
            pub fn from_bytes(bytes: &[u8]) -> Self {
                Self::decode_lossy(bytes)
            }
            pub fn get(&self) -> &str {
                &self.0
            }
            pub fn set(&mut self, value: impl Into<String>) {
                self.0 = value.into();
            }
            pub fn get_bytes(&self) -> Vec<u8> {
                self.encoded()
            }
        }
        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self(s)
            }
        }
        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self(s.to_owned())
            }
        }
        impl From<$name> for String {
            fn from(s: $name) -> Self {
                s.0
            }
        }
        impl std::ops::Deref for $name {
            type Target = str;
            fn deref(&self) -> &str {
                &self.0
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
        impl Encode for $name {
            fn encode(&self) -> Result<Vec<u8>> {
                Ok(self.encoded())
            }
        }
        impl Decode for $name {
            fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
                let key = Self::decode(bytes)?;
                *bytes = key.encoded();
                Ok(key)
            }
            fn decode(b: &[u8]) -> Result<Self> {
                Ok(Self::decode_lossy(b))
            }
        }
        impl Key for $name {
            // The CLR text wrappers are classes without an equality override.
            fn matches_reloaded_key(&self) -> bool {
                false
            }
        }
    };
}
text_type!(DbUtf8);
text_type!(DbAscii);
text_type!(DbUnicode);

impl DbUtf8 {
    fn encoded(&self) -> Vec<u8> {
        self.0.as_bytes().to_vec()
    }
    fn decode_lossy(b: &[u8]) -> Self {
        Self(String::from_utf8_lossy(b).into_owned())
    }
}
impl DbAscii {
    fn encoded(&self) -> Vec<u8> {
        self.0
            .encode_utf16()
            .map(|u| if u < 128 { u as u8 } else { b'?' })
            .collect()
    }
    fn decode_lossy(b: &[u8]) -> Self {
        Self(
            b.iter()
                .map(|&x| if x < 128 { x as char } else { '?' })
                .collect(),
        )
    }
}
impl DbUnicode {
    fn encoded(&self) -> Vec<u8> {
        self.0.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    fn decode_lossy(b: &[u8]) -> Self {
        let units = b.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes);
        let mut text = char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>();
        if !b.len().is_multiple_of(2) {
            text.push(char::REPLACEMENT_CHARACTER);
        }
        Self(text)
    }
}
