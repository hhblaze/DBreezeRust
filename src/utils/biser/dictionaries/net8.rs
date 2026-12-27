//! Compatibility with DBreeze.Utils.Biser's standalone collections.
//! Decoders preserve completed entries on failure. For all-or-nothing reads
//! use the regular decode_* functions.
use super::{Compression, SetMap, UIntMap, bytes, put, size, uint};
use crate::{
    Result,
    utils::{FieldError, varint},
};
use std::collections::{BTreeMap, btree_map::Entry};

/// Decoded CLR list. Zero-length elements are Some(empty) in 1.144.
pub type NullableBlobs = Vec<Option<Vec<u8>>>;
/// Nullable slots retain the public API for CLR byte arrays.
pub type NullableBlobMap = BTreeMap<String, NullableBlobs>;
/// Ordered dictionary entries, with nullable collections and byte arrays.
pub type BlobGroup<'a> = (&'a str, Option<&'a [Option<&'a [u8]>]>);
/// Keys and their set members in .NET enumeration order.
pub type SetGroup<'a> = (&'a str, Option<&'a [u32]>);
/// Keys and nullable values in .NET enumeration order.
pub type UIntPair<'a> = (u32, Option<&'a [u8]>);

/// Null and empty lists both produce an empty buffer. In a list, null and
/// empty elements both have length zero.
pub fn encode_list_net8(items: Option<&[Option<&[u8]>]>) -> Result<Vec<u8>> {
    let items = items.unwrap_or_default();
    let size = items.iter().fold(0usize, |n, item| {
        n.saturating_add(block_size(item.unwrap_or_default()) + 1)
    });
    let mut out = reserve(size)?;
    for item in items {
        out.push(10);
        put(&mut out, item.unwrap_or_default());
    }
    Ok(out)
}

/// Require tag 10 for each list element, including empty arrays.
pub fn decode_list_net8(input: Option<&[u8]>) -> Result<Option<NullableBlobs>> {
    let Some(mut input) = input else {
        return Ok(None);
    };
    let mut items = Vec::new();
    while let Some((&tag, rest)) = input.split_first() {
        if tag != 10 {
            return Err(FieldError::Format.into());
        }
        input = rest;
        items.push(Some(bytes(&mut input)?.to_vec()));
    }
    Ok(Some(items))
}

fn add<K: Ord, V>(dest: &mut Option<&mut BTreeMap<K, V>>, key: K, value: V) -> Result<()> {
    match dest
        .as_deref_mut()
        .ok_or(FieldError::NullReference)?
        .entry(key)
    {
        Entry::Occupied(_) => Err(FieldError::Argument.into()),
        Entry::Vacant(slot) => {
            slot.insert(value);
            Ok(())
        }
    }
}

/// Read into a preexisting dictionary. A truncated value fails the read.
/// The destination keeps entries added before a duplicate or invalid varint.
pub fn decode_uint_map_net8(
    input: Option<&[u8]>,
    mut dest: Option<&mut UIntMap>,
    mode: Compression,
    limit: usize,
) -> Result<()> {
    let raw = mode.unpack(input.unwrap_or_default(), limit)?;
    visit_uint_pairs_net8(raw.as_ref(), |key, value| {
        add(&mut dest, key, (!value.is_empty()).then(|| value.to_vec()))
    })
}

/// Object records preserve enumeration order. The CLR reader keeps complete
/// entries and reports incomplete fields without publishing a partial pair.
pub(crate) fn visit_uint_pairs_net8<'a>(
    mut input: &'a [u8],
    mut visit: impl FnMut(u32, &'a [u8]) -> Result<()>,
) -> Result<()> {
    while !input.is_empty() {
        let key = uint(&mut input)?;
        visit(key, bytes(&mut input)?)?;
    }
    Ok(())
}

fn read_strings<C: Default>(
    input: Option<&[u8]>,
    mut dest: Option<&mut BTreeMap<String, C>>,
    mode: Compression,
    limit: usize,
    mut consume: impl FnMut(&mut C, &mut &[u8]) -> Result<()>,
) -> Result<()> {
    let raw = mode.unpack(input.unwrap_or_default(), limit)?;
    let mut input = raw.as_ref();
    while !input.is_empty() {
        let key = bytes(&mut input)?;
        let count = size(&mut input)?;
        let mut values = C::default();
        for _ in 0..count {
            consume(&mut values, &mut input)?;
        }
        add(&mut dest, String::from_utf8_lossy(key).into_owned(), values)?;
    }
    Ok(())
}

