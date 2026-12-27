//! Direct trie participants and usage counts. Transactions obtained through
//! DBreezeEngine coordinate their own table lifetimes and commit journal.
use super::LTrie;
use crate::{
    Result, invalid,
    storage::{Storage, StorageLayer},
};
use std::sync::atomic::{AtomicI64, Ordering};

/// DBreeze's ITransactable surface for manual one- and two-phase commits.
pub trait Transactable {
    fn table_name(&self) -> &str;
    fn set_table_name(&mut self, name: String);
    fn table_name_net8(&self) -> Option<&str> {
        Some(self.table_name())
    }
    fn set_table_name_net8(&mut self, name: Option<String>) {
        self.set_table_name(name.unwrap_or_default());
    }
    fn single_commit(&mut self) -> Result<()>;
    fn single_rollback(&mut self) -> Result<()>;
    fn itr_commit(&mut self) -> Result<()>;
    /// Validate a built-in trie's preparation before a group decision.
    /// Application participants keep their existing callback contract.
    #[doc(hidden)]
    fn validate_commit_finish(&self) -> Result<()> {
        Ok(())
    }
    fn itr_commit_finished(&mut self) -> Result<()>;
    fn itr_rollback(&mut self) -> Result<()>;
    fn modification_thread_id(&mut self, thread_id: i32);
    fn transaction_is_finished(&mut self, thread_id: i32) -> Result<()>;
}
impl<S: Storage> Transactable for LTrie<S> {
    fn table_name(&self) -> &str {
        &self.table_name
    }
    fn set_table_name(&mut self, name: String) {
        self.set_table_name_net8(Some(name));
    }
    fn table_name_net8(&self) -> Option<&str> {
        LTrie::table_name_net8(self)
    }
    fn set_table_name_net8(&mut self, name: Option<String>) {
        LTrie::set_table_name_net8(self, name);
    }
    fn single_commit(&mut self) -> Result<()> {
        self.commit()
    }
    fn single_rollback(&mut self) -> Result<()> {
        self.rollback()
    }
    fn itr_commit(&mut self) -> Result<()> {
        LTrie::itr_commit(self)
    }
    fn validate_commit_finish(&self) -> Result<()> {
        self.check_commit_finish()
    }
    fn itr_commit_finished(&mut self) -> Result<()> {
        LTrie::itr_commit_finished(self)
    }
    fn itr_rollback(&mut self) -> Result<()> {
        self.rollback()
    }
    fn modification_thread_id(&mut self, id: i32) {
        LTrie::modification_thread_id(self, id)
    }
    fn transaction_is_finished(&mut self, id: i32) -> Result<()> {
        LTrie::transaction_is_finished(self, id)
    }
}

/// Reference count for a manually opened table. The count is distinct
/// from the lifetime of the trie. Reaching zero does not dispose the trie.
pub struct OpenTable<S: Storage = StorageLayer> {
    pub trie: LTrie<S>,
    uses: UsageCount,
}
impl<S: Storage> OpenTable<S> {
    pub fn new(trie: LTrie<S>) -> Self {
        Self {
            trie,
            uses: UsageCount::new(),
        }
    }
    pub fn usage_count(&self) -> i64 {
        self.uses.usage_count()
    }
    pub fn add(&self) -> Result<()> {
        self.uses.add()
    }
    pub fn remove(&self, count: u64) -> Result<bool> {
        self.uses.remove(count)
    }
    pub fn dispose(self) {
        drop(self);
    }
}

struct UsageCount {
    uses: AtomicI64,
}
impl UsageCount {
    fn new() -> Self {
        Self {
            uses: AtomicI64::new(1),
        }
    }
    fn usage_count(&self) -> i64 {
        self.uses.load(Ordering::Acquire)
    }
    #[allow(deprecated, reason = "Rust 1.89 predates Atomic::try_update")]
    fn add(&self) -> Result<()> {
        self.uses
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .map(|_| ())
            .map_err(|_| invalid("open table usage counter overflow"))
    }
    #[allow(deprecated, reason = "Rust 1.89 predates Atomic::try_update")]
    fn remove(&self, count: u64) -> Result<bool> {
        let n = i64::try_from(count).map_err(|_| invalid("open table decrement too large"))?;
        self.uses
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current >= n).then(|| current - n)
            })
            .map(|old| old == n)
            .map_err(|_| invalid("open table usage counter underflow"))
    }
}

/// A reference to a manually opened trie. Copies share the same lifetime
/// and see closure at the same time. Access is serialized while in use.
pub struct SharedTrie<S: Storage = StorageLayer>(
    std::sync::Arc<std::sync::Mutex<Option<LTrie<S>>>>,
);
impl<S: Storage> Clone for SharedTrie<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<S: Storage> SharedTrie<S> {
    pub fn new(trie: LTrie<S>) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Some(trie))))
    }
    pub fn same_trie(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn is_closed(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }
    /// The callback has exclusive access. Do not enter the same reference
    /// recursively from the callback.
    pub fn with<T>(&self, action: impl FnOnce(&mut LTrie<S>) -> Result<T>) -> Result<T> {
        let mut slot = self.0.lock().map_err(|_| invalid("shared trie poisoned"))?;
        let trie = slot
            .as_mut()
            .ok_or(crate::utils::FieldError::ObjectDisposed)?;
        action(trie)
    }
    pub fn dispose(&self) {
        let old = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(old);
    }
}

/// CLR OpenTable with a nullable, replaceable reference. Dispose closes
/// the current trie exactly once. Add and Remove operate independently.
pub struct Net8OpenTable<S: Storage = StorageLayer> {
    pub trie: Option<SharedTrie<S>>,
    uses: UsageCount,
    disposed: bool,
}
impl<S: Storage> Net8OpenTable<S> {
    pub fn new(trie: Option<SharedTrie<S>>) -> Self {
        Self {
            trie,
            uses: UsageCount::new(),
            disposed: false,
        }
    }
    pub fn usage_count(&self) -> i64 {
        self.uses.usage_count()
    }
    pub fn add(&self) -> Result<()> {
        self.uses
            .add()
            .map_err(|_| crate::utils::FieldError::InvalidOperation.into())
    }
    pub fn remove(&self, count: u64) -> Result<bool> {
        self.uses
            .remove(count)
            .map_err(|_| crate::utils::FieldError::InvalidOperation.into())
    }
    pub fn dispose(&mut self) {
        if !self.disposed {
            self.disposed = true;
            if let Some(tree) = &self.trie {
                tree.dispose()
            }
        }
    }
}

/// Mutable outcome fields exposed by the low-level DBreeze child setup API.
/// An empty result requests continued traversal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LTrieSetupKidResult {
    pub iterate_further: bool,
    pub key_old_kid: Option<Vec<u8>>,
    pub val_ptr_old_kid: Option<Vec<u8>>,
    pub value_link: Option<Vec<u8>>,
}
impl Default for LTrieSetupKidResult {
    fn default() -> Self {
        Self {
            iterate_further: true,
            key_old_kid: None,
            val_ptr_old_kid: None,
            value_link: None,
        }
    }
}
