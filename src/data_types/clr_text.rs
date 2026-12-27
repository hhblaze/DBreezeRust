//! CLR text that cannot be represented by a Rust String or char.
use super::{DbAscii, DbUnicode, DbUtf8, Decode, Encode, Key, Utf16String, Utf16Unit};
use crate::{
    Result, invalid,
    utils::{BytesProcessing, StringProcessing},
};
use std::{borrow::Cow, marker::PhantomData};

/// Encoding used by [DbText]. The built-in implementations are [DbAscii],
/// [DbUnicode] and [DbUtf8]. Input may contain unmatched surrogate units.
pub trait DbTextEncoding: Decode + AsRef<str> {
    fn encode_units(units: &[u16]) -> Result<Vec<u8>>;
}
impl DbTextEncoding for DbAscii {
    fn encode_units(units: &[u16]) -> Result<Vec<u8>> {
        StringProcessing::ascii_bytes_utf16(Some(units))
    }
}
impl DbTextEncoding for DbUtf8 {
    fn encode_units(units: &[u16]) -> Result<Vec<u8>> {
        StringProcessing::utf8_bytes_utf16(Some(units))
    }
}
impl DbTextEncoding for DbUnicode {
    fn encode_units(units: &[u16]) -> Result<Vec<u8>> {
        StringProcessing::unicode_bytes_utf16(Some(units))
    }
}

/// A .NET text wrapper with its original, possibly null, System.String.
/// [DbText::get] preserves the exact units of Get and ToString until a
/// byte conversion. A null wrapper value and an empty string have distinct
/// GetBytes and full-record encodings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbText<E> {
    units: Option<Vec<u16>>,
    encoding: PhantomData<E>,
}
impl<E: DbTextEncoding> DbText<E> {
    pub fn new(units: Option<Vec<u16>>) -> Self {
        Self {
            units,
            encoding: PhantomData,
        }
    }
    pub fn from_bytes(bytes: Option<&[u8]>) -> Result<Self> {
        bytes.map_or_else(|| Ok(Self::new(None)), Self::decode)
    }
    pub fn get(&self) -> Option<&[u16]> {
        self.units.as_deref()
    }
    pub fn set(&mut self, units: Option<Vec<u16>>) {
        self.units = units;
    }
    pub fn get_bytes(&self) -> Result<Option<Vec<u8>>> {
        self.get().map(E::encode_units).transpose()
    }
}
impl<E: DbTextEncoding> From<Option<Vec<u16>>> for DbText<E> {
    fn from(units: Option<Vec<u16>>) -> Self {
        Self::new(units)
    }
}
impl<E: DbTextEncoding> Encode for DbText<E> {
    fn encode(&self) -> Result<Vec<u8>> {
        self.get_bytes()?
            .ok_or_else(|| invalid("null text requires a nullable value"))
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        self.get_bytes()
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        // A wrapper exists even when Get is null. A null result of
        // GetBytes is skipped by Concat, just like an empty array.
        Ok(Some(self.get_bytes()?.unwrap_or_default()))
    }
}
impl<E: DbTextEncoding> Key for DbText<E> {
    fn matches_reloaded_key(&self) -> bool {
        false
    }
    fn is_null_key(&self) -> bool {
        self.get().is_none()
    }
    fn encode_optional_key(&self) -> Result<Option<Vec<u8>>> {
        self.get_bytes()
    }
}
impl<E: DbTextEncoding> Decode for DbText<E> {
    fn decode(bytes: &[u8]) -> Result<Self> {
        Ok(Self::new(Some(
            E::decode(bytes)?.as_ref().encode_utf16().collect(),
        )))
    }
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        let decoded = Self::decode(bytes)?;
        *bytes = decoded.encode()?;
        Ok(decoded)
    }
}

impl Encode for Utf16String {
    fn encode(&self) -> Result<Vec<u8>> {
        DbUtf8::encode_units(&self.0)
    }
}
impl Decode for Utf16String {
    fn decode(bytes: &[u8]) -> Result<Self> {
        Ok(Self(
            String::from_utf8_lossy(bytes).encode_utf16().collect(),
        ))
    }
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        Ok(Self(
            String::decode_merge_key(bytes)?.encode_utf16().collect(),
        ))
    }
}
impl Key for Utf16String {}

impl Encode for Utf16Unit {
    boxed_key!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(BytesProcessing::utf16_unit_bytes(self.0).to_vec())
    }
}
impl Key for Utf16Unit {
    fn key_bytes<'a>(&'a self, scratch: &'a mut [u8; 16]) -> Result<Cow<'a, [u8]>> {
        scratch[..2].copy_from_slice(&BytesProcessing::utf16_unit_bytes(self.0));
        Ok(Cow::Borrowed(&scratch[..2]))
    }
}
impl Decode for Utf16Unit {
    fn decode(bytes: &[u8]) -> Result<Self> {
        BytesProcessing::first_utf16_unit(bytes).map(Self)
    }
    fn decode_merge_key(bytes: &mut Vec<u8>) -> Result<Self> {
        let decoded = Self::decode(bytes)?;
        bytes.clear();
        bytes.extend_from_slice(&BytesProcessing::utf16_unit_bytes(decoded.0));
        Ok(decoded)
    }
}

impl Encode for Option<Utf16Unit> {
    boxed_nullable!();
    fn encode(&self) -> Result<Vec<u8>> {
        Ok(BytesProcessing::nullable_utf16_unit_bytes(self.map(|u| u.0)).to_vec())
    }
    fn encode_value(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(|_| self.encode()).transpose()
    }
    fn encode_boxed(&self) -> Result<Option<Vec<u8>>> {
        self.as_ref().map(Encode::encode).transpose()
    }
}
impl Decode for Option<Utf16Unit> {
    fn decode(bytes: &[u8]) -> Result<Self> {
        match bytes {
            [1..=255, a, b] => Utf16Unit::decode(&[*a, *b]).map(Some),
            _ => Ok(None),
        }
    }
}
