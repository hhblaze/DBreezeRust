//! DBreeze value wrappers. Constructing a wrapper serializes once. Reading
//! from a table keeps the wire text available even when its schema is unknown.
mod mjson;
mod scalars;
pub use scalars::{DateOnly, DateTimeOffset, DbByteArray, DbDateTime, TimeOnly};
mod xml;
use crate::{Decode, Encode, Result, invalid};
pub use mjson::JsonSerializator;
use std::marker::PhantomData;
pub use xml::{XmlAttributes, XmlElement, XmlNeighbourSelection64, XmlSerializator, XmlValue};

macro_rules! serialized {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name<T> {
            serialized: String,
            marker: PhantomData<fn() -> T>,
        }
        impl<T> $name<T> {
            pub fn from_serialized(text: impl Into<String>) -> Self {
                Self {
                    serialized: text.into(),
                    marker: PhantomData,
                }
            }
            pub fn serialized_object(&self) -> &str {
                &self.serialized
            }
        }
        impl<T> Default for $name<T> {
            fn default() -> Self {
                Self::from_serialized(String::new())
            }
        }
        impl<T> Encode for $name<T> {
            fn encode(&self) -> Result<Vec<u8>> {
                self.serialized.encode()
            }
        }
        impl<T> Decode for $name<T> {
            fn decode(bytes: &[u8]) -> Result<Self> {
                Ok(Self::from_serialized(String::from_utf8_lossy(bytes)))
            }
        }
    };
}
serialized!(DbMJson);
serialized!(DbXml);
serialized!(DbCustomSerializer);

impl<T: serde::Serialize + 'static> DbMJson<T> {
    pub fn new(value: T) -> Result<Self> {
        Ok(Self::from_serialized(JsonSerializator::serialize_mjson(
            &value,
        )?))
    }
}
impl<T: serde::de::DeserializeOwned + 'static> DbMJson<T> {
    pub fn get(&self) -> Result<Option<T>> {
        if self.serialized.is_empty() {
            return Ok(None);
        }
        JsonSerializator::deserialize_mjson(&self.serialized).map(Some)
    }
}
impl<T: XmlValue> DbXml<T> {
    pub fn new(value: T) -> Result<Self> {
        Ok(Self::from_serialized(XmlSerializator::serialize_xml(
            &value,
        )?))
    }
    pub fn get(&self) -> Result<Option<T>> {
        if self.serialized.is_empty() {
            return Ok(None);
        }
        XmlSerializator::deserialize_xml(&self.serialized).map(Some)
    }
}

impl<T: serde::de::DeserializeOwned + Default + 'static> DbMJson<T> {
    /// Empty DBreeze wrappers return default(T). Use `Option<T>` for
    /// reference types, so a present empty value remains distinguishable.
    pub fn get_net8(&self) -> Result<T> {
        Ok(self.get()?.unwrap_or_default())
    }
}
impl DbMJson<Option<String>> {
    pub fn from_utf16(text: Option<&[u16]>) -> Result<Self> {
        JsonSerializator::serialize_mjson_string(text).map(Self::from_serialized)
    }
}
impl<T: XmlValue> DbXml<T> {
    /// The reference fails before invoking XmlSerializer for a null root.
    pub fn new_net8(value: T) -> Result<Self> {
        use crate::utils::FieldError;
        if value.nil() {
            return Err(FieldError::ArgumentNull.into());
        }
        // A whitespace-only root goes straight to XmlWriter in 1.144.
        // Invalid whitespace characters bypass XmlSerializer's error wrapper.
        XmlSerializator::serialize_xml(&value)
            .map(Self::from_serialized)
            .map_err(|_| {
                if value.preserve_root_whitespace() {
                    FieldError::Argument.into()
                } else {
                    FieldError::InvalidOperation.into()
                }
            })
    }
    pub fn get_net8(&self) -> Result<T>
    where
        T: Default,
    {
        use crate::utils::FieldError;
        if self.serialized.is_empty() {
            return Ok(T::default());
        }
        if self.serialized.trim().is_empty() {
            return Err(FieldError::Argument.into());
        }
        XmlSerializator::deserialize_xml(&self.serialized)
            .map_err(|_| FieldError::InvalidOperation.into())
    }
}
impl DbXml<Option<String>> {
    pub fn from_utf16(text: Option<&[u16]>) -> Result<Self> {
        let value = text
            .map(String::from_utf16)
            .transpose()
            .map_err(|_| crate::utils::FieldError::InvalidOperation)?;
        Self::new_net8(value)
    }
}

