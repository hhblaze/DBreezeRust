//! Mutable fields of the .NET LTrieRow. The owning tree is borrowed for
//! the row's lifetime, so a table replacement cannot invalidate the row.
use super::{
    LTrie, LTrieRootNode, LTrieRow, Storage, StorageLayer, read, record_header, row_address,
};
use crate::{Result, exceptions::DBreezeErrorCode, utils::FieldError};

/// Use this interface when porting code that explicitly edits row fields.
/// For ordinary lookups use [LTrieRow]. The key survives link reassignment,
/// while the value and the cached header belong to the physical address.
pub struct Net8LTrieRow<'a, S: Storage = StorageLayer> {
    root: LTrieRootNode<'a, S>,
    pub key: Option<Vec<u8>>,
    pub value: Option<Vec<u8>>,
    pub value_is_read_out: bool,
    pub value_start_pointer: i64,
    pub value_full_length: u32,
    link: Option<Vec<u8>>,
    address: u64,
    link_edited: bool,
    value_is_null: bool,
    // A borrow of LTrie excludes a second commit. The only possible
    // transitions are from an uninitialized or draft header to this epoch.
    committed_header: bool,
}

impl<'a, S: Storage> LTrieRow<'a, S> {
    /// Move a lookup result into its CLR field representation.
    pub fn into_net8(self) -> Net8LTrieRow<'a, S> {
        let address = self.link_address().unwrap_or_default();
        let link = self
            .assigned_link
            .map(Vec::from)
            .unwrap_or_else(|| self.root.tree.link(self.record.map_or(0, |r| r.ptr)));
        let header =
            !self.value_is_read_out && self.record.is_some() && self.value_start_pointer >= 0;
        Net8LTrieRow {
            key: (self.has_key || !self.key.is_empty()).then_some(self.key),
            value: self.value,
            value_is_read_out: self.value_is_read_out,
            value_start_pointer: self.value_start_pointer,
            value_full_length: self.value_full_length,
            link: Some(link),
            address,
            link_edited: false,
            value_is_null: header && self.record.is_some_and(|r| r.size.is_none()),
            committed_header: header && self.root.committed,
            root: self.root,
        }
    }
}

