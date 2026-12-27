//! Direct links bypass index traversal. Only explicit replay can fold
//! overlong addresses or return incomplete values as full records.
use super::{
    Decode, Net8DirectSelection, Pointer, Record, RecordAccess, Result, Row, RowHint, Table,
};
use crate::utils::FieldError;
use std::sync::Arc;

pub(super) fn link<'a, K, V>(
    bytes: Option<&[u8]>,
    read: impl FnOnce(Pointer) -> Result<Row<'a, K, V>>,
) -> Result<Option<Net8DirectSelection<'a, K, V>>> {
    let Some(bytes) = bytes else { return Ok(None) };
    let Some(first) = bytes.iter().position(|&b| b != 0) else {
        return Ok(None);
    };
    let significant = &bytes[first..];
    if significant.len() > 8 {
        return Ok(None);
    }
    let position = crate::storage::pointer(significant);
    if !(64..=i64::MAX as u64).contains(&position) {
        return Ok(None);
    }
    let pointer = position.to_be_bytes();
    Ok(Some(Net8DirectSelection {
        row: read(pointer)?,
        link_to_value: Box::new(pointer),
    }))
}

pub(super) fn read<'a, K: Decode, V: Decode>(
    table: Arc<Table>,
    pointer: Pointer,
    access: RecordAccess,
    pinned: bool,
    lazy: bool,
) -> Result<Row<'a, K, V>> {
    // Decode directly from the page. Copy short resident values once
    // instead of looking up the page again or pinning it for the row.
    let (key, record, inline) = table.with_record_data(
        u64::from_be_bytes(pointer),
        access,
        |key, record, resident| {
            Ok((
                K::decode(key)?,
                record,
                if lazy {
                    None
                } else {
                    super::short_value(resident)
                },
            ))
        },
    )?;
    let mut row = Row::new(None, key, table, Some(record));
    row.hint = RowHint::Linked(access);
    row.pinned = pinned;
    if let Some(bytes) = inline {
        let size = record.size.unwrap_or_default() as u8;
        row.cached =
            std::sync::OnceLock::from(Some(crate::liana_trie::Payload::Inline(bytes, size)));
    }
    row.load_if(!lazy)
}

// 1.143 regression scenarios below.
#[derive(Clone, Copy)]
pub(super) enum Mode<'a> {
    Main(&'a dyn Fn() -> Result<bool>),
    NestedDraft,
    NestedCommitted,
}

/// For a noncanonical record only. Remember which slice CLR Row.Key
/// returned, and defer failures raised by the first nested Row.Value.
#[derive(Clone, Copy)]
pub(super) struct Slice {
    pub start: u8,
    pub len: u16,
    pub error: Option<FieldError>,
}

pub(super) fn select<'a, K: Decode, V: Decode>(
    table: Arc<Table>,
    address: Pointer,
    mode: Mode<'_>,
    pinned: bool,
) -> Result<Row<'a, K, V>> {
    let ptr = u64::from_be_bytes(address);
    let nested = matches!(mode, Mode::NestedDraft | Mode::NestedCommitted);
    match table.record(ptr) {
        Ok((key, record)) => {
            let mut row = Row::new(None, K::decode(&key)?, table, Some(record));
            row.pinned = pinned;
            Ok(row)
        }
        // A nonzero link into a root is treated as an ordinary header.
        // The MEMORY address is available only for simple layouts. Build a
        // private view if the link actually needs that part of the header.
        // Leave the native reader strict and never retry I/O failures.
        Err(e) if ptr != 0 && e.kind() == std::io::ErrorKind::InvalidData => {
            let table = if ptr < 7 && table.disk.is_none() {
                Arc::new(table.direct_memory_image(nested)?)
            } else {
                table
            };
            noncanonical(table, ptr, mode, pinned)
        }
        Err(e) => Err(e),
    }
}

fn noncanonical<'a, K: Decode, V: Decode>(
    table: Arc<Table>,
    ptr: u64,
    mode: Mode<'_>,
    pinned: bool,
) -> Result<Row<'a, K, V>> {
    use FieldError::{ArgumentOutOfRange, IndexOutOfRange, InvalidOperation, Overflow};
    let remaining = table.end().saturating_sub(ptr);
    let main = matches!(mode, Mode::Main(_));
    let draft = matches!(mode, Mode::NestedDraft);
    if remaining == 0 {
        return Err(if main {
            InvalidOperation
        } else {
            IndexOutOfRange
        }
        .into());
    }
    let h = table.read_direct(ptr, remaining.min(7) as usize)?;
    let protocol = h[0];
    let start = if protocol == 0 { 7u64 } else { 11 };
    if main && (protocol > 1 || h.len() < 7) {
        return Err(InvalidOperation.into());
    }
    // ReadUncommittedKey returns null for an unknown protocol before
    // touching the length. ReadKey treats a nonzero tag as protocol 1
    // until it has to fall back to ReadLongKey.
    let key_len = if draft && protocol > 1 {
        0
    } else {
        crate::storage::pointer(h.get(1..3).ok_or(ArgumentOutOfRange)?)
    };
    let value_start = start + key_len;
    let mut error = None;
    let mut size = match h.get(3) {
        None if draft => {
            error = Some(IndexOutOfRange);
            None
        }
        None => return Err(IndexOutOfRange.into()),
        Some(b) if b & 0x80 != 0 => None,
        Some(_) if h.len() < 7 && draft => {
            error = Some(ArgumentOutOfRange);
            None
        }
        Some(_) => Some(crate::storage::pointer(h.get(3..7).ok_or(ArgumentOutOfRange)?) as usize),
    };
    let length = size.unwrap_or(0) as u64;
    let total = value_start + length;
    if let Mode::Main(write_root) = mode {
        if total > i32::MAX as u64 {
            return Err(Overflow.into());
        }
        if total > remaining {
            // The committed 111-byte probe hands off the value to a
            // separate read when the key is complete. A short read there
            // returns the bytes actually available. The full-record path
            // instead uses Slice with the declared length.
            if value_start <= remaining.min(111) && !write_root()? {
                size = Some((remaining - value_start) as usize);
            } else {
                return Err(ArgumentOutOfRange.into());
            }
        }
    } else if draft {
        if length > 0 {
            let available = remaining.saturating_sub(value_start);
            size = if protocol > 1 || (available == 0 && total <= 4096) {
                None
            } else {
                Some(available.min(length) as usize)
            };
        }
    } else if protocol > 1 || remaining < start {
        error = Some(InvalidOperation);
        size = None;
    } else if length > 0 {
        size = Some(remaining.saturating_sub(value_start).min(length) as usize);
    }
    let null_key = !main && (remaining <= start || protocol > 1 && (draft || value_start > 111));
    let len = if null_key {
        0
    } else {
        key_len.min(remaining.saturating_sub(start)) as u16
    };
    let key = if len == 0 {
        Vec::new()
    } else {
        table.read_direct(ptr + start, len as usize)?
    };
    // A short value can have a logical start past EOF. Its actual
    // backing slice always stays inside the captured table.
    let record = Record {
        ptr,
        offset: ptr + value_start.min(remaining),
        size,
    };
    let mut row = Row::new(None, K::decode(&key)?, table, Some(record));
    row.pinned = pinned;
    row.null_key_net8 = null_key;
    row.hint = super::RowHint::Direct(Slice {
        start: start as u8,
        len,
        error,
    });
    Ok(row)
}
