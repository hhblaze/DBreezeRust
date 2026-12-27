//! Explicit equivalents of the mutable CLR delegates. No process-wide
//! state. The original UTF-16 text lives until GetBytes is requested.
use super::{
    DbEnum, DbObject, EnumValue, FromDbValue, Net8DataTypesConvertor, RegistryField, Utf16String,
};
use crate::{Decode, Encode, Result, exceptions::DBreezeErrorCode, utils::FieldError};
use std::{
    any::{Any, TypeId},
    marker::PhantomData,
};

type Encoder<'a, T> = Box<dyn Fn(Option<&dyn Any>) -> Result<Option<T>> + 'a>;
type Decoder<'a, T> = Box<dyn Fn(Option<&T>, TypeId) -> Result<Option<DbObject>> + 'a>;

/// Four replaceable handlers. A missing handler is distinct from a
/// handler returning null. The callback sees the boxed value (a populated
/// `Nullable<T>` exposes T) and the decoder sees the declared type.
#[derive(Default)]
pub struct Net8CustomSerializator<'a> {
    pub serializator: Option<Encoder<'a, Utf16String>>,
    pub deserializator: Option<Decoder<'a, [u16]>>,
    pub byte_array_serializator: Option<Encoder<'a, Vec<u8>>>,
    pub byte_array_deserializator: Option<Decoder<'a, [u8]>>,
}

struct BoxedEnum {
    value: DbObject,
    repr: TypeId,
    integer: fn(DbObject) -> Result<DbObject>,
}

fn cast<T: RegistryField>(value: Option<DbObject>) -> Result<T::Output> {
    let Some(value) = value else {
        return T::cast(None);
    };
    let object = match value.downcast::<BoxedEnum>() {
        Err(value) => value,
        Ok(e) if TypeId::of::<T>() == e.repr || T::enum_type() == Some(e.repr) => {
            (e.integer)(e.value)?
        }
        Ok(e) => e.value,
    };
    T::cast(Some(object))
}

impl Net8CustomSerializator<'_> {
    /// Retain the enum and its underlying integer through type erasure.
    /// CLR unboxing to the underlying integer differs from unboxing to a nullable integer.
    pub fn box_enum<E: DbEnum + 'static>(value: EnumValue<E>) -> DbObject
    where
        E::Repr: 'static,
    {
        Box::new(BoxedEnum {
            value: Box::new(value),
            repr: TypeId::of::<E::Repr>(),
            integer: |v| {
                Ok(Box::new(
                    super::registry::downcast::<EnumValue<E>>(v)?.raw(),
                ))
            },
        })
    }

    pub fn serialize_custom(&self, value: Option<&dyn Any>) -> Result<Option<Utf16String>> {
        let encode = || {
            self.serializator
                .as_ref()
                .ok_or(FieldError::NullReference)?(value)
        };
        encode().map_err(|e| DBreezeErrorCode::CustomSerialization.wrap(e))
    }

    /// The cast is part of DeserializeCustom. Both handler and cast
    /// failures become the inner error of CustomDeserialization.
    pub fn deserialize_custom<T: RegistryField>(&self, text: Option<&[u16]>) -> Result<T::Output> {
        self.deserialize_as::<T, _>(text, cast::<T>)
    }

    /// Supply the cast for an application type that has no built-in registration.
    pub fn deserialize_as<T: 'static, R>(
        &self,
        text: Option<&[u16]>,
        cast: impl FnOnce(Option<DbObject>) -> Result<R>,
    ) -> Result<R> {
        let decode = || {
            let value = self
                .deserializator
                .as_ref()
                .ok_or(FieldError::NullReference)?(text, TypeId::of::<T>())?;
            cast(value)
        };
        decode().map_err(|e| DBreezeErrorCode::CustomDeserialization.wrap(e))
    }
}

