//! Ordered keys and values for a CLR enum, including unnamed values.
use super::{Decode, Encode, FromDbValue, Key};
use crate::{Result, exceptions::DBreezeErrorCode, invalid};
use std::borrow::Cow;

mod sealed {
    pub trait Integer {}
    macro_rules! integer {
        ($($t:ty),*) => { $(impl Integer for $t {})* };
    }
    integer!(u8, i8, u16, i16, u32, i32, u64, i64);
}

/// One of the eight integral types allowed as an enum's underlying type.
pub trait EnumInteger:
    sealed::Integer
    + Copy
    + Default
    + Key
    + FromDbValue<Output = Self>
    + serde::Serialize
    + serde::de::DeserializeOwned
{
}
impl<T> EnumInteger for T where
    T: sealed::Integer
        + Copy
        + Default
        + Key
        + FromDbValue<Output = T>
        + serde::Serialize
        + serde::de::DeserializeOwned
{
}

/// Choose the same signedness and width as Enum.GetUnderlyingType.
/// Conversions must preserve the numeric value of each known variant.
/// Unknown values never have to be cast into a Rust enum.
pub trait DbEnum: Copy {
    type Repr: EnumInteger;
    fn to_repr(self) -> Self::Repr;
    fn from_repr(value: Self::Repr) -> Option<Self>;
    /// CLR name for diagnostic output.
    fn clr_type_name() -> &'static str {
        std::any::type_name::<Self>()
    }
}

/// The raw value is authoritative. A database may contain flags, reserved
/// values or variants introduced by a different version of the application.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnumValue<E: DbEnum>(E::Repr);
impl<E: DbEnum> EnumValue<E> {
    pub fn new(variant: E) -> Self {
        Self(variant.to_repr())
    }
    pub fn from_raw(value: E::Repr) -> Self {
        Self(value)
    }
    pub fn raw(self) -> E::Repr {
        self.0
    }
    pub fn variant(self) -> Option<E> {
        E::from_repr(self.0)
    }
}
impl<E: DbEnum> Default for EnumValue<E> {
    fn default() -> Self {
        Self(E::Repr::default())
    }
}
impl<E: DbEnum> From<E> for EnumValue<E> {
    fn from(value: E) -> Self {
        Self::new(value)
    }
}
impl<E: DbEnum> Encode for EnumValue<E> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.0.encode()
    }
    boxed_key!();
}
impl<E: DbEnum> Key for EnumValue<E> {
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        self.0.key_bytes(scratch)
    }
}
impl<E: DbEnum> Decode for EnumValue<E> {
    fn decode(bytes: &[u8]) -> Result<Self> {
        E::Repr::decode(bytes).map(Self)
    }
}
impl<E: DbEnum> FromDbValue for EnumValue<E> {
    type Output = Self;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
        E::Repr::from_db_value(bytes).map(Self)
    }
}

// Nullable<E> uses the same bytes as E. Null uses the record's null flag.
impl<E: DbEnum> Encode for Option<EnumValue<E>> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.encode_value()?
            .ok_or_else(|| invalid("null enum requires a nullable value"))
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(Encode::encode).transpose()
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(Encode::encode).transpose()
    }
    boxed_nullable!();
}
impl<E: DbEnum> Key for Option<EnumValue<E>> {
    fn is_null_key(&self) -> bool {
        self.is_none()
    }
    fn encode_optional_key(&self) -> Result<Option<Vec<u8>>> {
        self.encode_value()
    }
}
impl<E: DbEnum> Decode for Option<EnumValue<E>> {
    fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != std::mem::size_of::<E::Repr>() {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        EnumValue::<E>::decode(bytes).map(Some)
    }
}
impl<E: DbEnum> FromDbValue for Option<EnumValue<E>> {
    type Output = Self;
    fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
        bytes.map_or(Ok(None), Self::decode)
    }
}

// System.Text.Json writes numbers in fields and arrays. Serialize the
// underlying integer directly to retain all 64 bits, including flags.
impl<E: DbEnum> serde::Serialize for EnumValue<E> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.0, s)
    }
}
impl<'de, E: DbEnum> serde::Deserialize<'de> for EnumValue<E> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        serde::Deserialize::deserialize(d).map(Self)
    }
}

/// A named Int32 enum in the DBreeze API. The CLR names are used by
/// XmlSerializer and by System.Text.Json for dictionary property names.
pub trait NamedEnum: DbEnum<Repr = i32> + 'static {
    const VARIANTS: &'static [Self];
    fn clr_name(self) -> &'static str;
}

/// A System.Text.Json dictionary key. Use EnumValue for dictionary
/// values, array elements and fields, where the format is numeric.
#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct EnumProperty<E: NamedEnum>(pub EnumValue<E>);
impl<E: NamedEnum> PartialEq for EnumProperty<E> {
    fn eq(&self, other: &Self) -> bool {
        self.0.raw() == other.0.raw()
    }
}
impl<E: NamedEnum> Eq for EnumProperty<E> {}
impl<E: NamedEnum> PartialOrd for EnumProperty<E> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<E: NamedEnum> Ord for EnumProperty<E> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.raw().cmp(&other.0.raw())
    }
}
impl<E: NamedEnum> std::hash::Hash for EnumProperty<E> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.raw().hash(state);
    }
}
impl<E: NamedEnum> From<E> for EnumProperty<E> {
    fn from(value: E) -> Self {
        Self(EnumValue::from(value))
    }
}
impl<E: NamedEnum> serde::Serialize for EnumProperty<E> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self.0.variant() {
            Some(value) => s.serialize_str(value.clr_name()),
            None => s.collect_str(&self.0.raw()),
        }
    }
}
impl<'de, E: NamedEnum> serde::Deserialize<'de> for EnumProperty<E> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        let name = name.trim();
        if let Ok(number) = name.parse::<i32>() {
            return Ok(Self(EnumValue::from_raw(number)));
        }
        let mut result = 0;
        for component in name.split(',') {
            let item = component.trim();
            let value = E::VARIANTS
                .iter()
                .find(|value| value.clr_name().eq_ignore_ascii_case(item))
                .ok_or_else(|| serde::de::Error::custom("unknown enumeration property"))?;
            result |= value.to_repr();
        }
        Ok(Self(EnumValue::from_raw(result)))
    }
}

