//! Direct mutation of a root without the table-level error boundary.
use super::{
    LTrie, LTrieRow, Storage, StorageLayer,
    crud::{key_size, required_key},
};
use crate::{Result, exceptions::DBreezeErrorCode as Code};

/// A single writer for a raw root. Like LTrieRootNode in DBreeze, root
/// operations do not roll back earlier edits on error. Use rollback before
/// continuing after a failed change. Reacquire the editor after recreation.
pub struct LTrieRootEditor<'a, S: Storage = StorageLayer> {
    tree: &'a mut LTrie<S>,
    stale: bool,
}

impl<S: Storage> LTrie<S> {
    /// Borrow the active draft exclusively. Dropping this view neither
    /// commits nor rolls back the owning tree.
    pub fn edit_root(&mut self) -> LTrieRootEditor<'_, S> {
        LTrieRootEditor::new(self)
    }
}
impl<'a, S: Storage> LTrieRootEditor<'a, S> {
    pub fn new(tree: &'a mut LTrie<S>) -> Self {
        Self { tree, stale: false }
    }
    pub fn tree(&self) -> &LTrie<S> {
        self.tree
    }
    pub fn records_count(&self) -> u64 {
        self.tree.count(false)
    }
    pub fn empty_pointer(&self) -> Vec<u8> {
        self.tree.draft_root().empty_pointer()
    }
    pub fn link_to_zero_node(&self) -> &[u8] {
        self.tree.draft_root().link_to_zero_node()
    }

    fn active(&self) -> Result<()> {
        Code::StaleTableLinks.require(!self.stale)
    }

    /// Returns an error before exposing rows with stale links.
    pub fn get_key(&self, key: Option<&[u8]>, lazy: bool) -> Result<LTrieRow<'_, S>> {
        self.active()?;
        self.tree.draft_root().get_key_core(key, lazy)
    }

    pub fn add_key(
        &mut self,
        key: Option<&[u8]>,
        value: Option<&[u8]>,
        skip_existing: bool,
    ) -> Result<(Option<Vec<u8>>, bool)> {
        self.active()?;
        let Some(key) = key else {
            return Ok((None, false));
        };
        key_size(key)?;
        let (p, updated) = self.tree.add(key, value, skip_existing)?;
        Ok((Some(p), updated))
    }
    pub fn add_key_partially(
        &mut self,
        key: Option<&[u8]>,
        part: Option<&[u8]>,
        start: u32,
    ) -> Result<(Option<Vec<u8>>, i64, bool)> {
        self.active()?;
        let Some(key) = key else {
            return Ok((None, -1, false));
        };
        key_size(key)?;
        Code::NullPartialValue.require(part.is_some())?;
        let (p, offset, updated) = self
            .tree
            .add_partially(key, part.unwrap_or_default(), start)?;
        Ok((Some(p), offset as i64, updated))
    }

    pub fn remove_key(
        &mut self,
        key: Option<&[u8]>,
        retrieve: bool,
    ) -> Result<(bool, Option<Vec<u8>>)> {
        self.active()?;
        let Some(key) = key else {
            return Ok((false, None));
        };
        key_size(key)?;
        self.tree.remove(key, retrieve)
    }

    /// An invalid destination preserves both the source and earlier edits.
    pub fn change_key(
        &mut self,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
    ) -> Result<Option<[u8; 8]>> {
        self.active()?;
        self.tree.change_key(required_key(old)?, required_key(new)?)
    }

    pub fn remove_all(&mut self, recreate: bool) -> Result<()> {
        self.active()?;
        self.tree.clear_root(recreate)?;
        self.stale = recreate;
        Ok(())
    }

    pub fn save_gm_nodes_starting_from(&mut self, index: i32) -> Result<()> {
        self.active()?;
        self.tree.save_gm_nodes_starting_from(index)
    }

    // Only the outer LTrie commit and rollback update DtTableFixed.
    fn finish(&mut self, op: fn(&mut LTrie<S>) -> Result<()>) -> Result<()> {
        self.active()?;
        let version = self.tree.dt_table_fixed;
        op(self.tree)?;
        self.tree.dt_table_fixed = version;
        Ok(())
    }
    pub fn commit(&mut self) -> Result<()> {
        self.finish(LTrie::commit)
    }
    pub fn rollback(&mut self) -> Result<()> {
        self.finish(LTrie::rollback)
    }
    pub fn transactional_commit(&mut self) -> Result<()> {
        self.active()?;
        self.tree.itr_commit()
    }
    pub fn transactional_rollback(&mut self) -> Result<()> {
        self.rollback()
    }
}
impl<S: Storage> super::TrieRootNode<S> for LTrieRootEditor<'_, S> {
    fn as_ltrie_root(&self) -> Result<super::LTrieRootNode<'_, S>> {
        self.active()?;
        Ok(self.tree.draft_root())
    }
}
