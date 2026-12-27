//! Direct LTrie overloads with CLR null keys and validation order.
use super::{LTrie, LTrieRootNode, LTrieRow, Storage};
use crate::{
    Result,
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
    utils::FieldError,
};

pub(super) fn key_size(key: &[u8]) -> Result<()> {
    Code::KeyTooLong.require(key.len() <= u16::MAX as usize)
}

pub(super) fn required_key(key: Option<&[u8]>) -> Result<&[u8]> {
    match key {
        Some(key) => Ok(key),
        None => Err(DBreezeException::from_code(Code::NullKey)?.into()),
    }
}

impl<S: Storage> LTrie<S> {
    /// Only failures during mutation enter the rollback boundary. Validate
    /// arguments before calling this method so earlier writes stay intact.
    fn apply_net8<T>(&mut self, operation: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        match operation(self) {
            Ok(value) => Ok(value),
            Err(error) => {
                self.rollback()?;
                Err(error)
            }
        }
    }

    pub fn add_net8(
        &mut self,
        key: Option<&[u8]>,
        value: Option<&[u8]>,
        skip_existing: bool,
    ) -> Result<(Vec<u8>, bool)> {
        self.writable()?;
        let key = required_key(key)?;
        key_size(key)?;
        self.apply_net8(|tree| tree.add(key, value, skip_existing))
    }

    pub fn add_partially_net8(
        &mut self,
        key: Option<&[u8]>,
        part: Option<&[u8]>,
        start: u32,
    ) -> Result<(Vec<u8>, u64, bool)> {
        self.writable()?;
        let key = required_key(key)?;
        if u64::from(start) + part.map_or(0, |p| p.len() as u64) > i32::MAX as u64 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        key_size(key)?;
        let Some(part) = part else {
            return Err(DBreezeException::from_code(Code::NullPartialValue)?.into());
        };
        self.apply_net8(|tree| {
            let result = tree.add_partially(key, part, start)?;
            tree.modified = true;
            Ok(result)
        })
    }

    pub fn remove_net8(
        &mut self,
        key: Option<&[u8]>,
        retrieve: bool,
    ) -> Result<(bool, Option<Vec<u8>>)> {
        self.writable()?;
        let Some(key) = key else {
            return Ok((false, None));
        };
        key_size(key)?;
        self.apply_net8(|tree| tree.remove(key, retrieve))
    }

    /// Reject null keys before looking up the source. Check destination
    /// length only when there is a record to rename.
    pub fn change_key_net8(
        &mut self,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
    ) -> Result<Option<[u8; 8]>> {
        self.writable()?;
        let (old, new) = (required_key(old)?, required_key(new)?);
        if !self.draft.contains_key(old) {
            return Ok(None);
        }
        key_size(new)?;
        self.apply_net8(|tree| tree.change_key(old, new))
    }

    pub fn get_key_net8(
        &self,
        key: Option<&[u8]>,
        committed: bool,
        lazy: bool,
    ) -> Result<LTrieRow<'_, S>> {
        self.root(committed).get_key_net8(key, lazy)
    }
}

impl<'a, S: Storage> LTrieRootNode<'a, S> {
    /// The reader overload of LTrie.GetKey keeps a null key on a missing row.
    pub fn get_key_net8(&self, key: Option<&[u8]>, lazy: bool) -> Result<LTrieRow<'a, S>> {
        match key {
            Some(key) => self.get_key(key, lazy),
            None => Ok(LTrieRow::new(self)),
        }
    }
    /// Direct LTrieRootNode.GetKey uses the generation map even on a
    /// committed root. Internal terminals return only their record link.
    pub fn get_key_core(&self, key: Option<&[u8]>, lazy: bool) -> Result<LTrieRow<'a, S>> {
        match key {
            Some(key) => self.lookup(key, lazy, true),
            None => Ok(LTrieRow::new(self)),
        }
    }
}
