//! Standalone dictionary and protobuf list codecs used by DBreeze.Utils.Biser.
mod net8;
use super::{FieldError, Result, check, invalid, varint};
use crate::utils::{gunzip, gzip};
pub use net8::*;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compression {
    #[default]
    NoCompression,
    Gzip,
}

impl Compression {
    fn pack(self, data: Vec<u8>) -> Result<Option<Vec<u8>>> {
        if data.is_empty() {
            return Ok(None);
        }
        Ok(Some(match self {
            Self::NoCompression => data,
            Self::Gzip => gzip(&data)?,
        }))
    }
    fn unpack(self, data: &[u8], limit: usize) -> Result<Cow<'_, [u8]>> {
        if self == Self::Gzip && !data.is_empty() {
            Ok(Cow::Owned(gunzip(data, limit)?))
        } else {
            check(data.len() <= limit, "Biser dictionary exceeds limit")?;
            Ok(Cow::Borrowed(data))
        }
    }
}

// PROTO uint fields may use all five groups. A continuation bit
// or a payload above 15 in the last group exceeds the wire width.
fn uint(data: &mut &[u8]) -> Result<u32> {
    let mut value = 0u32;
    for (i, &b) in data.iter().take(5).enumerate() {
        if i == 4 && b > 15 {
            break;
        }
        value |= u32::from(b & 127) << (7 * i);
        if b < 128 {
            *data = &data[i + 1..];
            return Ok(value);
        }
    }
    Err(FieldError::Format.into())
}

fn size(data: &mut &[u8]) -> Result<usize> {
    let n = uint(data)? as usize;
    if n > data.len() {
        return Err(FieldError::Format.into());
    }
    Ok(n)
}

fn bytes<'a>(data: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = size(data)?;
    let (b, rest) = data.split_at(n);
    *data = rest;
    Ok(b)
}
fn put(data: &mut Vec<u8>, b: &[u8]) {
    varint(b.len() as u64, data);
    data.extend(b)
}

pub fn encode_list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for b in items {
        out.push(10);
        put(&mut out, b);
    }
    out
}
pub fn decode_list(mut input: &[u8]) -> Result<Vec<Vec<u8>>> {
    let mut items = Vec::new();
    while let Some((&tag, rest)) = input.split_first() {
        if tag != 10 {
            return Err(FieldError::Format.into());
        }
        input = rest;
        items.push(bytes(&mut input)?.to_vec());
    }
    Ok(items)
}
pub type BlobMap = BTreeMap<String, Vec<Vec<u8>>>;
pub type SetMap = BTreeMap<String, BTreeSet<u32>>;
pub type UIntMap = BTreeMap<u32, Option<Vec<u8>>>;

pub fn encode_uint_map(map: &UIntMap, mode: Compression) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    for (&k, v) in map {
        varint(k.into(), &mut out);
        put(&mut out, v.as_deref().unwrap_or_default());
    }
    mode.pack(out)
}
pub fn decode_uint_map(data: &[u8], mode: Compression, limit: usize) -> Result<UIntMap> {
    let unpacked = mode.unpack(data, limit)?;
    let mut b = unpacked.as_ref();
    let mut result = UIntMap::new();
    while !b.is_empty() {
        let key = uint(&mut b)?;
        let v = bytes(&mut b)?;
        let value = (!v.is_empty()).then(|| v.to_vec());
        check(result.insert(key, value).is_none(), "duplicate Biser key")?;
    }
    Ok(result)
}
pub fn encode_blobs(map: &BlobMap, mode: Compression) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    for (key, items) in map {
        put(&mut out, key.as_bytes());
        varint(items.len() as u64, &mut out);
        for b in items {
            put(&mut out, b)
        }
    }
    mode.pack(out)
}
pub fn encode_sets(map: &SetMap, mode: Compression) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    for (key, items) in map {
        put(&mut out, key.as_bytes());
        varint(items.len() as u64, &mut out);
        for &v in items {
            varint(v.into(), &mut out)
        }
    }
    mode.pack(out)
}
fn read_map<C: Default>(
    input: &[u8],
    mode: Compression,
    limit: usize,
    mut push: impl FnMut(&mut C, &mut &[u8]) -> Result<()>,
) -> Result<BTreeMap<String, C>> {
    let raw = mode.unpack(input, limit)?;
    let mut data = raw.as_ref();
    let mut out = BTreeMap::new();
    while !data.is_empty() {
        let key = std::str::from_utf8(bytes(&mut data)?)
            .map_err(|_| invalid("invalid Biser key"))?
            .to_owned();
        let count = size(&mut data)?;
        let mut items = C::default();
        for _ in 0..count {
            push(&mut items, &mut data)?
        }
        check(out.insert(key, items).is_none(), "duplicate Biser key")?;
    }
    Ok(out)
}
pub fn decode_blobs(input: &[u8], mode: Compression, limit: usize) -> Result<BlobMap> {
    read_map(input, mode, limit, |v: &mut Vec<_>, data| {
        v.push(bytes(data)?.to_vec());
        Ok(())
    })
}
pub fn decode_sets(input: &[u8], mode: Compression, limit: usize) -> Result<SetMap> {
    read_map(input, mode, limit, |v: &mut BTreeSet<_>, data| {
        v.insert(uint(data)?);
        Ok(())
    })
}