impl<'a, S: Storage> Net8LTrieRow<'a, S> {
    /// Create a detached row with a null key and a zero-filled link.
    pub fn new(root: &LTrieRootNode<'a, S>) -> Self {
        Self {
            root: root.tree.root(root.committed),
            key: None,
            value: None,
            value_is_read_out: false,
            value_start_pointer: -1,
            value_full_length: 0,
            link: Some(root.empty_pointer()),
            address: 0,
            link_edited: false,
            value_is_null: false,
            committed_header: false,
        }
    }
    /// Validate a separately held root view after edits to its Tree field.
    pub fn root_with_fields<'v>(
        &self,
        fields: &'v Net8LTrieRootNode<'a, S>,
    ) -> Result<&'v Net8LTrieRootNode<'a, S>> {
        DBreezeErrorCode::StaleTableLinks
            .require(std::ptr::eq(fields.checked_tree()?, self.root.tree))?;
        Ok(fields)
    }

    /// Release the tree borrow but retain the row's current fields and link.
    pub fn detach(mut self) -> DetachedLTrieRow {
        self.refresh_link();
        DetachedLTrieRow {
            incarnation: self.root.tree.incarnation,
            // The CLR creates a separate root per committed lookup.
            // A draft row shares the tree's active root.
            saved_root: self.root.committed.then(|| {
                (
                    self.root.records_count(),
                    self.root.link_to_zero_node().into(),
                )
            }),
            header_epoch: self.committed_header.then_some(self.root.tree.record_epoch),
            key: self.key,
            value: self.value,
            value_is_read_out: self.value_is_read_out,
            value_start_pointer: self.value_start_pointer,
            value_full_length: self.value_full_length,
            link: self.link,
            address: self.address,
            value_is_null: self.value_is_null,
        }
    }

    pub fn root(&self) -> &LTrieRootNode<'a, S> {
        &self.root
    }
    pub fn exists(&self) -> bool {
        self.current_address() != 0
    }
    pub fn link_to_value(&self) -> Option<&[u8]> {
        self.link.as_deref()
    }
    /// Edits are visible to exists() immediately. Before the next value
    /// read or detach, discard the header if the numeric address changed.
    pub fn link_to_value_mut(&mut self) -> Option<&mut [u8]> {
        self.refresh_link();
        self.link_edited = true;
        self.link.as_deref_mut()
    }
    /// Null, zero and out-of-range links represent an absent row.
    pub fn set_link_to_value(&mut self, link: Option<Vec<u8>>) -> Result<()> {
        self.reset_value(link.as_deref().map_or(0, row_address));
        self.link = link;
        Ok(())
    }
    fn reset_value(&mut self, address: u64) {
        self.address = address;
        self.link_edited = false;
        self.value = None;
        self.value_is_read_out = false;
        self.value_start_pointer = -1;
        self.value_full_length = 0;
        self.value_is_null = false;
        self.committed_header = false;
    }
    pub(super) fn current_address(&self) -> u64 {
        if self.link_edited {
            self.link.as_deref().map_or(0, row_address)
        } else {
            self.address
        }
    }
    pub(super) fn has_loaded_value(&self) -> bool {
        self.value_is_read_out && self.current_address() == self.address
    }
    pub(super) fn refresh_link(&mut self) {
        if self.link_edited {
            let current = self.current_address();
            if current != self.address {
                self.reset_value(current);
            }
            self.link_edited = false;
        }
    }

    pub fn read_full_value(&mut self, committed: bool) -> Result<Option<Vec<u8>>> {
        self.read_partial_value(0, u32::MAX, committed)
    }
    pub fn read_partial_value(
        &mut self,
        start: u32,
        length: u32,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        self.refresh_link();
        if self.value_is_read_out {
            let Some(bytes) = &self.value else {
                return Ok(None);
            };
            return Ok(range(bytes.len(), start, length).map(|r| bytes[r].to_vec()));
        }
        if self.address == 0 {
            return Ok(None);
        }
        let storage = &self.root.tree.storage;
        if committed && (!self.committed_header || self.value_start_pointer < 0) {
            let (_, r) = record_header(storage, true, self.address)?;
            self.value_is_null = r.size.is_none();
            self.value_full_length = r.size.unwrap_or_default() as u32;
            self.value_start_pointer = r.offset as i64;
            self.committed_header = true;
        } else if !committed
            && (self.value_start_pointer < 0 || self.value_full_length > i32::MAX as u32)
        {
            // The draft path fills the two out parameters independently.
            // A null, empty or out-of-range result never sets the address.
            self.value_start_pointer = -1;
            self.value_full_length = 0;
            let (_, r) = record_header(storage, false, self.address)?;
            let Some(n) = r.size else { return Ok(None) };
            self.value_full_length = n as u32;
            let Some(part) = range(n, start, length) else {
                return Ok(None);
            };
            if part.is_empty() {
                return Ok(Some(Vec::new()));
            }
            self.value_start_pointer = r.offset as i64;
            return read(storage, false, r.offset + part.start as u64, part.len()).map(Some);
        }
        if self.value_is_null {
            return Ok(None);
        }
        let Some(part) = range(self.value_full_length as usize, start, length) else {
            return Ok(None);
        };
        if part.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let offset = self
            .value_start_pointer
            .checked_add(part.start as i64)
            .ok_or(FieldError::Overflow)?;
        let count = i32::try_from(part.len()).map_err(|_| FieldError::Overflow)?;
        read(storage, committed, offset as u64, count as usize).map(Some)
    }
}

// Empty input and a zero-length request take precedence over a start
// beyond the end. End itself is an empty slice, later positions are null.
pub(super) fn range(n: usize, start: u32, length: u32) -> Option<std::ops::Range<usize>> {
    if n == 0 || length == 0 {
        return Some(0..0);
    }
    let start = start as usize;
    let available = n.checked_sub(start)?;
    Some(start..start + available.min(length as usize))
}

