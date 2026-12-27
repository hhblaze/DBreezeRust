//! Built-in conversions depend on the concrete type, including before the
//! first engine opens. Mutable CLR marker fields are for inspection only.
use super::{
    DataTypesConvertor, DateTime, DbAscii, DbCustomSerializer, DbEnum, DbMJson, DbObject, DbText,
    DbUnicode, DbUtf8, DbXml, DecimalBits, EnumValue, FromDbValue, Guid, Net8DbCustomSerializer,
    Utf16String, Utf16Unit,
};
use crate::{
    Encode, Result,
    exceptions::{DBreezeErrorCode, DBreezeException},
    utils::FieldError,
};
use std::any::{Any, TypeId};

pub(super) fn unsupported<T: RegistryField, R>() -> Result<R> {
    Err(DBreezeException::throw(DBreezeErrorCode::UnsupportedType, T::CLR_NAME, None)?.into())
}

pub(super) fn downcast<T: 'static>(value: DbObject) -> Result<T> {
    value
        .downcast::<T>()
        .map(|v| *v)
        .map_err(|_| FieldError::InvalidCast.into())
}

/// Types with a defined CLR boxing convention for the mutable registry.
/// Use the canonical marker types returned by [DataTypesConvertor].
pub trait RegistryField: Encode + FromDbValue + 'static {
    #[doc(hidden)]
    const CLR_NAME: &'static str;
    #[doc(hidden)]
    const WRAPPER: bool = false;
    #[doc(hidden)]
    const NULLABLE_ENUM: bool = false;
    #[doc(hidden)]
    fn enum_type() -> Option<TypeId> {
        None
    }
    #[doc(hidden)]
    fn boxed_ref(&self) -> Option<&dyn Any> {
        Some(self)
    }
    #[doc(hidden)]
    fn cast(value: Option<DbObject>) -> Result<Self::Output>;
}

