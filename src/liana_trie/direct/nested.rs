//! Nested raw tries share the master's address space. A slot never moves
//! while borrowed, so updating its fixed 64-byte root does not require
//! rewriting the other slots or walking back up the ancestor chain.
use super::{
    Arc, BlockAddress, Index, LTrie, LTrieRow, Record, Scan, Storage, StorageLayer, codec,
    load_index, pointer, read, read_record,
};
use crate::liana_trie::{check_parent_key, nested_offset, nested_write_key, nested_write_offset};
use crate::{Decode, Encode, InsertResult, Key, Pointer, Result, check, invalid};
use std::marker::PhantomData;

// NestedTableInternal creates fresh TrieSettings for the child even when
// the parent has a non-default pointer width. The physical child tree uses
// the default width in nodes and the root. Addresses are table offsets.
const CHILD_WIDTH: usize = 5;

fn child_pointer(bytes: &[u8]) -> Result<u64> {
    if !(1..=8).contains(&bytes.len()) {
        return Err(crate::utils::FieldError::InvalidOperation.into());
    }
    let address = pointer(bytes);
    if address >= 1u64 << (8 * CHILD_WIDTH) {
        return Err(crate::utils::FieldError::InvalidOperation.into());
    }
    Ok(address)
}

fn mixed_root(root: &[u8], width: usize) -> bool {
    width != CHILD_WIDTH
        && root.starts_with(&[1, 1])
        && root.get(10 + width..28 + width) == Some(b"dbreeze.tiesky.com".as_slice())
}

pub struct DirectRow<'a, K, V, S: Storage = StorageLayer> {
    pub key: Option<K>,
    pub table_name: Option<String>,
    raw: LTrieRow<'a, S>,
    marker: PhantomData<V>,
}
impl<'a, K: Decode, V: Decode, S: Storage> DirectRow<'a, K, V, S> {
    pub fn from_raw(row: LTrieRow<'a, S>) -> Result<Self> {
        let key = row.exists().then(|| K::decode(&row.key)).transpose()?;
        Ok(Self {
            key,
            table_name: None,
            raw: row,
            marker: PhantomData,
        })
    }
    pub fn exists(&self) -> bool {
        self.raw.exists()
    }
    pub fn link_to_value(&self) -> Option<Pointer> {
        self.raw.link_address().map(u64::to_be_bytes)
    }
    pub fn value(&self) -> Result<Option<V>> {
        self.read_value(|bytes| bytes.map(V::decode).transpose())
    }
    pub fn key_net8(&self) -> Result<K::Output>
    where
        K: crate::data_types::FromDbValue,
    {
        K::from_db_value(self.exists().then_some(self.raw.key.as_slice()))
    }
    pub fn value_net8(&self) -> Result<V::Output>
    where
        V: crate::data_types::FromDbValue,
    {
        self.read_value(V::from_db_value)
    }
    fn read_value<T>(&self, convert: impl FnOnce(Option<&[u8]>) -> Result<T>) -> Result<T> {
        if !self.exists() {
            return convert(None);
        }
        if self.raw.value_is_read_out {
            return convert(self.raw.value.as_deref());
        }
        convert(self.raw.get_full_value(self.raw.root.committed)?.as_deref())
    }
    pub fn get_value_part(&self, start: u32, len: u32) -> Result<Option<Vec<u8>>> {
        self.raw
            .get_partial_value(start, len, self.raw.root.committed)
    }
    pub fn get_table(&self, slot: u32) -> Result<LTrieNestedRead<'a, S>> {
        self.raw.get_table(slot)
    }
    pub fn get_data_block(&self, start: u32) -> Result<Option<Vec<u8>>> {
        let Some(address) = self.get_value_part(start, 16)? else {
            return Ok(None);
        };
        self.raw.root.tree.select_block(
            &crate::array(&address)?,
            self.raw.root.committed,
            self.raw.root.block_width as usize,
        )
    }
    pub fn get_data_block_with_fixed_address<T: Decode>(&self, start: u32) -> Result<Option<T>> {
        let Some(address) = self.get_data_block(start)? else {
            return Ok(None);
        };
        self.raw
            .root
            .tree
            .select_block(
                &crate::array(&address)?,
                self.raw.root.committed,
                self.raw.root.block_width as usize,
            )?
            .as_deref()
            .map(T::decode)
            .transpose()
    }
    pub fn into_raw(self) -> LTrieRow<'a, S> {
        self.raw
    }
}
impl<'a, S: Storage> LTrieRow<'a, S> {
    pub fn typed<K: Decode, V: Decode>(self) -> Result<DirectRow<'a, K, V, S>> {
        DirectRow::from_raw(self)
    }
    pub fn get_table(&self, slot: u32) -> Result<LTrieNestedRead<'a, S>> {
        let Some(pos) = nested_offset(slot) else {
            return LTrieNestedRead::from_slot(self.root.tree, None, self.root.committed);
        };
        LTrieNestedRead::open(
            self.root.tree,
            self.resolve_record(self.root.committed)?,
            pos,
            self.root.committed,
        )
    }
}