type BinaryEncoder<T> = fn(&T) -> Result<Vec<u8>>;
type BinaryDecoder<T> = fn(&[u8]) -> Result<T>;

/// Typed counterpart of the four .NET serializer delegates. Pass a codec
/// explicitly so different databases do not share mutable global settings.
pub struct CustomSerializator<T> {
    pub serializator: Option<fn(&T) -> Result<String>>,
    pub deserializator: Option<fn(&str) -> Result<T>>,
    pub byte_array_serializator: Option<BinaryEncoder<T>>,
    pub byte_array_deserializator: Option<BinaryDecoder<T>>,
}
impl<T> Default for CustomSerializator<T> {
    fn default() -> Self {
        Self {
            serializator: None,
            deserializator: None,
            byte_array_serializator: None,
            byte_array_deserializator: None,
        }
    }
}
impl<T> CustomSerializator<T> {
    pub fn serialize_custom(&self, value: &T) -> Result<String> {
        self.serializator
            .ok_or_else(|| invalid("missing custom string encoder"))
            .and_then(|f| f(value))
            .map_err(|e| crate::exceptions::DBreezeErrorCode::CustomSerialization.wrap(e))
    }
    pub fn deserialize_custom(&self, text: &str) -> Result<T> {
        self.deserializator
            .ok_or_else(|| invalid("missing custom string decoder"))
            .and_then(|f| f(text))
            .map_err(|e| crate::exceptions::DBreezeErrorCode::CustomDeserialization.wrap(e))
    }
    pub fn serialize_bytes(&self, value: &T) -> Result<Vec<u8>> {
        self.byte_array_serializator
            .ok_or_else(|| invalid("missing custom binary encoder"))?(value)
    }
    pub fn deserialize_bytes(&self, bytes: &[u8]) -> Result<T> {
        self.byte_array_deserializator
            .ok_or_else(|| invalid("missing custom binary decoder"))?(bytes)
    }
}
/// An existing object with a custom binary serializer. Its serializer can
/// return a null byte array. This differs from a null object in object[].
struct CustomValue<T, F>(T, F);
impl<T, F: Fn(&T) -> Result<Option<Vec<u8>>>> Encode for CustomValue<T, F> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.encode_value()?
            .ok_or_else(|| invalid("null custom field requires a nullable value"))
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        (self.1)(&self.0)
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        Ok(Some(self.encode_value()?.unwrap_or_default()))
    }
}
impl super::DataTypesConvertor {
    /// Bind the binary serializer to a value of an application type.
    /// No global registration is needed. The closure runs once per use.
    /// A null byte array contributes no bytes in an object array.
    pub fn custom_value<T>(
        value: T,
        encoder: impl Fn(&T) -> Result<Option<Vec<u8>>>,
    ) -> impl Encode {
        CustomValue(value, encoder)
    }
}
impl<T> CustomSerializator<T> {
    /// Bind the configured byte-array delegate to an application value.
    pub fn binary_value<'a>(&'a self, value: &'a T) -> impl Encode + 'a {
        super::DataTypesConvertor::custom_value(value, move |v| self.serialize_bytes(v).map(Some))
    }
}
impl<T> DbCustomSerializer<T> {
    pub fn new(value: T, codec: &CustomSerializator<T>) -> Result<Self> {
        Ok(Self::from_serialized(codec.serialize_custom(&value)?))
    }
    pub fn get(&self, codec: &CustomSerializator<T>) -> Result<Option<T>> {
        if self.serialized.is_empty() {
            return Ok(None);
        }
        codec.deserialize_custom(&self.serialized).map(Some)
    }
}
