//! Row<TKey,TValue> over a public mutable LTrieRow.
use super::{Net8LTrieRow, Storage, StorageLayer};
use crate::{
    BlockAddress, Result,
    data_types::{
        FromDbValue, Net8CustomSerializator, Net8DataTypesConvertor, RegistryField, Utf16String,
    },
    utils::BytesProcessing,
};
use std::marker::PhantomData;

/// CLR row semantics for direct callers of the raw constructor. Existence
/// and the decoded key are captured on construction. A loaded value stays
/// on the raw row even when its subsequent type conversion fails.
pub struct Net8DirectRow<'a, K: FromDbValue, V: FromDbValue, S: Storage = StorageLayer> {
    pub table_name: Option<Utf16String>,
    key: K::Output,
    exists: bool,
    raw: Option<Net8LTrieRow<'a, S>>,
    committed: bool,
    value_type: PhantomData<V>,
}

impl<'a, K: FromDbValue, V: FromDbValue, S: Storage> Net8DirectRow<'a, K, V, S> {
    /// Pass None for a null row. The raw row carries its owning tree.
    /// Use the committed view for the CLR useCache argument.
    pub fn from_raw(row: Option<Net8LTrieRow<'a, S>>, committed: bool) -> Result<Self> {
        Self::with_key(row, committed, K::from_db_value)
    }
    /// Reproduce the CLR constructor before, during or after engine
    /// initialization. The registry and callbacks are used only for the
    /// initial key conversion. The owning tree is carried by the raw row.
    pub fn from_raw_with_registry(
        row: Option<Net8LTrieRow<'a, S>>,
        committed: bool,
        types: &Net8DataTypesConvertor,
        codec: &Net8CustomSerializator<'_>,
    ) -> Result<Self>
    where
        K: RegistryField,
    {
        Self::with_key(row, committed, |b| {
            types.convert_back_with_codec::<K>(b, codec)
        })
    }
    fn with_key(
        row: Option<Net8LTrieRow<'a, S>>,
        committed: bool,
        decode: impl FnOnce(Option<&[u8]>) -> Result<K::Output>,
    ) -> Result<Self> {
        let exists = row.as_ref().is_some_and(Net8LTrieRow::exists);
        let key = decode(
            row.as_ref()
                .filter(|_| exists)
                .and_then(|r| r.key.as_deref()),
        )?;
        Ok(Self {
            table_name: None,
            key,
            exists,
            raw: row,
            committed,
            value_type: PhantomData,
        })
    }
    pub fn exists(&self) -> bool {
        self.exists
    }
    pub fn key(&self) -> &K::Output {
        &self.key
    }
    pub fn raw(&self) -> Option<&Net8LTrieRow<'a, S>> {
        self.raw.as_ref()
    }
    pub fn raw_mut(&mut self) -> Option<&mut Net8LTrieRow<'a, S>> {
        self.raw.as_mut()
    }
    pub fn into_raw(self) -> Option<Net8LTrieRow<'a, S>> {
        self.raw
    }
    /// Pad the current link to eight bytes, preserving longer byte arrays.
    pub fn link_to_value(&self) -> Result<Option<Vec<u8>>> {
        let Some(row) = self.raw().filter(|_| self.exists) else {
            return Ok(None);
        };
        Ok(Some(
            BytesProcessing::enlarge_big_endian_from_array(row.link_to_value(), 8)?.into_owned(),
        ))
    }
    /// Cache the first full read, including null. Further calls borrow the
    /// cached bytes and see any intervening changes made through raw_mut.
    pub fn value_bytes(&mut self) -> Result<Option<&[u8]>> {
        let Some(row) = self.raw.as_mut().filter(|_| self.exists) else {
            return Ok(None);
        };
        row.refresh_link();
        if !row.value_is_read_out {
            row.value = row.read_full_value(self.committed)?;
            row.value_is_read_out = true;
        }
        Ok(row.value.as_deref())
    }
    pub fn value(&mut self) -> Result<V::Output> {
        V::from_db_value(self.value_bytes()?)
    }
    /// Like the CLR Value property, keep the raw bytes and convert them
    /// afresh on each access using the current registrations.
    pub fn value_with_registry(
        &mut self,
        types: &Net8DataTypesConvertor,
        codec: &Net8CustomSerializator<'_>,
    ) -> Result<V::Output>
    where
        V: RegistryField,
    {
        types.convert_back_with_codec::<V>(self.value_bytes()?, codec)
    }
    pub fn get_value_from(&mut self, start: u32) -> Result<Option<Vec<u8>>> {
        self.get_value_part(start, u32::MAX)
    }
    pub fn get_value_part(&mut self, start: u32, length: u32) -> Result<Option<Vec<u8>>> {
        let Some(row) = self.raw.as_mut().filter(|_| self.exists) else {
            return Ok(None);
        };
        row.read_partial_value(start, length, self.committed)
    }
    // GetDataBlock reads the link directly when the value is still lazy.
    // It neither consults nor updates the partial-read cursor on the raw row.
    fn block_address(&self, start: u32) -> Result<Option<BlockAddress>> {
        let Some(row) = self.raw().filter(|_| self.exists) else {
            return Ok(None);
        };
        if row.has_loaded_value() {
            return Ok(BytesProcessing::substring_from_array(
                row.value.as_deref(),
                start as i32,
                Some(16),
            )?
            .and_then(|b| b.try_into().ok()));
        }
        let tree = row.root().tree;
        let ptr = row.current_address();
        if ptr == 0 {
            return Ok(None);
        }
        let (_, record) = super::record_header(&tree.storage, self.committed, ptr)?;
        if record
            .size
            .is_none_or(|n| n.saturating_sub(start as usize) < 16)
        {
            return Ok(None);
        }
        let addr = super::read(
            &tree.storage,
            self.committed,
            record.offset + u64::from(start),
            16,
        )?;
        Ok(Some(crate::array(&addr)?))
    }
    /// Read a dynamic data block at a 16-byte address in this value.
    /// Use only block addresses produced by the same tree.
    pub fn get_data_block(&self, start: u32) -> Result<Option<Vec<u8>>> {
        let Some(addr) = self.block_address(start)? else {
            return Ok(None);
        };
        self.read_block(Some(&addr))
    }
    fn read_block(&self, addr: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        let Some(row) = self.raw().filter(|_| self.exists) else {
            return Ok(None);
        };
        row.root().tree.select_data_block_net8(addr, self.committed)
    }
    pub fn get_data_block_with_fixed_address<T: FromDbValue>(
        &self,
        start: u32,
    ) -> Result<T::Output> {
        let second = self.get_data_block(start)?;
        T::from_db_value(self.read_block(second.as_deref())?.as_deref())
    }
    /// Load the saved object and retain its original index dictionary.
    pub fn object_get<T: FromDbValue>(
        &self,
    ) -> Result<Option<crate::objects::Net8Object<T::Output>>> {
        let Some(addr) = self.block_address(0)? else {
            return Ok(None);
        };
        let second = self.read_block(Some(&addr))?;
        let Some(bytes) = self.read_block(second.as_deref())? else {
            return Ok(None);
        };
        crate::objects::decode_snapshot::<T>(addr, bytes)
    }
    /// Open a read-only child of an existing row. A missing row or short
    /// value has no child. An invalid slot is absent.
    pub fn get_table(&mut self, slot: u32) -> Result<Option<super::LTrieNestedRead<'a, S>>> {
        let Some(row) = self.raw.as_mut().filter(|_| self.exists) else {
            return Ok(None);
        };
        if !row.exists() {
            return Ok(None);
        }
        let tree = row.root().tree;
        let view = tree.get_table_net8(row, slot, self.committed)?;
        Ok(view.exists().then_some(view))
    }
    /// Debug output, like the existing transaction row. Release builds
    /// do not evaluate the value or mutate its lazy-read state.
    pub fn print_out(&self, leading_text: Option<&str>)
    where
        K::Output: std::fmt::Debug,
    {
        if cfg!(debug_assertions) {
            if self.exists {
                let loaded = self.raw().filter(|row| row.has_loaded_value());
                let bytes = loaded.map(|row| row.value.as_deref());
                eprintln!(
                    "{} K = {:?}, cached bytes = {:?}",
                    leading_text.unwrap_or_default(),
                    self.key,
                    bytes
                );
            } else {
                eprintln!("Key doesn't exist");
            }
        }
    }
}