/// A raw row retained across changes to the owning tree. No reference or
/// lock is kept alive. Supply the original tree on every access. The link
/// is a physical address, so an update that moved a record does not make
/// this row follow the key. Use a new lookup to get the latest record.
pub struct DetachedLTrieRow {
    incarnation: i64,
    saved_root: Option<(u64, Box<[u8]>)>,
    header_epoch: Option<u64>,
    pub key: Option<Vec<u8>>,
    pub value: Option<Vec<u8>>,
    pub value_is_read_out: bool,
    pub value_start_pointer: i64,
    pub value_full_length: u32,
    link: Option<Vec<u8>>,
    address: u64,
    value_is_null: bool,
}

impl DetachedLTrieRow {
    fn check_owner<S: Storage>(&self, tree: &LTrie<S>) -> Result<()> {
        DBreezeErrorCode::StaleTableLinks.require(tree.incarnation == self.incarnation)
    }
    /// A committed row keeps its original count and zero-node link. A
    /// draft row sees changes in the active root, including logical clears.
    pub fn root<'a, S: Storage>(&self, tree: &'a LTrie<S>) -> Result<Net8LTrieRootNode<'a, S>> {
        self.check_owner(tree)?;
        if let Some((count, link)) = &self.saved_root {
            Ok(Net8LTrieRootNode {
                tree: Some(tree),
                empty_pointer: Some(vec![0; tree.width]),
                link_to_zero_node: Some(link.to_vec()),
                records_count: *count,
                incarnation: self.incarnation,
                committed: true,
            })
        } else {
            Ok(tree.draft_root().into_net8())
        }
    }
    pub fn exists<S: Storage>(&self, tree: &LTrie<S>) -> Result<bool> {
        self.check_owner(tree)?;
        Ok(self.address != 0)
    }
    pub fn link_to_value<S: Storage>(&self, tree: &LTrie<S>) -> Result<Option<&[u8]>> {
        self.check_owner(tree)?;
        Ok(self.link.as_deref())
    }
    pub fn set_link_to_value(&mut self, link: Option<Vec<u8>>) -> Result<()> {
        self.address = link.as_deref().map_or(0, row_address);
        self.link = link;
        self.value = None;
        self.value_is_read_out = false;
        self.value_start_pointer = -1;
        self.value_full_length = 0;
        self.value_is_null = false;
        self.header_epoch = None;
        Ok(())
    }
    pub fn read_full_value<S: Storage>(
        &mut self,
        tree: &LTrie<S>,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        self.read_partial_value(tree, 0, u32::MAX, committed)
    }
    pub fn read_partial_value<S: Storage>(
        &mut self,
        tree: &LTrie<S>,
        start: u32,
        length: u32,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        // CLR checks ValueIsReadOut before accessing the tree, even if the
        // physical table has since been replaced.
        if self.value_is_read_out {
            return Ok(self
                .value
                .as_ref()
                .and_then(|bytes| range(bytes.len(), start, length).map(|r| bytes[r].to_vec())));
        }
        self.check_owner(tree)?;
        let root = tree.root(self.saved_root.is_some());
        // Reuse the borrowed reader, moving the link without copying the
        // key or the payload. Keep partial metadata even on a failed read.
        let mut raw = Net8LTrieRow {
            root,
            key: None,
            value: None,
            value_is_read_out: false,
            value_start_pointer: self.value_start_pointer,
            value_full_length: self.value_full_length,
            link: self.link.take(),
            address: self.address,
            link_edited: false,
            value_is_null: self.value_is_null,
            committed_header: self.header_epoch == Some(tree.record_epoch),
        };
        let result = raw.read_partial_value(start, length, committed);
        self.link = raw.link;
        self.value_start_pointer = raw.value_start_pointer;
        self.value_full_length = raw.value_full_length;
        self.value_is_null = raw.value_is_null;
        self.header_epoch = raw.committed_header.then_some(tree.record_epoch);
        result
    }
}