impl RegistryField for DbObject {
    const CLR_NAME: &'static str = "System.Object";
    fn boxed_ref(&self) -> Option<&dyn Any> {
        Some(self.as_ref())
    }
    fn cast(value: Option<DbObject>) -> Result<Self::Output> {
        Ok(value)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Value,
    Key,
    Integer,
}

macro_rules! representation {
    (scalar,$t:ty,$name:literal) => {
        impl RegistryField for $t {
            const CLR_NAME: &'static str = $name;
            fn cast(v: Option<DbObject>) -> Result<Self::Output> {
                downcast(v.ok_or(FieldError::NullReference)?)
            }
        }
    };
    (nullable,$t:ty,$name:literal) => {
        impl RegistryField for Option<$t> {
            const CLR_NAME: &'static str = concat!("System.Nullable`1[", $name, "]");
            fn boxed_ref(&self) -> Option<&dyn Any> {
                self.as_ref().map(|x| x as &dyn Any)
            }
            fn cast(v: Option<DbObject>) -> Result<Self::Output> {
                v.map(downcast).transpose()
            }
        }
    };
    (reference,$t:ty,$name:literal) => {
        impl RegistryField for $t {
            const CLR_NAME: &'static str = $name;
            fn cast(v: Option<DbObject>) -> Result<Self::Output> {
                v.map(downcast).transpose()
            }
        }
    };
}
macro_rules! marker_id {
    (nullable, $t:ty) => {
        TypeId::of::<Option<$t>>()
    };
    ($repr:ident, $t:ty) => {
        TypeId::of::<$t>()
    };
}

macro_rules! markers {
    ($($field:ident => $repr:ident $t:ty, $kind:ident, $name:literal;)+) => {
        $(representation!($repr,$t,$name);)+
        impl DataTypesConvertor {
            $(
                #[doc=concat!("Local type marker for ",$name," (",stringify!($repr),").")]
                pub fn $field()->TypeId{marker_id!($repr,$t)}
            )+
        }

        /// Writable public TYPE_* fields mirror DBreeze.Net8 1.144.
        /// Assignments are visible to callers but do not redirect codecs.
        #[derive(Clone)]
        pub struct Net8DataTypesConvertor {
            $(pub $field:Option<TypeId>,)+
            pub type_object:Option<TypeId>,
        }
        impl Default for Net8DataTypesConvertor {
            fn default()->Self{
                Self{
                    $($field:Some(DataTypesConvertor::$field()),)+
                    type_object:Some(DataTypesConvertor::type_object()),
                }
            }
        }
        impl Net8DataTypesConvertor {
            /// Retained for callers that initialize explicitly. All built-in
            /// codecs are available from the first conversion.
            pub fn initialize(&mut self) -> Result<()> { Ok(()) }

            // TypeId comparisons against concrete types fold away for
            // monomorphized callers. There is no per-engine registry.
            fn kind(id: TypeId) -> Option<Kind> {
                $(if id == marker_id!($repr,$t) {return Some(Kind::$kind);})+
                None
            }
        }
    };
}

// Only plain integers allow enum conversion. Boolean and nullable
// fields have no standalone key writer.
markers! {
    type_byte_array => reference Vec<u8>, Key, "System.Byte[]";
    type_ulong => scalar u64, Integer, "System.UInt64";
    type_ulong_null => nullable u64, Value, "System.UInt64";
    type_datetime => scalar DateTime, Key, "System.DateTime";
    type_datetime_null => nullable DateTime, Value, "System.DateTime";
    type_string => reference Utf16String, Key, "System.String";
    type_uint => scalar u32, Integer, "System.UInt32";
    type_uint_null => nullable u32, Value, "System.UInt32";
    type_decimal => scalar DecimalBits, Key, "System.Decimal";
    type_decimal_null => nullable DecimalBits, Value, "System.Decimal";
    type_int => scalar i32, Integer, "System.Int32";
    type_int_null => nullable i32, Value, "System.Int32";
    type_double => scalar f64, Key, "System.Double";
    type_double_null => nullable f64, Value, "System.Double";
    type_float => scalar f32, Key, "System.Single";
    type_float_null => nullable f32, Value, "System.Single";
    type_long => scalar i64, Integer, "System.Int64";
    type_long_null => nullable i64, Value, "System.Int64";
    type_short => scalar i16, Integer, "System.Int16";
    type_short_null => nullable i16, Value, "System.Int16";
    type_ushort => scalar u16, Integer, "System.UInt16";
    type_ushort_null => nullable u16, Value, "System.UInt16";
    type_db_ascii => reference DbText<DbAscii>, Key, "DBreeze.DataTypes.DbAscii";
    type_db_unicode => reference DbText<DbUnicode>, Key, "DBreeze.DataTypes.DbUnicode";
    type_db_utf8 => reference DbText<DbUtf8>, Key, "DBreeze.DataTypes.DbUTF8";
    type_byte => scalar u8, Integer, "System.Byte";
    type_byte_null => nullable u8, Value, "System.Byte";
    type_sbyte => scalar i8, Integer, "System.SByte";
    type_sbyte_null => nullable i8, Value, "System.SByte";
    type_bool => scalar bool, Value, "System.Boolean";
    type_bool_null => nullable bool, Value, "System.Boolean";
    type_char => scalar Utf16Unit, Key, "System.Char";
    type_char_null => nullable Utf16Unit, Value, "System.Char";
    type_guid => scalar Guid, Key, "System.Guid";
}

macro_rules! wrappers {
    ($($wrapper:ident),*)=>{$(
        impl<T:'static> RegistryField for $wrapper<T> {
            const CLR_NAME:&'static str=stringify!($wrapper);
            const WRAPPER:bool=true;
            fn cast(v:Option<DbObject>)->Result<Self::Output>{v.map(downcast).transpose()}
        }
    )*}
}
wrappers!(DbCustomSerializer, DbMJson, DbXml, Net8DbCustomSerializer);

