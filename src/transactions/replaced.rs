use super::{ActiveRows, ReadPolicy, Row, RowSource, Rows, Scan, TableSource, Transaction};
use crate::{
    Decode, Key, Result,
    exceptions::{DBreezeErrorCode as Code, DBreezeException, TableNotOperableException},
    invalid,
    liana_trie::Table,
};
use std::sync::Arc;

pub(super) enum RestoredCount {
    Previous(u64),
    Pending,
}

/// Read-only, pinned view of the primary index after a .NET file replacement.
/// The count can exceed the reachable rows. Scans follow the physical edges,
/// so a returned key can be out of order or absent from point lookups.
/// Use [Transaction::verify_table] to check integrity separately.
pub struct Net8ReplacedTable<'tx> {
    tx: &'tx Transaction<'tx>,
    table: Arc<Table>,
}

impl Transaction<'_> {
    // Only the explicit CLR replay path can move files with live writes.
    // Closing a storage drops its unflushed records, but leaves modified
    // generation nodes in the write table owned by the transaction.
    pub(super) fn replace_with_writes(
        &mut self,
        name: &str,
        source: TableSource<'_>,
        count: u64,
    ) -> Result<()> {
        let engine = self.engine;
        let mut state = engine.lock()?;
        let donor = match &source {
            TableSource::Table(other) => Some(*other),
            TableSource::File(_) => None,
        };
        let dirty_donor = if let Some(other) = donor
            && let Some(draft) = self.writes.get(other)
        {
            draft
                .snapshot()
                .disk_edits_pending(state.table(other, true)?.count())
        } else {
            false
        };
        let pending = if let Some(draft) = self.writes.get(name) {
            let table = draft.snapshot();
            if table.disk_edits_pending(count) {
                let tree = table
                    .tree
                    .as_ref()
                    .ok_or_else(|| invalid("disk tree required"))?;
                let committed = state.table(name, true)?;
                Some(tree.detached_write_tree(&table, &committed)?)
            } else {
                None
            }
        } else {
            None
        };

        let mut detached = false;
        let root = if pending.is_some() {
            super::ReplacementRoot::ReloadOnRollback
        } else {
            super::ReplacementRoot::Previous
        };
        let result = state.replace_physical(name, source, root, || {
            detached = self.writes.contains_key(name)
                || donor.is_some_and(|other| self.writes.contains_key(other));
            self.discard_draft(name);
            if let Some(other) = donor {
                self.discard_draft(other);
            }
        });
        if let Err(error) = result {
            drop(state);
            // A transfer error after releasing the drafts cannot leave a
            // transaction which silently commits only the surviving edits.
            if detached {
                self.terminate();
            }
            return Err(error);
        }
        if let Some(other) = donor.filter(|_| dirty_donor) {
            self.disposed_dirty_donor
                .get_or_insert_with(|| other.to_owned());
        }
        if let Some(tree) = pending {
            let mut table = state.table(name, true)?;
            Arc::make_mut(&mut table).tree = Some(tree);
            self.attach_draft(name, table, true);
            self.restored_counts
                .insert(name.to_owned(), RestoredCount::Pending);
        } else {
            self.restored_counts
                .entry(name.to_owned())
                .or_insert(RestoredCount::Previous(count));
        }
        Ok(())
    }

    fn donor_rollback_error(name: &str) -> std::io::Error {
        let cause = match DBreezeException::throw(Code::Rollback, name, None) {
            Ok(error) => error,
            Err(error) => return error,
        };
        TableNotOperableException::with_source(name, cause).into()
    }

    pub(super) fn check_disposed_donor(&mut self, commit: bool) -> Result<()> {
        let Some(name) = self.disposed_dirty_donor.take() else {
            return Ok(());
        };
        let reason = if commit {
            "TransactionsCoordinator.Commit tablesForTransaction.Count > 1"
        } else {
            "TransactionsCoordinator.Rollback tablesForTransaction.Count > 1"
        };
        self.engine.lock()?.fail(reason);
        self.rollback();
        if commit {
            let first = DBreezeException::throw(Code::TransactionalCommit, &name, None)?;
            let second = DBreezeException::throw(Code::TransactionalRollback, &name, None)?;
            Err(std::io::Error::other(format!("{first} --> {second}")))
        } else {
            Err(Self::donor_rollback_error(&name))
        }
    }

    /// Close this transaction and release all its reservations. Like CLR
    /// Dispose, report a rollback failure if a replacement explicitly
    /// replayed the disposal of a modified donor. Drop cannot return it.
    pub fn dispose_net8(self) -> Result<()> {
        if let Some(name) = self.disposed_dirty_donor.as_deref() {
            return Err(Self::donor_rollback_error(name));
        }
        Ok(())
    }

    /// Inspect a copy of a table written through a stale .NET write root.
    /// Open a new transaction after the replacement. This does not repair
    /// the index or change validation for any other reads.
    pub fn read_replaced_table_net8(&self, name: &str) -> Result<Net8ReplacedTable<'_>> {
        Ok(Net8ReplacedTable {
            tx: self,
            table: self.point_table(name)?,
        })
    }
}

impl<'tx> Net8ReplacedTable<'tx> {
    /// Count stored in the root, even if fewer rows can be reached.
    pub fn count(&self) -> u64 {
        self.table.count()
    }

    /// Follow the requested edge and compare the entire stored key.
    pub fn select<K: Key, V: Decode>(&self, key: K) -> Result<Row<'tx, K, V>> {
        Row::select(self.table.clone(), key, ReadPolicy::ReplacedNet8, None)?
            .pin_snapshot()
            .load_if(!self.tx.values_lazy_loading_is_on)
    }

    fn rows<K: Decode, V: Decode>(&self, mut scan: Scan) -> Rows<'tx, K, V> {
        scan.prefetch = !self.tx.values_lazy_loading_is_on;
        let mut rows = ActiveRows::from_tree(self.table.clone(), None, scan.pin_snapshot());
        if let Some(cursor) = &mut rows.disk {
            cursor.read_replaced_net8();
        }
        Rows::with_source(RowSource::Active(rows))
    }

    /// Enumerate stored keys in forward edge order.
    pub fn select_forward<K: Decode, V: Decode>(&self) -> Rows<'tx, K, V> {
        self.rows(Scan::default())
    }

    /// Enumerate stored keys in reverse edge order.
    pub fn select_backward<K: Decode, V: Decode>(&self) -> Rows<'tx, K, V> {
        self.rows(Scan::default().backward())
    }

    /// First reachable row in forward edge order.
    pub fn min<K: Decode, V: Decode + 'tx>(&self) -> Result<Option<Row<'tx, K, V>>> {
        self.select_forward().extreme()
    }

    /// First reachable row in reverse edge order.
    pub fn max<K: Decode, V: Decode + 'tx>(&self) -> Result<Option<Row<'tx, K, V>>> {
        self.select_backward().extreme()
    }
}
