use super::{Decode, Key, Result, Row, Transaction};
use std::marker::PhantomData;

/// A point lookup that retains no table version. Existence is determined
/// at lookup time. The first value read uses the latest committed bytes at
/// the original physical address, then caches those bytes for this handle.
/// Use [crate::Row] for snapshots, blocks, objects and nested tables.
pub struct LiveValue<'a, V> {
    row: Row<'a, (), V>,
    transaction: PhantomData<&'a Transaction<'a>>,
}

impl Transaction<'_> {
    /// Like [Self::select_committed], including its lazy loading setting, but
    /// the result can only read the value. It never keeps old table pages
    /// for a later snapshot. Uncommitted edits, including your own, are hidden.
    /// If a key moves, the handle does not follow it. Repeat the lookup to
    /// resolve the current key. Replacing the table invalidates unread links.
    pub fn select_live_value<'a, K: Key, V: Decode>(
        &'a self,
        name: &'a str,
        key: K,
    ) -> Result<LiveValue<'a, V>> {
        let row = self.select_committed::<K, V>(name, key)?;
        Ok(LiveValue {
            row: Row {
                key: (),
                table_name: row.table_name,
                source: row.source,
                cached: row.cached,
                hint: row.hint,
                pinned: row.pinned,
                null_key_net8: row.null_key_net8,
                lifetime: row.lifetime,
            },
            transaction: PhantomData,
        })
    }
}

impl<V: Decode> LiveValue<'_, V> {
    pub fn exists(&self) -> bool {
        self.row.exists()
    }

    pub fn is_value_loaded(&self) -> bool {
        self.row.is_value_loaded()
    }

    pub fn value_bytes(&self) -> Result<Option<&[u8]>> {
        self.row.value_bytes()
    }

    pub fn value(&self) -> Result<Option<V>> {
        self.row.value()
    }
}