// Nullable Guid still requires a custom codec.
representation!(nullable, Guid, "System.Guid");
impl<E: DbEnum + 'static> RegistryField for Option<EnumValue<E>>
where
    E::Repr: 'static,
{
    const CLR_NAME: &'static str = "System.Nullable`1[System.Enum]";
    const NULLABLE_ENUM: bool = true;
    fn boxed_ref(&self) -> Option<&dyn Any> {
        self.as_ref().map(|x| x as &dyn Any)
    }
    fn cast(v: Option<DbObject>) -> Result<Self::Output> {
        v.map(downcast).transpose()
    }
}

impl<E: DbEnum + 'static> RegistryField for EnumValue<E>
where
    E::Repr: 'static,
{
    const CLR_NAME: &'static str = "System.Enum";
    fn enum_type() -> Option<TypeId> {
        Some(TypeId::of::<E::Repr>())
    }
    fn cast(v: Option<DbObject>) -> Result<Self::Output> {
        let value = v.ok_or(FieldError::NullReference)?;
        match value.downcast::<Self>() {
            Ok(e) => Ok(*e),
            Err(v) => downcast(v).map(Self::from_raw),
        }
    }
}

impl Net8DataTypesConvertor {
    fn enum_supported<T: RegistryField>() -> bool {
        T::enum_type().and_then(Self::kind) == Some(Kind::Integer)
    }

    /// Convert a key using its concrete type, even before an engine opens.
    pub fn convert_key<T: RegistryField>(&self, value: Option<&T>) -> Result<Option<Vec<u8>>> {
        let Some(value) = value else { return Ok(None) };
        if value.boxed_ref().is_none() {
            return Ok(None);
        }
        if matches!(
            Self::kind(TypeId::of::<T>()),
            Some(Kind::Key | Kind::Integer)
        ) || T::NULLABLE_ENUM
            || Self::enum_supported::<T>()
        {
            return value.encode_value();
        }
        unsupported::<T, _>()
    }

    pub fn convert_value<T: RegistryField>(&self, value: Option<&T>) -> Result<Option<Vec<u8>>> {
        if T::NULLABLE_ENUM {
            return self.convert_key(value);
        }
        self.convert_value_with(value, |_| unsupported::<T, _>())
    }

    /// Built-in types always use their own codec. A binary delegate handles
    /// custom types and can itself return a null result.
    pub fn convert_value_with<T: RegistryField>(
        &self,
        value: Option<&T>,
        fallback: impl FnOnce(&T) -> Result<Option<Vec<u8>>>,
    ) -> Result<Option<Vec<u8>>> {
        let Some(value) = value else { return Ok(None) };
        if value.boxed_ref().is_none() {
            return Ok(None);
        }
        if Self::builtin::<T>()? {
            return value.encode_value();
        }
        fallback(value)
    }

    fn builtin<T: RegistryField>() -> Result<bool> {
        let id = TypeId::of::<T>();
        if Self::kind(id).is_some() || T::WRAPPER || Self::enum_supported::<T>() {
            return Ok(true);
        }
        if id == TypeId::of::<DbObject>() || T::enum_type().is_some() {
            return unsupported::<T, _>();
        }
        Ok(false)
    }

    pub fn convert_back<T: RegistryField>(&self, bytes: Option<&[u8]>) -> Result<T::Output> {
        if T::NULLABLE_ENUM {
            return T::from_db_value(bytes);
        }
        self.convert_back_with::<T>(bytes, |_| unsupported::<T, _>())
    }

    pub fn convert_back_with<T: RegistryField>(
        &self,
        bytes: Option<&[u8]>,
        fallback: impl FnOnce(&[u8]) -> Result<T::Output>,
    ) -> Result<T::Output> {
        let Some(data) = bytes else {
            return T::from_db_value(None);
        };
        if Self::builtin::<T>()? {
            return T::from_db_value(bytes);
        }
        fallback(data)
    }
}