pub struct LTrieNestedRead<'a, S: Storage = StorageLayer> {
    tree: &'a LTrie<S>,
    index: Arc<Index>,
    committed: bool,
    offset: Option<u64>,
    pub values_lazy_loading_is_on: bool,
}
impl<'a, S: Storage> LTrieNestedRead<'a, S> {
    fn open(
        tree: &'a LTrie<S>,
        record: Option<Record>,
        pos: usize,
        committed: bool,
    ) -> Result<Self> {
        let offset = record
            .filter(|r| r.size.is_some_and(|n| n >= pos + 64))
            .map(|r| r.offset + pos as u64);
        Self::at_offset(tree, offset, committed)
    }
    pub(super) fn at_offset(
        tree: &'a LTrie<S>,
        offset: Option<u64>,
        committed: bool,
    ) -> Result<Self> {
        let slot = offset
            .map(|p| read(&tree.storage, committed, p, 64).map(|data| (p, data)))
            .transpose()?;
        Self::from_slot(tree, slot, committed)
    }
    fn from_slot(
        tree: &'a LTrie<S>,
        slot: Option<(u64, Vec<u8>)>,
        committed: bool,
    ) -> Result<Self> {
        let (offset, index) = match slot {
            Some((p, root)) => {
                check(!mixed_root(&root, tree.width), "unknown root protocol")?;
                (
                    Some(p),
                    load_index(&tree.storage, committed, &root, CHILD_WIDTH)?,
                )
            }
            None => (None, Index::new()),
        };
        Ok(Self {
            tree,
            index: Arc::new(index),
            committed,
            offset,
            values_lazy_loading_is_on: true,
        })
    }
    pub fn exists(&self) -> bool {
        self.offset.is_some()
    }
    pub fn count(&self) -> u64 {
        self.index.len() as u64
    }
    pub fn get_table(&self, key: impl Key, slot: u32) -> Result<Self> {
        let Some(pos) = nested_offset(slot) else {
            return Self::from_slot(self.tree, None, self.committed);
        };
        let Some(key) = key.encode_optional_key()? else {
            return Self::from_slot(self.tree, None, self.committed);
        };
        let mut sub = Self::open(
            self.tree,
            self.index.get(&key).copied(),
            pos,
            self.committed,
        )?;
        sub.values_lazy_loading_is_on = self.values_lazy_loading_is_on;
        Ok(sub)
    }
    fn block_root(&self) -> super::LTrieRootNode<'a, S> {
        let mut root = self.tree.root(self.committed);
        root.block_width = self.tree.width.min(CHILD_WIDTH) as u8;
        root
    }
    pub fn select<K: Key + Decode, V: Decode>(&self, key: K) -> Result<DirectRow<'a, K, V, S>> {
        let key = key.encode_key()?;
        let r = self.index.get(&key).copied();
        self.block_root()
            .row(key, r, self.values_lazy_loading_is_on, false)?
            .typed()
    }
    pub fn select_direct<K: Decode, V: Decode>(
        &self,
        ptr: Pointer,
    ) -> Result<DirectRow<'a, K, V, S>> {
        let (key, r) = read_record(&self.tree.storage, self.committed, u64::from_be_bytes(ptr))?;
        self.block_root()
            .row(key, Some(r), self.values_lazy_loading_is_on, false)?
            .typed()
    }
    pub fn scan<K: Decode, V: Decode>(
        &self,
        scan: Scan,
    ) -> impl Iterator<Item = Result<DirectRow<'a, K, V, S>>> + '_ {
        let lazy = self.values_lazy_loading_is_on && !scan.is_eager();
        let root = self.block_root();
        let scan = if self.exists() { scan } else { Scan::default() };
        scan.index_rows(&self.index).map(move |pair| {
            let (k, r) = pair?;
            root.row(k, Some(r), lazy, false)?.typed()
        })
    }
    pub fn select_data_block(&self, ptr: &BlockAddress) -> Result<Option<Vec<u8>>> {
        self.tree
            .select_block(ptr, self.committed, self.tree.width.min(CHILD_WIDTH))
    }
}

