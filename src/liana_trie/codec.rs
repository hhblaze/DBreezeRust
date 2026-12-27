//! Compact trie node codec shared by direct storage, internal tables and nested roots.
use super::{Index, Record};
use crate::{Result, check, invalid, storage::pointer};
use std::collections::HashSet;

pub(super) fn read_node(
    p: u64,
    width: usize,
    mut read: impl FnMut(u64, usize) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let slot = width + 2;
    check((64..=i64::MAX as u64).contains(&p), "invalid node pointer")?;
    let size = read(p, 2)?;
    check(size.len() == 2, "short node header")?;
    let len = pointer(&size) as usize;
    check(
        (width..=width + 256 * slot).contains(&len) && (len - width).is_multiple_of(slot),
        "invalid node size",
    )?;
    let node = read(p + 2, len)?;
    check(node.len() == len, "truncated node")?;
    Ok(node)
}

pub(super) fn load(
    root: &[u8],
    width: usize,
    read: impl FnMut(u64, usize) -> Result<Vec<u8>>,
    record: impl FnMut(u64) -> Result<(Vec<u8>, Record)>,
) -> Result<Index> {
    let (index, count) = walk(root, width, read, record)?;
    check(index.len() as u64 == count, "incorrect root count")?;
    Ok(index)
}

// A root and its reachable records are from the same version on every
// normal load. Only a previously validated, displaced parent can retain
// an earlier root while the nodes at its addresses have been updated.
pub(super) fn walk(
    root: &[u8],
    width: usize,
    read: impl FnMut(u64, usize) -> Result<Vec<u8>>,
    record: impl FnMut(u64) -> Result<(Vec<u8>, Record)>,
) -> Result<(Index, u64)> {
    check(
        root.len() == 64 && (1..=8).contains(&width),
        "invalid root size or pointer width",
    )?;
    if root.iter().all(|&b| b == 0) {
        return Ok((Index::new(), 0));
    }
    let slot = width + 2;
    check(
        root[0] <= 1 && root[1] == 1 && &root[slot + 8..slot + 26] == b"dbreeze.tiesky.com",
        "unknown root protocol",
    )?;
    let count = pointer(&root[slot..slot + 8]);
    let first = pointer(&root[2..slot]);
    Ok((walk_from(first, width, read, record)?, count))
}

// Only called with a validated pointer width. The caller may have
// retained the first node rather than the whole 64-byte header.
pub(super) fn walk_from(
    first: u64,
    width: usize,
    mut read: impl FnMut(u64, usize) -> Result<Vec<u8>>,
    mut record: impl FnMut(u64) -> Result<(Vec<u8>, Record)>,
) -> Result<Index> {
    let slot = width + 2;
    let mut index = Index::new();
    let mut seen = HashSet::new();
    let mut stack = Vec::new();
    if first != 0 {
        stack.push(first);
    }
    while let Some(p) = stack.pop() {
        check(
            (64..=i64::MAX as u64).contains(&p) && seen.insert(p),
            "invalid or cyclic node",
        )?;
        let node = read_node(p, width, &mut read)?;
        let mut add = |ptr: u64| -> Result<()> {
            check(
                (64..=i64::MAX as u64).contains(&ptr),
                "invalid record pointer",
            )?;
            let (k, r) = record(ptr)?;
            check(index.insert(k, r).is_none(), "duplicate key")
        };
        let term = pointer(&node[..width]);
        if term != 0 {
            add(term)?;
        }
        for child in node[width..].chunks_exact(slot) {
            let ptr = pointer(&child[2..]);
            if ptr == 0 {
                continue;
            }
            match child[1] {
                0 => stack.push(ptr),
                1 => add(ptr)?,
                _ => return Err(invalid("invalid child flag")),
            }
        }
    }
    Ok(index)
}

// Build nodes bottom-up, closing each shared prefix once. No recursion on long keys.
pub(super) fn build(
    index: &Index,
    width: usize,
    mut append: impl FnMut(&[u8]) -> Result<u64>,
) -> Result<[u8; 64]> {
    build_levels(index, width, false, |_, node| append(node))
}

fn empty_root(width: usize) -> [u8; 64] {
    let mut root = [0; 64];
    root[..2].copy_from_slice(&[1, 1]);
    root[width + 10..width + 28].copy_from_slice(b"dbreeze.tiesky.com");
    root
}

