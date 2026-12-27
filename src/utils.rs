//! Binary primitives shared by the object, text and vector formats.
pub mod biser;
pub mod bloom;
mod deep_copy;
pub use deep_copy::{DeepCopy, DeepCopyByExpressionTrees, RectangularArray};
mod brotli;
pub use brotli::{BrotliFileMode, CancellationToken, CompressionBrotli, CompressionLevel};
mod reader_writer;
pub use reader_writer::{
    DbReaderWriterLock, DbReaderWriterSpinLock, LockError, Net8ReaderWriterLock,
    Net8ReaderWriterSpinLock, ReadLockGuard, UpgradeableReadLockGuard, WriteLockGuard,
};
mod bytes;
pub(crate) mod calendar;
pub use bytes::{
    ByteListComparer, BytesProcessing, FieldError, FromDbBytes, LittleEndian, StringProcessing,
    Utf16Replacement,
};
mod fast_random;
mod hash;
pub use bloom::{
    BloomFilter, BloomHash, BloomKey, TryBloomHash, bloom_string_hash, bloom_string_hash_utf16,
};
pub use fast_random::FastRandom;
pub use hash::{HashPartSerializer, MurmurHash};
pub mod multi_key;
use crate::{Result, check, invalid};
pub use multi_key::{
    MultiKeyCodec, MultiKeyConcurrentSortedDictionary, MultiKeyDictionary,
    MultiKeySortedDictionary, Net8MultiKeyCodec,
};
pub mod compression;
pub use compression::{gunzip, gzip};
use std::collections::BTreeMap;
pub fn varint(mut v: u64, b: &mut Vec<u8>) {
    while v >= 128 {
        b.push(v as u8 | 128);
        v >>= 7;
    }
    b.push(v as u8);
}
pub fn read_varint(data: &mut &[u8]) -> Result<u64> {
    let mut v = 0;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = data
            .split_first()
            .ok_or_else(|| invalid("truncated varint"))?;
        *data = rest;
        check(shift != 63 || b <= 1, "varint overflow")?;
        v |= ((b & 127) as u64) << shift;
        if b < 128 {
            return Ok(v);
        }
    }
    Err(invalid("varint overflow"))
}
pub fn encode_dict(map: &BTreeMap<u32, Vec<u8>>) -> Vec<u8> {
    encode_dict_entries(map.iter().map(|(&k, v)| (k, v.as_slice())))
}
pub(crate) fn encode_dict_entries<'a>(
    entries: impl IntoIterator<Item = (u32, &'a [u8])>,
) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in entries {
        varint(k as u64, &mut out);
        varint(v.len() as u64, &mut out);
        out.extend_from_slice(v);
    }
    out
}
pub fn decode_dict(b: &[u8]) -> Result<BTreeMap<u32, Vec<u8>>> {
    decode_dict_with_order(b, |_| {})
}

pub(crate) fn dict_entry<'a>(input: &mut &'a [u8]) -> Result<(u32, &'a [u8])> {
    let key = u32::try_from(read_varint(input)?).map_err(|_| invalid("dict key overflow"))?;
    let len = usize::try_from(read_varint(input)?).map_err(|_| invalid("truncated dictionary"))?;
    check(len <= input.len(), "truncated dictionary")?;
    let (value, rest) = input.split_at(len);
    *input = rest;
    Ok((key, value))
}

pub(crate) fn decode_dict_with_order(
    mut b: &[u8],
    mut on_key: impl FnMut(u32),
) -> Result<BTreeMap<u32, Vec<u8>>> {
    let mut m = BTreeMap::new();
    while !b.is_empty() {
        let (k, value) = dict_entry(&mut b)?;
        check(
            m.insert(k, value.to_vec()).is_none(),
            "duplicate dictionary key",
        )?;
        on_key(k);
    }
    Ok(m)
}