/// An exclusive handle on a nested root. Only the master can commit,
/// prepare or roll back. Borrowing a child prevents its parent from moving.
pub struct LTrieNestedTable<'a, S: Storage = StorageLayer> {
    tree: &'a mut LTrie<S>,
    index: Arc<Index>,
    offset: u64,
    pub values_lazy_loading_is_on: bool,
}
impl<S: Storage> LTrie<S> {
    pub fn get_table(
        &self,
        key: &[u8],
        slot: u32,
        committed: bool,
    ) -> Result<LTrieNestedRead<'_, S>> {
        let Some(pos) = nested_offset(slot) else {
            return LTrieNestedRead::from_slot(self, None, committed);
        };
        LTrieNestedRead::open(self, self.record_at(key, committed), pos, committed)
    }
    /// An absent key or unrepresentable slot has no child root.
    pub fn get_table_net8<'a>(
        &'a self,
        row: &mut super::Net8LTrieRow<'_, S>,
        slot: u32,
        committed: bool,
    ) -> Result<LTrieNestedRead<'a, S>> {
        crate::exceptions::DBreezeErrorCode::StaleTableLinks
            .require(std::ptr::eq(row.root().tree, self))?;
        let Some(start) = nested_offset(slot) else {
            return LTrieNestedRead::from_slot(self, None, committed);
        };
        let start = start as u32;
        let slot = if row.key.is_some()
            && row.exists()
            && let Some(root) = row.read_partial_value(start, 64, committed)?
            && root.len() == 64
        {
            Some((
                u64::try_from(row.value_start_pointer)
                    .map_err(|_| invalid("missing nested pointer"))?
                    + u64::from(start),
                root,
            ))
        } else {
            None
        };
        LTrieNestedRead::from_slot(self, slot, committed)
    }

    /// Check the slot and key before entering the local rollback region.
    pub fn insert_table_net8(&mut self, key: &[u8], slot: u32) -> Result<LTrieNestedTable<'_, S>> {
        self.writable()?;
        let start = nested_write_offset(slot)? as u32;
        check_parent_key(key)?;
        self.insert_slot(key, start)
    }

    /// Historical 1.143 slot aliasing and local rollback, for disposable fixtures only.
    pub fn insert_table_replay_net8(
        &mut self,
        key: &[u8],
        slot: u32,
    ) -> Result<LTrieNestedTable<'_, S>> {
        self.writable()?;
        self.insert_slot(key, slot.wrapping_mul(64))
    }

    fn insert_slot(&mut self, key: &[u8], start: u32) -> Result<LTrieNestedTable<'_, S>> {
        let prepared = (|| {
            if u64::from(start) + 64 > i32::MAX as u64 {
                return Err(crate::utils::FieldError::ArgumentOutOfRange.into());
            }
            let offset = match self.record_at(key, false) {
                Some(r) if r.size.is_some_and(|n| n >= start as usize + 64) => r.offset,
                _ => self.add_partially(key, &[0; 64], start)?.1,
            } + u64::from(start);
            let root = read(&self.storage, false, offset, 64)?;
            Ok((offset, root))
        })();
        if let Ok((_, root)) = &prepared
            && mixed_root(root, self.width)
        {
            return Err(invalid("unknown root protocol"));
        }
        let prepared = prepared.and_then(|(offset, root)| {
            load_index(&self.storage, false, &root, CHILD_WIDTH).map(|index| (offset, index))
        });
        let (offset, index) = match prepared {
            Ok(data) => data,
            Err(e) => {
                self.rollback()?;
                return Err(e);
            }
        };
        self.modified = true;
        Ok(LTrieNestedTable {
            tree: self,
            index: Arc::new(index),
            offset,
            values_lazy_loading_is_on: true,
        })
    }

    pub fn insert_table(&mut self, key: &[u8], slot: u32) -> Result<LTrieNestedTable<'_, S>> {
        self.writable()?;
        let pos = nested_write_offset(slot)?;
        check_parent_key(key)?;
        let mut rec = self.record_at(key, false);
        if rec.and_then(|r| r.size).is_none_or(|n| n < pos + 64) {
            self.add_partially(key, &[0; 64], pos as u32)?;
            rec = self.record_at(key, false);
        }
        LTrieNestedTable::open(self, rec, pos, true)
    }
}
impl<'a, S: Storage> LTrieNestedTable<'a, S> {
    fn open(tree: &'a mut LTrie<S>, rec: Option<Record>, pos: usize, lazy: bool) -> Result<Self> {
        let view = LTrieNestedRead::open(tree, rec, pos, false)?;
        let offset = view.offset.ok_or_else(|| invalid("missing nested root"))?;
        let index = view.index;
        Ok(Self {
            tree,
            index,
            offset,
            values_lazy_loading_is_on: lazy,
        })
    }
    pub fn count(&self) -> u64 {
        self.index.len() as u64
    }
    pub fn as_read(&self) -> LTrieNestedRead<'_, S> {
        LTrieNestedRead {
            tree: self.tree,
            index: self.index.clone(),
            offset: Some(self.offset),
            committed: false,
            values_lazy_loading_is_on: self.values_lazy_loading_is_on,
        }
    }
    fn flush(&mut self) -> Result<()> {
        self.tree.modified = true;
        let root = codec::build(&self.index, CHILD_WIDTH, |node| {
            child_pointer(&self.tree.storage.table_write_to_the_end(node)?)
        })?;
        self.tree.storage.table_write_by_offset(self.offset, &root)
    }
    fn write(&mut self, key: Vec<u8>, bytes: Option<&[u8]>, skip: bool) -> Result<InsertResult> {
        let old = self.index.get(&key).copied();
        if skip && let Some(r) = old {
            return Ok(InsertResult {
                pointer: r.ptr.to_be_bytes(),
                was_updated: true,
            });
        }
        let rec = self
            .tree
            .write_detached_with(&key, bytes, old, child_pointer)?;
        Arc::make_mut(&mut self.index).insert(key, rec);
        if old.is_none_or(|r| r.ptr != rec.ptr) {
            self.flush()?;
        }
        Ok(InsertResult {
            pointer: rec.ptr.to_be_bytes(),
            was_updated: old.is_some(),
        })
    }
    pub fn insert(&mut self, key: impl Key, value: impl Encode) -> Result<InsertResult> {
        self.insert_or_skip(key, value, false)
    }
    pub fn insert_or_skip(
        &mut self,
        key: impl Key,
        value: impl Encode,
        skip: bool,
    ) -> Result<InsertResult> {
        self.write(
            nested_write_key(key)?,
            value.encode_value()?.as_deref(),
            skip,
        )
    }
    pub fn insert_part(&mut self, key: impl Key, start: u32, part: &[u8]) -> Result<InsertResult> {
        let key = nested_write_key(key)?;
        let pos = start as usize;
        let end = pos
            .checked_add(part.len())
            .filter(|&n| n <= i32::MAX as usize)
            .ok_or_else(|| invalid("partial value overflow"))?;
        let rec = self.index.get(&key).copied();
        if let Some(record) = rec
            && record.size.is_some_and(|n| n >= end)
        {
            if !part.is_empty() {
                self.tree
                    .storage
                    .table_write_by_offset(record.offset + pos as u64, part)?;
                self.tree.modified = true;
            }
            return Ok(InsertResult {
                pointer: record.ptr.to_be_bytes(),
                was_updated: true,
            });
        }
        let mut value = self
            .tree
            .root(false)
            .row(key.clone(), rec, true, false)?
            .get_full_value(false)?
            .unwrap_or_default();
        value.resize(end, 0);
        value[pos..].copy_from_slice(part);
        self.write(key, Some(&value), false)
    }
    pub fn remove(&mut self, key: impl Key) -> Result<bool> {
        if Arc::make_mut(&mut self.index)
            .remove(&key.encode_key()?)
            .is_none()
        {
            return Ok(false);
        }
        self.flush()?;
        Ok(true)
    }
    pub fn clear(&mut self) -> Result<()> {
        self.index = Arc::default();
        self.flush()
    }
    pub fn get_table(&mut self, key: impl Key, slot: u32) -> Result<LTrieNestedTable<'_, S>> {
        let pos = nested_write_offset(slot)?;
        let key = nested_write_key(key)?;
        if self
            .index
            .get(&key)
            .and_then(|r| r.size)
            .is_none_or(|n| n < pos + 64)
        {
            self.insert_part(key.as_slice(), pos as u32, &[0; 64])?;
        }
        let rec = self.index.get(&key).copied();
        LTrieNestedTable::open(self.tree, rec, pos, self.values_lazy_loading_is_on)
    }
    pub fn insert_data_block(
        &mut self,
        ptr: Option<BlockAddress>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        self.tree
            .insert_block(ptr, data, self.tree.width.min(CHILD_WIDTH))
    }
}

#[cfg(test)]
mod tests {
    use super::child_pointer;

    #[test]
    fn child_address_must_fit_five_bytes_without_truncation() {
        let max = (1u64 << 40) - 1;
        for width in 1..=8 {
            let value = max.min(u64::MAX >> (8 * (8 - width)));
            assert_eq!(
                child_pointer(&value.to_be_bytes()[8 - width..]).unwrap(),
                value
            );
        }
        assert!(child_pointer(&(max + 1).to_be_bytes()).is_err());
        assert!(child_pointer(&[]).is_err());
        assert!(child_pointer(&[0; 9]).is_err());
    }
}