/// Editable CLR root fields. This is a separate view of the root, never a
/// way to write arbitrary addresses into the table. Use LTrieRootEditor for
/// structural changes. Arrays belong to the view, as do the fields on a row.
pub struct Net8LTrieRootNode<'a, S: Storage = StorageLayer> {
    pub tree: Option<&'a LTrie<S>>,
    pub empty_pointer: Option<Vec<u8>>,
    pub link_to_zero_node: Option<Vec<u8>>,
    pub records_count: u64,
    incarnation: i64,
    committed: bool,
}

impl<'a, S: Storage> Net8LTrieRootNode<'a, S> {
    /// Like the public constructor, read the committed root.
    pub fn new(tree: Option<&'a LTrie<S>>) -> Result<Self> {
        Ok(tree
            .ok_or(FieldError::NullReference)?
            .get_trie_read_node()
            .into_net8())
    }

    /// The count overload reads the field directly, even on a modified view.
    pub fn count(&self) -> u64 {
        self.records_count
    }

    /// Check the current Tree field before accessing the root via a row.
    fn checked_tree(&self) -> Result<&'a LTrie<S>> {
        let tree = self.tree.ok_or(FieldError::NullReference)?;
        DBreezeErrorCode::StaleTableLinks.require(tree.incarnation == self.incarnation)?;
        Ok(tree)
    }

    /// The exposed empty link is a private zeroed array of the root's width.
    pub fn new_row(&self) -> Result<Net8LTrieRow<'a, S>> {
        let root = self.checked_tree()?.root(self.committed);
        Ok(Net8LTrieRow {
            root,
            key: None,
            value: None,
            value_is_read_out: false,
            value_start_pointer: -1,
            value_full_length: 0,
            link: self.empty_pointer.as_ref().map(|p| vec![0; p.len()]),
            address: 0,
            link_edited: false,
            value_is_null: false,
            committed_header: false,
        })
    }
}

impl<'a, S: Storage> LTrieRootNode<'a, S> {
    pub fn into_net8(self) -> Net8LTrieRootNode<'a, S> {
        Net8LTrieRootNode {
            tree: Some(self.tree),
            empty_pointer: Some(self.empty_pointer()),
            link_to_zero_node: Some(self.link_to_zero_node().to_vec()),
            records_count: self.records_count(),
            incarnation: self.tree.incarnation,
            committed: self.committed,
        }
    }
}

/// The CLR ITrieRootNode is a marker. Its consumers cast the object to
/// LTrieRootNode. A custom marker with no concrete view fails that cast.
pub trait TrieRootNode<S: Storage = StorageLayer> {
    fn as_ltrie_root(&self) -> Result<LTrieRootNode<'_, S>> {
        Err(FieldError::InvalidCast.into())
    }
    fn count_net8(&self) -> Result<u64> {
        Ok(self.as_ltrie_root()?.records_count())
    }
}
impl<S: Storage> TrieRootNode<S> for LTrieRootNode<'_, S> {
    fn as_ltrie_root(&self) -> Result<LTrieRootNode<'_, S>> {
        Ok(self.tree.root(self.committed))
    }
}
impl<S: Storage> TrieRootNode<S> for Net8LTrieRootNode<'_, S> {
    fn as_ltrie_root(&self) -> Result<LTrieRootNode<'_, S>> {
        Ok(self.checked_tree()?.root(self.committed))
    }
    fn count_net8(&self) -> Result<u64> {
        Ok(self.records_count)
    }
}
impl<S: Storage> LTrie<S> {
    /// Resolve a CLR interface argument before a lookup or a scan.
    /// A null argument reads the draft of the receiving tree.
    pub fn resolve_root_net8<'r>(
        &'r self,
        root: Option<&'r dyn TrieRootNode<S>>,
    ) -> Result<LTrieRootNode<'r, S>> {
        match root {
            None => Ok(self.draft_root()),
            Some(root) => root.as_ltrie_root(),
        }
    }

    /// The count overload honors the public field on an edited view.
    pub fn count_root_net8(&self, root: Option<&dyn TrieRootNode<S>>) -> Result<u64> {
        match root {
            None => Ok(self.count(false)),
            Some(root) => root.count_net8(),
        }
    }
}