impl Net8DataTypesConvertor {
    /// Use the binary delegate only if the type is eligible for fallback.
    /// No wrapper exception is added on this path.
    pub fn convert_value_with_codec<T: RegistryField>(
        &self,
        value: Option<&T>,
        codec: &Net8CustomSerializator<'_>,
    ) -> Result<Option<Vec<u8>>> {
        match codec.byte_array_serializator.as_ref() {
            Some(f) => self.convert_value_with(value, |v| f(v.boxed_ref())),
            None if T::NULLABLE_ENUM && codec.byte_array_deserializator.is_some() => {
                self.convert_value_with(value, |_| super::registry::unsupported::<T, _>())
            }
            None => self.convert_value(value),
        }
    }

    pub fn convert_back_with_codec<T: RegistryField>(
        &self,
        bytes: Option<&[u8]>,
        codec: &Net8CustomSerializator<'_>,
    ) -> Result<T::Output> {
        match codec.byte_array_deserializator.as_ref() {
            Some(f) => {
                self.convert_back_with::<T>(bytes, |b| cast::<T>(f(Some(b), TypeId::of::<T>())?))
            }
            None if T::NULLABLE_ENUM && codec.byte_array_serializator.is_some() => {
                self.convert_back_with::<T>(bytes, |_| super::registry::unsupported::<T, _>())
            }
            None => self.convert_back::<T>(bytes),
        }
    }
}

/// A custom wrapper retaining null and unpaired UTF-16 units. The
/// decoder is selected on each Get, independently of construction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Net8DbCustomSerializer<T> {
    text: Option<Utf16String>,
    marker: PhantomData<fn() -> T>,
}
impl<T> Net8DbCustomSerializer<T> {
    pub fn from_serialized(text: Option<Utf16String>) -> Self {
        Self {
            text,
            marker: PhantomData,
        }
    }
    pub fn serialized_object(&self) -> Option<&[u16]> {
        self.text.as_ref().map(|s| s.0.as_slice())
    }
    pub fn from_object(
        value: Option<&dyn Any>,
        codec: &Net8CustomSerializator<'_>,
    ) -> Result<Self> {
        Ok(Self::from_serialized(codec.serialize_custom(value)?))
    }
}
impl<T: RegistryField> Net8DbCustomSerializer<T> {
    pub fn new(value: Option<&T>, codec: &Net8CustomSerializator<'_>) -> Result<Self> {
        Self::from_object(value.and_then(RegistryField::boxed_ref), codec)
    }
    pub fn get(&self, codec: &Net8CustomSerializator<'_>) -> Result<T::Output> {
        match self.serialized_object() {
            Some([]) => T::from_db_value(None),
            other => codec.deserialize_custom::<T>(other),
        }
    }
}
impl<T: 'static> Net8DbCustomSerializer<T> {
    /// Get for an application reference type without a registry entry.
    pub fn get_reference(&self, codec: &Net8CustomSerializator<'_>) -> Result<Option<T>> {
        match self.serialized_object() {
            Some([]) => Ok(None),
            other => codec
                .deserialize_as::<T, _>(other, |v| v.map(super::registry::downcast).transpose()),
        }
    }
}
impl<T> Default for Net8DbCustomSerializer<T> {
    fn default() -> Self {
        Self::from_serialized(Some(Utf16String(Vec::new())))
    }
}
impl<T> Encode for Net8DbCustomSerializer<T> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.text.as_ref().ok_or(FieldError::ArgumentNull)?.encode()
    }
}
impl<T> Decode for Net8DbCustomSerializer<T> {
    fn decode(b: &[u8]) -> Result<Self> {
        Ok(Self::from_serialized(Some(Utf16String::decode(b)?)))
    }
}
impl<T> FromDbValue for Net8DbCustomSerializer<T> {
    type Output = Option<Self>;
    fn from_db_value(b: Option<&[u8]>) -> Result<Self::Output> {
        b.map(Self::decode).transpose()
    }
}