/// An empty final blob is present, just like an empty interior blob.
pub fn decode_blobs_net8(
    input: Option<&[u8]>,
    dest: Option<&mut NullableBlobMap>,
    mode: Compression,
    limit: usize,
) -> Result<()> {
    read_strings(input, dest, mode, limit, |items, input| {
        items.push(Some(bytes(input)?.to_vec()));
        Ok(())
    })
}

/// The wire count includes duplicates even though the decoded set does not.
pub fn decode_sets_net8(
    input: Option<&[u8]>,
    dest: Option<&mut SetMap>,
    mode: Compression,
    limit: usize,
) -> Result<()> {
    read_strings(input, dest, mode, limit, |items, input| {
        items.insert(uint(input)?);
        Ok(())
    })
}

// Preserve the caller's enumeration order when reproducing dictionary
// bytes. Validate lengths before copying any potentially large values.
fn width(value: usize) -> usize {
    (usize::BITS - value.leading_zeros()).max(1).div_ceil(7) as usize
}
fn block_size(data: &[u8]) -> usize {
    width(data.len()) + data.len()
}

fn reserve(size: usize) -> Result<Vec<u8>> {
    if size > 0x7fff_ffc7 {
        return Err(std::io::ErrorKind::OutOfMemory.into());
    }
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(size)
        .map_err(|_| std::io::ErrorKind::OutOfMemory)?;
    Ok(buffer)
}

fn encode_entries<T>(
    input: Option<&[T]>,
    mode: Compression,
    size: impl Fn(&T) -> usize,
    write: impl Fn(&T, &mut Vec<u8>),
) -> Result<Option<Vec<u8>>> {
    let entries = input.unwrap_or_default();
    let mut buffer = reserve(
        entries
            .iter()
            .fold(0usize, |n, e| n.saturating_add(size(e))),
    )?;
    for entry in entries {
        write(entry, &mut buffer);
    }
    mode.pack(buffer)
}

/// Encode the entries of an IDictionary in enumeration order.
/// A null or empty dictionary produces a null byte array.
pub fn encode_uint_map_net8(
    entries: Option<&[UIntPair<'_>]>,
    mode: Compression,
) -> Result<Option<Vec<u8>>> {
    encode_entries(
        entries,
        mode,
        |&(k, v)| width(k as usize) + block_size(v.unwrap_or_default()),
        |&(k, v), out| {
            varint(k.into(), out);
            put(out, v.unwrap_or_default());
        },
    )
}

/// Empty and null groups have count zero. Empty and null blobs have length zero.
pub fn encode_blobs_net8(
    entries: Option<&[BlobGroup<'_>]>,
    mode: Compression,
) -> Result<Option<Vec<u8>>> {
    encode_entries(
        entries,
        mode,
        |&(k, items)| {
            let items = items.unwrap_or_default();
            items
                .iter()
                .fold(block_size(k.as_bytes()) + width(items.len()), |n, item| {
                    n.saturating_add(block_size(item.unwrap_or_default()))
                })
        },
        |&(k, items), out| {
            let items = items.unwrap_or_default();
            put(out, k.as_bytes());
            varint(items.len() as u64, out);
            for item in items {
                put(out, item.unwrap_or_default());
            }
        },
    )
}

/// Supply distinct members in the order of the CLR HashSet enumerator.
pub fn encode_sets_net8(
    entries: Option<&[SetGroup<'_>]>,
    mode: Compression,
) -> Result<Option<Vec<u8>>> {
    encode_entries(
        entries,
        mode,
        |&(k, items)| {
            let items = items.unwrap_or_default();
            items
                .iter()
                .fold(block_size(k.as_bytes()) + width(items.len()), |n, &item| {
                    n.saturating_add(width(item as usize))
                })
        },
        |&(k, items), out| {
            let items = items.unwrap_or_default();
            put(out, k.as_bytes());
            varint(items.len() as u64, out);
            for &item in items {
                varint(item.into(), out);
            }
        },
    )
}