// All eight public enum definitions in the pinned DBreeze.Net8 DLL use
// System.Int32, independent of the in-memory Rust discriminant width.
use crate::{
    LockMode, StorageMode,
    utils::biser::{
        Compression,
        json::{DateTimeStyle, JsonStringStyle},
    },
    vector::{NeighbourSelection, TurboQuantMode},
};
macro_rules! built_in {
    ($t:ident,$clr:literal,$variants:expr,$name:expr) => {
        impl NamedEnum for $t {
            const VARIANTS: &'static [Self] = $variants;
            fn clr_name(self) -> &'static str {
                ($name)(self)
            }
        }
        impl serde::Serialize for $t {
            fn serialize<S: serde::Serializer>(
                &self,
                s: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                s.serialize_i32(self.to_repr())
            }
        }
        impl<'de> serde::Deserialize<'de> for $t {
            fn deserialize<D: serde::Deserializer<'de>>(
                d: D,
            ) -> std::result::Result<Self, D::Error> {
                Self::from_repr(i32::deserialize(d)?).ok_or_else(|| {
                    serde::de::Error::custom("unknown enumeration value, use EnumValue")
                })
            }
        }
        impl DbEnum for $t {
            type Repr = i32;
            fn clr_type_name() -> &'static str {
                $clr
            }
            fn to_repr(self) -> i32 {
                self as i32
            }
            fn from_repr(value: i32) -> Option<Self> {
                Self::VARIANTS
                    .iter()
                    .copied()
                    .find(|item| *item as i32 == value)
            }
        }
        impl Encode for $t {
            fn encode(&self) -> Result<Vec<u8>> {
                self.to_repr().encode()
            }
            boxed_key!();
        }
        impl Key for $t {
            fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
                let b = (self.to_repr() ^ i32::MIN).to_be_bytes();
                scratch[..4].copy_from_slice(&b);
                Ok(Cow::Borrowed(&scratch[..4]))
            }
        }
        impl Decode for $t {
            fn decode(bytes: &[u8]) -> Result<Self> {
                Self::from_repr(i32::decode(bytes)?)
                    .ok_or_else(|| invalid("unknown enumeration value, use EnumValue"))
            }
        }
        impl FromDbValue for $t {
            type Output = Self;
            fn from_db_value(bytes: Option<&[u8]>) -> Result<Self> {
                Self::from_repr(i32::from_db_value(bytes)?)
                    .ok_or_else(|| invalid("unknown enumeration value, use EnumValue"))
            }
        }
    };
}
built_in!(
    StorageMode,
    "DBreeze.DBreezeConfiguration+eStorage",
    &[Self::Disk, Self::Memory, Self::RemoteInstance],
    |x: StorageMode| ["DISK", "MEMORY", "RemoteInstance"][x as usize]
);
built_in!(
    LockMode,
    "DBreeze.eTransactionTablesLockTypes",
    &[Self::Exclusive, Self::Shared],
    |x: LockMode| ["EXCLUSIVE", "SHARED"][x as usize]
);
built_in!(
    DBreezeErrorCode,
    "DBreeze.Exceptions.DBreezeException+eDBreezeExceptions",
    Self::ALL,
    DBreezeErrorCode::name
);
built_in!(
    Compression,
    "DBreeze.Utils.Compression+eCompressionMethod",
    &[Self::NoCompression, Self::Gzip],
    |x: Compression| ["NoCompression", "Gzip"][x as usize]
);
built_in!(
    DateTimeStyle,
    "DBreeze.Utils.Biser+JsonSettings+DateTimeStyle",
    &[Self::Default, Self::Iso, Self::EpochTime, Self::Javascript],
    |x: DateTimeStyle| ["Default", "ISO", "EpochTime", "Javascript"][x as usize]
);
built_in!(
    JsonStringStyle,
    "DBreeze.Utils.Biser+JsonSettings+JsonStringStyle",
    &[Self::Default, Self::Prettify],
    |x: JsonStringStyle| ["Default", "Prettify"][x as usize]
);
built_in!(
    TurboQuantMode,
    "DBreeze.HNSW.eTurboQuantMode",
    &[Self::None, Self::Mse, Self::InnerProduct],
    |x: TurboQuantMode| ["None", "MSE", "InnerProduct"][x as usize]
);
built_in!(
    NeighbourSelection,
    "DBreeze.Transactions.Transaction+VectorTableParameters`1+eNeighbourSelectionHeuristic[System.Single]",
    &[Self::Simple, Self::Heuristic],
    |x: NeighbourSelection| ["NeighbourSelectSimple", "NeighbourSelectionHeuristic"][x as usize]
);