pub(super) fn build_levels(
    index: &Index,
    width: usize,
    retain_zero_node: bool,
    mut append: impl FnMut(usize, &mut Vec<u8>) -> Result<u64>,
) -> Result<[u8; 64]> {
    check((1..=8).contains(&width), "invalid pointer width")?;
    let slot = width + 2;
    let mut emit = |depth: usize, mut node: Vec<u8>| -> Result<[u8; 8]> {
        let len = (node.len() - 2) as u16;
        node[..2].copy_from_slice(&len.to_be_bytes());
        let addr = append(depth, &mut node)?;
        check(
            width == 8 || addr < 1u64 << (width * 8),
            "node pointer overflow",
        )?;
        Ok(addr.to_be_bytes())
    };
    let mut nodes = vec![vec![0; slot]];
    let mut prev: &[u8] = &[];
    let mut iter = index.iter().peekable();
    while let Some((key, r)) = iter.next() {
        let shared = key.iter().zip(prev).take_while(|(a, b)| a == b).count();
        while nodes.len() > shared + 1 {
            let label = prev[nodes.len() - 2];
            let addr = emit(nodes.len() - 1, nodes.pop().unwrap())?;
            let parent = nodes.last_mut().unwrap();
            parent.extend([label, 0]);
            parent.extend_from_slice(&addr[8 - width..]);
        }
        let next = iter.peek().map_or(0, |(s, _)| {
            key.iter().zip(s.iter()).take_while(|(a, b)| a == b).count()
        });
        let depth = shared.max(next);
        while nodes.len() <= depth {
            nodes.push(vec![0; slot]);
        }
        let node = nodes.last_mut().unwrap();
        check(
            width == 8 || r.ptr < 1u64 << (width * 8),
            "record pointer overflow",
        )?;
        let bytes = r.ptr.to_be_bytes();
        if key.len() == depth {
            node[2..slot].copy_from_slice(&bytes[8 - width..]);
        } else {
            node.extend([key[depth], 1]);
            node.extend_from_slice(&bytes[8 - width..]);
        }
        prev = key;
    }
    while nodes.len() > 1 {
        let label = prev[nodes.len() - 2];
        let addr = emit(nodes.len() - 1, nodes.pop().unwrap())?;
        let parent = nodes.last_mut().unwrap();
        parent.extend([label, 0]);
        parent.extend_from_slice(&addr[8 - width..]);
    }
    let mut root = empty_root(width);
    if retain_zero_node || !index.is_empty() {
        let addr = emit(nodes.len() - 1, nodes.pop().unwrap())?;
        root[2..slot].copy_from_slice(&addr[8 - width..]);
    }
    root[slot..slot + 8].copy_from_slice(&(index.len() as u64).to_be_bytes());
    Ok(root)
}

/// Protocol 0 can save four bytes of value space to become protocol 1.
/// With protocol 1 a record retains its capacity until a larger value moves.
pub(super) fn replacement(
    key: &[u8],
    value: Option<&[u8]>,
    old: Option<Record>,
    read_cap: impl FnOnce(u64) -> Result<Vec<u8>>,
) -> Result<(bool, Vec<u8>)> {
    crate::exceptions::DBreezeErrorCode::KeyTooLong.require(key.len() <= u16::MAX as usize)?;
    let size = value.map(<[u8]>::len);
    let n = size.unwrap_or(0);
    check(n <= i32::MAX as usize, "value too large")?;
    let (reuse, reserve) = if let Some(old) = old {
        let previous = old.size.unwrap_or(0);
        if old.offset - old.ptr == 11 + key.len() as u64 {
            let bytes = read_cap(old.ptr + 7)?;
            check(bytes.len() == 4, "truncated capacity")?;
            let cap = pointer(&bytes) as usize;
            (n <= cap, Some(cap.max(n)))
        } else if n == previous {
            (true, None)
        } else if n + 4 <= previous {
            (true, Some(previous - 4))
        } else {
            (false, Some(n))
        }
    } else {
        (false, None)
    };
    let mut bytes = Vec::with_capacity(11 + key.len() + n);
    bytes.push(u8::from(reserve.is_some()));
    bytes.extend((key.len() as u16).to_be_bytes());
    bytes.extend(size.map_or(0x80000000, |s| s as u32).to_be_bytes());
    if let Some(cap) = reserve {
        bytes.extend((cap as u32).to_be_bytes());
    }
    bytes.extend_from_slice(key);
    bytes.extend_from_slice(value.unwrap_or_default());
    Ok((reuse, bytes))
}
