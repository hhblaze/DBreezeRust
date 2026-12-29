use crate::{
    DBreezeEngine, Decode, Encode, Key, Result, check,
    disk_trie::ReadPolicy,
    engine::{ReplacementRoot, valid},
    liana_trie::{
        Record, RecordAccess, Table, check_parent_key, nested_offset, nested_write_key,
        nested_write_offset,
    },
    storage::block_descriptor,
};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    marker::PhantomData,
    ops::Bound::{self, Excluded, Included, Unbounded},
    rc::Rc,
    sync::Arc,
};
fn write_key(key: impl Key) -> Result<Vec<u8>> {
    match key.encode_optional_key()? {
        Some(k) => Ok(k),
        None => Err(crate::exceptions::DBreezeException::from_code(
            crate::exceptions::DBreezeErrorCode::NullKey,
        )?
        .into()),
    }
}

fn partial_value(key: &[u8], bytes: Option<Vec<u8>>, start: u32) -> Result<(Vec<u8>, usize)> {
    use crate::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    let end = start as usize + bytes.as_ref().map_or(0, Vec::len);
    if end > i32::MAX as usize {
        return Err(crate::utils::FieldError::ArgumentOutOfRange.into());
    }
    Code::KeyTooLong.require(key.len() <= u16::MAX as usize)?;
    let Some(bytes) = bytes else {
        return Err(DBreezeException::from_code(Code::NullPartialValue)?.into());
    };
    Ok((bytes, end))
}
pub type Pointer = [u8; 8];
pub type BlockAddress = [u8; 16];

/// Result of a successful lookup through a CLR byte-array link.
/// A 1.144 lookup returns its own eight-byte pointer. Only historical
/// replay can return more bytes than `row.link_to_value()`.
pub struct Net8DirectSelection<'a, K, V> {
    pub row: Row<'a, K, V>,
    pub link_to_value: Box<[u8]>,
}

fn replay_direct_link<'a, K, V>(
    link: Option<&[u8]>,
    zero: impl FnOnce() -> Result<()>,
    read: impl FnOnce(Pointer) -> Result<Row<'a, K, V>>,
) -> Result<Option<Net8DirectSelection<'a, K, V>>> {
    let Some(bytes) = link else { return Ok(None) };
    let bytes = &bytes[bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len())..];
    if bytes.is_empty() {
        zero()?;
        return Ok(None);
    }
    // UInt64 shifts in the CLR mask the count to six bits. Additional
    // octets therefore add into lanes that are already occupied.
    let mut address = 0u64;
    for (i, &byte) in bytes.iter().rev().enumerate() {
        address = address.wrapping_add(u64::from(byte) << ((i % 8) * 8));
    }
    if address > i64::MAX as u64 {
        return Err(crate::utils::FieldError::Overflow.into());
    }
    let pointer = address.to_be_bytes();
    let row = read(pointer)?;
    let link_to_value = if bytes.len() > 8 {
        bytes.into()
    } else {
        pointer.as_slice().into()
    };
    Ok(Some(Net8DirectSelection { row, link_to_value }))
}
// Transaction.SelectDirect reads offset zero before testing the link.
// A committed root 01 01 xx yyyy yyyy looks like a protocol 1 record
// with an 11-byte header, 256 + xx key bytes and a size from the last
// four address bytes. Only check the span. Never return root contents.
fn direct_zero_net8(committed: &Table, visible_end: u64) -> Result<()> {
    use crate::utils::FieldError;
    if committed.disk.is_some() {
        let header = committed.read(0, 7)?;
        if header == [0; 7] {
            return Ok(());
        }
        if !header.starts_with(&[1, 1]) {
            return Err(FieldError::InvalidOperation.into());
        }
        let size = crate::storage::pointer(&header[3..]);
        let len = 11 + 256 + u64::from(header[2]) + if size >> 31 == 0 { size } else { 0 };
        if len > i32::MAX as u64 {
            return Err(FieldError::Overflow.into());
        }
        if len <= visible_end {
            return Ok(());
        }
    } else if committed.memory_zero_fits(visible_end) {
        return Ok(());
    }
    Err(FieldError::ArgumentOutOfRange.into())
}

/// One writer owns each draft. A dirty reader clones the Arc while the
/// writer is between mutations. Future mutations then use copy-on-write.
pub(crate) struct Draft(std::sync::Mutex<DraftState>);
#[derive(Clone)]
pub(crate) struct DraftState {
    pub(crate) table: Arc<Table>,
    pub(crate) modified: bool,
}
pub(crate) struct Edit<'a> {
    state: std::sync::MutexGuard<'a, DraftState>,
    was_modified: bool,
}
impl Edit<'_> {
    // Only for proven no-ops. Never clear a preceding edit, including
    // replacements of equal-length values or edits to nested slots.
    fn unchanged(mut self) {
        self.state.modified = self.was_modified;
    }
    // Validate against the same snapshot used for the write. Only a
    // read-only failure here can restore the previous modification flag.
    fn validated<V>(self, read: impl FnOnce(&Table) -> Result<V>) -> Result<(Self, V)> {
        match read(&self) {
            Ok(value) => Ok((self, value)),
            Err(error) => {
                self.unchanged();
                Err(error)
            }
        }
    }
}
impl Draft {
    #[cfg(test)]
    pub(crate) fn hold_for_cleanup_test(&self) -> impl Drop + '_ {
        self.0.lock().unwrap()
    }

    fn snapshot(&self) -> Arc<Table> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .table
            .clone()
    }
    fn modified(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).modified
    }
    fn for_commit(&self) -> DraftState {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn edit(&self) -> Edit<'_> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let was_modified = std::mem::replace(&mut state.modified, true);
        Edit {
            state,
            was_modified,
        }
    }
}
impl std::ops::Deref for Edit<'_> {
    type Target = Table;
    fn deref(&self) -> &Table {
        &self.state.table
    }
}
impl std::ops::DerefMut for Edit<'_> {
    fn deref_mut(&mut self) -> &mut Table {
        Arc::make_mut(&mut self.state.table)
    }
}
pub enum TableSource<'a> {
    File(&'a std::path::Path),
    Table(&'a str),
}
#[derive(Clone, Copy, Debug)]
pub struct InsertResult {
    pub pointer: Pointer,
    pub was_updated: bool,
}
pub struct Transaction<'a> {
    /// Owner metadata. The transaction itself is bound to the creating thread.
    pub managed_thread_id: std::thread::ThreadId,
    /// Signed CLR-style metadata. The number is process-local. Editing
    /// either ID never transfers the actual write reservation or Drop.
    pub managed_thread_id_net8: i32,
    creator: std::thread::ThreadId,
    creator_number: i32,
    replay_owner_fields: bool,
    /// UTC ticks since 0001-01-01, in the same units as DateTime.Ticks.
    pub created_udt: i64,
    /// Modifiers apply only to requests using the .NET read visibility scope.
    pub read_visibility_scope_modifier_generate_new_table_for_read: bool,
    pub read_visibility_scope_modifier_dirty_read: bool,
    synchronized: bool,
    terminated: bool,
    owns_session: bool,
    /// Fetch row values on first access by default. Set false before selecting
    /// to prefetch the payload when a row is returned.
    pub values_lazy_loading_is_on: bool,
    pub(crate) engine: &'a DBreezeEngine,
    table_reads: crate::engine::TableReads,
    restored_counts: BTreeMap<String, replaced::RestoredCount>,
    disposed_dirty_donor: Option<String>,
    nested_reads: std::cell::RefCell<Vec<NestedCache>>,
    pub(crate) net8_vectors: crate::vector::Bindings,
    pub(crate) vector_reads: std::cell::RefCell<crate::vector::ReadCache>,
    pub(crate) vector_loaders: BTreeMap<String, crate::vector::Loader>,
    pub(crate) vector_settings: BTreeMap<String, crate::vector::VectorTableParameters>,
    pub(crate) vector_rng: BTreeMap<String, crate::vector::BucketStates>,
    pub(crate) quantization: BTreeMap<String, crate::vector::TurboQuantParams>,
    pub(crate) quantizer: crate::turbo_quant::Cache,
    pub(crate) pending_text: BTreeMap<String, crate::text_search::TextEdits>,
    pub(crate) text_blocks: crate::text_search::BlockReader,
    pub(crate) text_update_incomplete: bool,
    pub(crate) bm25: Option<Box<crate::text_bm25::Pending>>,
    sorter_limit: i32,
    pending: BTreeMap<String, BTreeMap<Vec<u8>, Pending>>,
    writes: BTreeMap<String, Arc<Draft>>,
    owner: PhantomData<Rc<()>>,
}
impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.terminated {
            self.rollback();
            self.engine.release(self.owns_session);
        } else if self.owns_session {
            self.engine.release_session();
        }
    }
}
impl<'a> Transaction<'a> {
    /// Stable positive thread number in this Rust process, independent
    /// of any concurrently running CLR host.
    #[allow(deprecated, reason = "Rust 1.89 predates Atomic::try_update")]
    pub fn current_managed_thread_id_net8() -> i32 {
        use std::sync::atomic::{AtomicI32, Ordering};
        static NEXT: AtomicI32 = AtomicI32::new(1);
        thread_local! {
            static NUMBER:i32=NEXT.fetch_update(Ordering::Relaxed,Ordering::Relaxed,
                |value|value.checked_add(1)).expect("managed thread numbers exhausted");
        }
        NUMBER.with(|id| *id)
    }

    fn is_owner(&self) -> bool {
        // The !Send transaction stays on its creator thread. Mutable
        // compatibility fields cannot change its identity in 1.144.
        self.creator == std::thread::current().id()
            && (!self.replay_owner_fields
                || (self.managed_thread_id == self.creator
                    && self.managed_thread_id_net8 == self.creator_number))
    }

    /// Reproduce the 1.143 owner checks on disposable fixtures. Changing
    /// metadata in this mode may prevent a commit or change read visibility.
    /// This never transfers a reservation or permits cross-thread use.
    pub fn replay_owner_fields_net8(&mut self) {
        self.replay_owner_fields = true;
    }
    pub(crate) fn require_owner(&self) -> Result<()> {
        crate::exceptions::DBreezeErrorCode::TransactionWrongThread.require(self.is_owner())
    }
    pub(crate) fn utc_ticks() -> i64 {
        621_355_968_000_000_000
            + (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                / 100) as i64
    }
    pub(crate) fn new(
        engine: &'a DBreezeEngine,
        version: crate::engine::ReadVersion,
        created_udt: i64,
        owns_session: bool,
    ) -> Self {
        Self {
            engine,
            managed_thread_id: std::thread::current().id(),
            creator: std::thread::current().id(),
            creator_number: Self::current_managed_thread_id_net8(),
            replay_owner_fields: false,
            managed_thread_id_net8: Self::current_managed_thread_id_net8(),
            created_udt,
            synchronized: false,
            terminated: false,
            owns_session,
            read_visibility_scope_modifier_generate_new_table_for_read: false,
            read_visibility_scope_modifier_dirty_read: false,
            values_lazy_loading_is_on: true,
            table_reads: crate::engine::TableReads::new(version),
            restored_counts: Default::default(),
            disposed_dirty_donor: None,
            nested_reads: Default::default(),
            net8_vectors: Default::default(),
            vector_reads: Default::default(),
            vector_loaders: Default::default(),
            vector_settings: Default::default(),
            vector_rng: Default::default(),
            quantization: Default::default(),
            quantizer: Default::default(),
            pending_text: Default::default(),
            text_blocks: Default::default(),
            text_update_incomplete: false,
            bm25: None,
            sorter_limit: RandomKeySorter::DEFAULT_LIMIT,
            pending: BTreeMap::new(),
            writes: BTreeMap::new(),
            owner: PhantomData,
        }
    }
    pub fn synchronize_tables(&mut self, names: &[&str]) -> Result<()> {
        self.synchronize_names(Some(names.iter().copied().map(Some)))
    }

    /// CLR params string[] overload. A null array fails before reserving
    /// the transaction's one synchronization attempt.
    pub fn synchronize_tables_net8(&mut self, names: Option<&[Option<&str>]>) -> Result<()> {
        let names = names.ok_or(crate::utils::FieldError::ArgumentNull)?;
        self.synchronize_tables_list_net8(Some(names))
    }

    /// CLR `IList<string>` overload. Even a null list consumes the attempt.
    pub fn synchronize_tables_list_net8(&mut self, names: Option<&[Option<&str>]>) -> Result<()> {
        self.synchronize_names(names.map(|v| v.iter().copied()))
    }

    fn synchronize_names<'s>(
        &mut self,
        names: Option<impl ExactSizeIterator<Item = Option<&'s str>>>,
    ) -> Result<()> {
        use crate::{exceptions::DBreezeErrorCode as Code, utils::FieldError};
        self.require_owner()?;
        self.ensure_active()?;
        let failed = |code: Code| code.wrap(std::io::ErrorKind::InvalidData.into());
        if std::mem::replace(&mut self.synchronized, true) {
            return Err(failed(Code::AlreadySynchronized));
        }
        let names = names.ok_or(FieldError::ArgumentNull)?;
        if names.len() == 0 {
            return Err(failed(Code::EmptyReservation));
        }
        if self.engine.has_write_reservation()? {
            return Err(failed(Code::ReserveTables));
        }
        let names = names
            .map(|name| {
                crate::user_tables::user_table_pattern_is_ok(name.ok_or(FieldError::NullReference)?)
            })
            .collect::<Result<Vec<_>>>()?;
        self.engine.reserve(&names, true).map(drop)
    }
    pub fn is_terminated(&self) -> bool {
        self.terminated
    }
    pub(crate) fn ensure_active(&self) -> Result<()> {
        crate::exceptions::DBreezeErrorCode::TransactionMissing.require(!self.terminated)
    }
    fn terminate(&mut self) {
        self.rollback();
        self.terminated = true;
        // The separate explicit session lock lasts until Drop.
        self.engine.release(false);
    }
    // Reserve before looking up the original document. Opening a mutable
    // draft here would turn even an unchanged replacement into a write.
    pub(crate) fn reserve_bm25(&mut self, name: &str) -> Result<()> {
        valid(name)?;
        drop(self.reserve_write(name)?);
        Ok(())
    }
    fn reserve_write(
        &mut self,
        name: &str,
    ) -> Result<std::sync::MutexGuard<'a, crate::engine::State>> {
        self.require_owner()?;
        self.ensure_active()?;
        self.engine
            .reserve_table(name)
            .inspect_err(|_| self.terminate())
    }
    /// Immediate maintenance. A successful replacement consumes the source files.
    /// For an internal table, reserve both names. Other sessions can continue
    /// on unrelated tables. An external file requires a single local session.
    ///
    /// Pending changes block replacement. A skipped update or removal of a
    /// missing key does not. Opening a consumed donor for writing can create
    /// an empty donor even when no key changed. Verify its contents before
    /// retrying. A later rollback cannot undo a successful replacement.
    pub fn restore_table_from_the_other_file(
        &mut self,
        name: &str,
        source: TableSource<'_>,
    ) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.ready_for_restore(name)?;
        self.restore_ready(name, source)
    }

    fn ready_for_restore(&mut self, name: &str) -> Result<()> {
        valid(name)?;
        self.require_bm25_idle(name)?;
        // Opening the writer alone is not TableIsModified. Inspect the
        // participant under its draft lock before discarding any handles.
        if self.writes.get(name).is_some_and(|draft| draft.modified())
            || self.pending.get(name).is_some_and(|ops| !ops.is_empty())
        {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        self.require_text_idle(name)?;
        if self.engine.lock()?.table_mode(name)? != crate::StorageMode::Disk {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "table replacement requires local disk storage",
            ));
        }
        Ok(())
    }

    fn restore_ready(&mut self, name: &str, source: TableSource<'_>) -> Result<()> {
        let donor = match source {
            TableSource::Table(other) => {
                if other == name {
                    return Err(crate::utils::FieldError::Argument.into());
                }
                self.ready_for_restore(other)?;
                Some(other)
            }
            TableSource::File(_) => None,
        };
        drop(self.reserve_write(name)?);
        if let Some(other) = donor {
            drop(self.reserve_write(other)?);
        }
        let mut state = self.engine.lock()?;
        state.require_index_idle(name)?;
        if let Some(other) = donor {
            state.require_index_idle(other)?;
        }
        state.replace_physical(name, source, ReplacementRoot::Current, || {
            // Release clean handles only after validation. Otherwise a cached
            // pre-transfer root could be committed over the new file.
            self.discard_draft(name);
            if let Some(other) = donor {
                self.discard_draft(other);
            }
        })?;
        drop(state);
        for table in std::iter::once(name).chain(donor) {
            self.restored_counts.remove(table);
            self.pending_text.remove(table);
            self.discard_cleared_graph(table);
        }
        Ok(())
    }
    /// CLR overload with nullable strings. A true flag resolves source as
    /// a user table name. The transfer consumes the source on success and
    /// cannot be rolled back. Reacquire rows and nested tables after success.
    ///
    /// Reads and subsequent writes use the replacement root immediately.
    /// A missing disk donor fails without overwriting the destination.
    /// An internal transfer returns WouldBlock if another session has read
    /// either table. A file path requires a single local session.
    pub fn restore_table_from_the_other_file_net8(
        &mut self,
        name: Option<&str>,
        source: Option<&str>,
        source_table_belongs_to_engine: bool,
    ) -> Result<()> {
        use crate::utils::FieldError;
        self.require_owner()?;
        self.ensure_active()?;
        let name = name.ok_or(FieldError::ArgumentNull)?;
        self.ready_for_restore(name)?;
        let from = source.ok_or(FieldError::ArgumentNull)?;
        let source = if source_table_belongs_to_engine {
            TableSource::Table(from)
        } else {
            if from.is_empty() {
                return Err(FieldError::ArgumentNull.into());
            }
            TableSource::File(std::path::Path::new(from))
        };
        self.restore_ready(name, source)
    }

    /// Reproduce the .NET storage-only replacement on disposable copies.
    ///
    /// **Can destroy data.** A missing internal source creates an empty
    /// table and replaces the destination. A subsequent write can lose
    /// donor rows or leave an inconsistent count until the table is rebuilt.
    /// With uncommitted changes the CLR may also publish stale node links
    /// on commit, or disable the engine after disposing a modified donor.
    /// Use [Self::dispose_net8] to observe an error while closing it.
    /// The replacement consumes the source even on rollback. Reopening the
    /// engine before writing discards the obsolete write root.
    /// Prefer [Self::restore_table_from_the_other_file_net8] for normal use.
    pub fn restore_table_from_the_other_file_replay_net8(
        &mut self,
        name: Option<&str>,
        source: Option<&str>,
        source_table_belongs_to_engine: bool,
    ) -> Result<()> {
        use crate::utils::FieldError;
        self.require_owner()?;
        self.ensure_active()?;
        let name = name.ok_or(FieldError::ArgumentNull)?;
        check(self.pending.is_empty(), "finish writes before replacement")?;
        let (mode, count) = {
            let mut state = self.reserve_write(name)?;
            let table = state.table(name, true)?;
            let count = table
                .tree
                .as_ref()
                .and_then(|tree| tree.replaced_write_count());
            (
                state.table_mode(name)?,
                count.unwrap_or_else(|| table.count()),
            )
        };
        let source = if source_table_belongs_to_engine {
            let other = source.ok_or(FieldError::ArgumentNull)?;
            valid(other)?;
            let mut state = self.reserve_write(other)?;
            drop(state.table(other, true)?);
            mode.require_restore_disk()?;
            TableSource::Table(other)
        } else {
            mode.require_restore_disk()?;
            let path = source
                .filter(|s| !s.is_empty())
                .ok_or(FieldError::ArgumentNull)?;
            TableSource::File(std::path::Path::new(path))
        };
        if !self.writes.is_empty() {
            return self.replace_with_writes(name, source, count);
        }
        let root = ReplacementRoot::Previous;
        self.engine
            .lock()?
            .replace_physical(name, source, root, || {})?;
        self.restored_counts
            .entry(name.to_owned())
            .or_insert(replaced::RestoredCount::Previous(count));
        Ok(())
    }
    fn unregister_drafts(&self) {
        if !self.writes.is_empty() {
            let mut registry = self.engine.drafts();
            for name in self.writes.keys() {
                registry.remove(name);
            }
        }
    }
    pub fn rollback(&mut self) {
        self.pending.clear();
        self.discard_writes(false);
    }
    fn discard_writes(&mut self, net8: bool) {
        self.bm25 = None;
        self.text_blocks.clear();
        self.text_update_incomplete = false;
        self.disposed_dirty_donor = None;
        self.unregister_drafts();
        self.discard_text_edits(net8);
        self.net8_vectors.rollback(net8, &mut self.vector_rng);
        for draft in self.writes.values() {
            let table = draft.snapshot();
            if net8 && let Some(tree) = &table.tree {
                tree.rollback_path_net8();
            }
            table.discard_memory_tail();
        }
        self.writes.clear();
    }
    /// Like the CLR Rollback operation, validate the transaction's owner.
    /// The unconditional Rust rollback and Drop always discard local work.
    /// With explicit vector or text cache replay a later commit can
    /// publish inconsistent index data from a cancelled operation.
    pub fn rollback_net8(&mut self) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.check_disposed_donor(false)?;
        self.pending.clear();
        self.discard_writes(true);
        Ok(())
    }
    pub fn commit(&mut self) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.flush(None)?;
        self.commit_flushed()
    }
    fn commit_flushed(&mut self) -> Result<()> {
        self.ensure_text_update_complete()?;
        self.net8_vectors.ensure_usable()?;
        self.check_disposed_donor(true)?;
        let mut bm25_tasks = Vec::new();
        if let Some(pending) = self.bm25.take()
            && let Err(error) = crate::text_bm25::prepare(self, *pending, &mut bm25_tasks)
        {
            self.rollback();
            return Err(error);
        }
        if let Err(error) = self
            .flush_retained_graphs()
            .and_then(|()| self.flush_net8_graphs())
        {
            self.rollback();
            return Err(error);
        }
        // A failed WABI pass can already have consumed pending markers.
        // Only an explicit rollback may make this transaction reusable.
        self.text_update_incomplete = !self.pending_text.is_empty();
        let tasks = self.apply_pending_text()?;
        if bm25_tasks.iter().any(|name| tasks.contains_key(name)) {
            self.rollback();
            return Err(crate::invalid("WABI and BM25 require separate tables"));
        }
        self.text_update_incomplete = false;
        let state = self.engine.lock()?;
        self.unregister_drafts();
        let drafts = std::mem::take(&mut self.writes)
            .into_iter()
            .map(|(name, draft)| (name, draft.for_commit()))
            .collect();
        if let Err(error) = self.engine.publish(state, drafts, &tasks, bm25_tasks) {
            self.rollback();
            return Err(error);
        }
        self.net8_vectors.flush();
        self.text_blocks.clear();
        Ok(())
    }
    pub(crate) fn read(&self, name: &str) -> Result<Arc<Table>> {
        self.read_table_source(name).map(|(table, _)| table)
    }
    fn read_table_source(&self, name: &str) -> Result<(Arc<Table>, bool)> {
        self.ensure_active()?;
        if !self.is_owner() {
            return self.scoped_table(name);
        }
        if let Some(t) = self.writes.get(name) {
            return Ok((t.snapshot(), true));
        }
        Ok((self.table_reads.read(self.engine, name)?, false))
    }
    pub(crate) fn scoped_read(&self, name: &str) -> Result<Arc<Table>> {
        self.scoped_table(name).map(|(table, _)| table)
    }
    // A selected draft has no committed address space of its own. Its rows
    // must keep the actual draft, even if the writer subsequently rolls back.
    fn scoped_table(&self, name: &str) -> Result<(Arc<Table>, bool)> {
        self.ensure_active()?;
        let mut state = self.engine.readable(name)?;
        let foreign = !self.is_owner();
        if foreign {
            // The CLR read path consults the registry even when it skips
            // the thread check. A foreign read never adopts a peer's locks.
            let known = if self.managed_thread_id != self.creator {
                state
                    .active
                    .get(&self.managed_thread_id)
                    .is_some_and(|session| {
                        self.managed_thread_id_net8 == self.creator_number
                            || session.managed_id == self.managed_thread_id_net8
                    })
            } else {
                state
                    .active
                    .values()
                    .any(|session| session.managed_id == self.managed_thread_id_net8)
            };
            crate::exceptions::DBreezeErrorCode::TransactionMissing.require(known)?;
        }
        if (foreign || self.read_visibility_scope_modifier_generate_new_table_for_read)
            && self.read_visibility_scope_modifier_dirty_read
        {
            let draft = self
                .engine
                .drafts()
                .get(name)
                .and_then(std::sync::Weak::upgrade);
            if let Some(draft) = draft {
                state.register_use(name, false);
                drop(state);
                return Ok((draft.snapshot(), true));
            }
        }
        Ok((state.table(name, false)?, false))
    }
    fn draft(&mut self, name: &str) -> Result<&Draft> {
        self.require_owner()?;
        if !self.writes.contains_key(name) {
            let result = self.reserve_write(name)?.table(name, true);
            let mut t = match result {
                Ok(t) => t,
                Err(e) => {
                    self.terminate();
                    return Err(e);
                }
            };
            crate::disk_trie::Tree::begin_write(&mut t)?;
            if t.overwrite_disabled(&[]) {
                Arc::make_mut(&mut t).append_only = true;
            }
            self.attach_draft(name, t, false);
            self.restored_counts.remove(name);
        }
        Ok(self.writes.get(name).unwrap())
    }
    fn attach_draft(&mut self, name: &str, table: Arc<Table>, modified: bool) {
        let draft = Arc::new(Draft(std::sync::Mutex::new(DraftState { table, modified })));
        self.engine
            .drafts()
            .insert(name.to_owned(), Arc::downgrade(&draft));
        self.writes.insert(name.to_owned(), draft);
    }
    pub(crate) fn write(&mut self, name: &str) -> Result<Edit<'_>> {
        Ok(self.draft(name)?.edit())
    }
    fn discard_draft(&mut self, name: &str) {
        if let Some(draft) = self.writes.remove(name) {
            self.engine.drafts().remove(name);
            draft.snapshot().discard_memory_tail();
        }
    }
    // Null write keys must fail before reserving or registering a table.
    // Other conversions happen after opening the writer. Argument errors
    // preserve every prior edit, including nested roots in this draft.
    // Open the draft here, but let each operation validate its arguments
    // in the reference order before marking the table modified.
    fn mutate_row<D, T>(
        &mut self,
        name: &str,
        key: impl Key,
        convert: impl FnOnce() -> Result<D>,
        apply: impl FnOnce(&Draft, Cow<'_, [u8]>, D) -> Result<T>,
    ) -> Result<T> {
        if key.is_null_key() {
            self.require_owner()?;
            return Err(crate::exceptions::DBreezeException::from_code(
                crate::exceptions::DBreezeErrorCode::NullKey,
            )?
            .into());
        }
        let draft = self.draft(name)?;
        let mut scratch = [0; 16];
        let key = match key.borrowed_bytes(&mut scratch) {
            Some(bytes) => Cow::Borrowed(bytes),
            None => Cow::Owned(write_key(&key)?),
        };
        let data = convert()?;
        apply(draft, key, data)
    }
    pub fn insert(
        &mut self,
        name: &str,
        key: impl Key,
        value: impl Encode,
    ) -> Result<InsertResult> {
        self.insert_or_skip(name, key, value, false)
    }
    pub fn insert_or_skip(
        &mut self,
        name: &str,
        key: impl Key,
        value: impl Encode,
        dont_update: bool,
    ) -> Result<InsertResult> {
        let scratch = &mut [0; 16];
        let value = &value;
        self.mutate_row(
            name,
            key,
            move || match value.borrowed_bytes(scratch) {
                Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
                None => value.encode_value().map(|bytes| bytes.map(Cow::Owned)),
            },
            |draft, k, v| {
                check_parent_key(&k)?;
                let mut t = draft.edit();
                if dont_update && let Some(r) = t.lookup_for_write(&k)? {
                    t.unchanged();
                    return Ok(InsertResult {
                        pointer: r.ptr.to_be_bytes(),
                        was_updated: true,
                    });
                }
                let (r, was_updated) = t.replace_value(k, v.as_deref())?;
                Ok(InsertResult {
                    pointer: r.ptr.to_be_bytes(),
                    was_updated,
                })
            },
        )
    }
    pub fn insert_null(&mut self, name: &str, key: impl Key) -> Result<Pointer> {
        self.mutate_row(
            name,
            key,
            || Ok(()),
            |draft, k, ()| {
                check_parent_key(&k)?;
                Ok(draft.edit().replace_value(k, None)?.0.ptr.to_be_bytes())
            },
        )
    }
    /// A rejected argument preserves earlier writes in this transaction.
    /// With overwrites disabled, the previous record remains readable at
    /// its address even when the patch fits the existing reservation.
    pub fn insert_part(
        &mut self,
        name: &str,
        key: impl Key,
        value: impl Encode,
        start: u32,
    ) -> Result<InsertResult> {
        self.mutate_row(
            name,
            key,
            || value.encode_value(),
            |draft, k, v| {
                let (bytes, end) = partial_value(&k, v, start)?;
                let mut t = draft.edit();
                let previous = t.lookup_for_write(&k)?;
                if !t.append_only
                    && let Some(r) = previous
                    && t.patch_part(r, start, &bytes)?
                {
                    return Ok(InsertResult {
                        pointer: r.ptr.to_be_bytes(),
                        was_updated: true,
                    });
                }
                let mut v = previous
                    .map(|r| t.value(r))
                    .transpose()?
                    .flatten()
                    .unwrap_or_default();
                v.resize(end.max(v.len()), 0);
                v[start as usize..end].copy_from_slice(&bytes);
                let reusable = if t.append_only { None } else { previous };
                let (r, was_updated) = t.upsert_record(k.into_owned(), Some(&v), reusable)?;
                Ok(InsertResult {
                    pointer: r.ptr.to_be_bytes(),
                    was_updated,
                })
            },
        )
    }
    pub fn remove_key(&mut self, name: &str, key: impl Key) -> Result<bool> {
        let draft = self.draft(name)?;
        let mut scratch = [0; 16];
        let k = match key.borrowed_bytes(&mut scratch) {
            Some(bytes) => Cow::Borrowed(bytes),
            None => match key.encode_optional_key()? {
                Some(bytes) => Cow::Owned(bytes),
                None => return Ok(false),
            },
        };
        check_parent_key(&k)?;
        let mut edit = draft.edit();
        let removed = edit.remove(&k)?;
        if !removed {
            edit.unchanged();
        }
        Ok(removed)
    }
    pub fn remove_returning(
        &mut self,
        name: &str,
        key: impl Key,
    ) -> Result<Option<Option<Vec<u8>>>> {
        let draft = self.draft(name)?;
        let Some(k) = key.encode_optional_key()? else {
            return Ok(None);
        };
        check_parent_key(&k)?;
        let mut t = draft.edit();
        let old = t.lookup(&k)?.map(|r| t.value(r)).transpose()?;
        if !t.remove(&k)? {
            t.unchanged();
        }
        Ok(old)
    }
    /// With file recreation, clearing is immediate even on rollback.
    /// Subsequent scoped reads see the empty table until commit.
    /// Use false for a transactional clear.
    pub fn remove_all_keys_net8(
        &mut self,
        name: Option<&str>,
        with_file_recreation: bool,
    ) -> Result<()> {
        self.require_owner()?;
        let name = name.ok_or(crate::utils::FieldError::ArgumentNull)?;
        if with_file_recreation {
            self.remove_all_keys_with_recreation(name)
        } else {
            self.remove_all_keys(name)
        }
    }
    /// Logical clear. Rolling back restores the previous rows.
    pub fn remove_all_keys(&mut self, name: &str) -> Result<()> {
        self.require_bm25_idle(name)?;
        self.require_text_idle(name)?;
        self.draft(name)?;
        // A competing writer could have enqueued work while we waited.
        self.engine.lock()?.require_index_idle(name)?;
        self.write(name)?.clear();
        self.pending_text.remove(name);
        self.discard_cleared_graph(name);
        Ok(())
    }
    /// Implements RemoveAllKeys(name, true). This immediately discards
    /// records, nested roots, blocks and old addresses, even on rollback.
    /// A concurrent reader of this table prevents recreation.
    pub fn remove_all_keys_with_recreation(&mut self, name: &str) -> Result<()> {
        use crate::exceptions::{DBreezeErrorCode as Code, DBreezeException};
        self.require_bm25_idle(name)?;
        self.require_text_idle(name)?;
        let mut state = self.reserve_write(name)?;
        state.require_index_idle(name)?;
        drop(state.table(name, true)?);
        if state.active.iter().any(|(owner, session)| {
            *owner != std::thread::current().id() && session.tables.contains_key(name)
        }) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "table is in use",
            ));
        }
        self.discard_draft(name);
        let mut table = match state.recreate_table(name) {
            Ok(table) => table,
            Err(e) => {
                return Err(std::io::Error::new(
                    e.kind(),
                    DBreezeException::throw(Code::RecreateTable, name, Some(Box::new(e)))?,
                ));
            }
        };
        self.restored_counts.remove(name);
        // Recreate immediately exposes an uninitialized empty file. Even
        // with no further inserts, Commit must publish a valid empty root
        // so the file can subsequently replace another named table.
        if table.overwrite_disabled(&[]) {
            Arc::make_mut(&mut table).append_only = true;
        }
        self.attach_draft(name, table, true);
        drop(state);
        self.pending_text.remove(name);
        self.discard_cleared_graph(name);
        Ok(())
    }
    pub fn change_key<K: Key>(&mut self, name: &str, old: K, new: K) -> Result<Option<Pointer>> {
        self.rename(name, old, new)
    }
    /// Both keys must be non-null. A missing source returns None.
    pub fn change_key_net8<K: Key>(
        &mut self,
        name: &str,
        old: K,
        new: K,
    ) -> Result<Option<Pointer>> {
        self.rename(name, old, new)
    }
    fn rename<K: Key>(&mut self, name: &str, old: K, new: K) -> Result<Option<Pointer>> {
        if new.is_null_key() {
            self.require_owner()?;
            return Err(crate::exceptions::DBreezeException::from_code(
                crate::exceptions::DBreezeErrorCode::NullKey,
            )?
            .into());
        }
        self.mutate_row(
            name,
            old,
            || write_key(new),
            |draft, k, new| {
                let t = draft.edit();
                let Some(rec) = t.lookup(&k)? else {
                    t.unchanged();
                    return Ok(None);
                };
                // A missing source wins over an oversized destination.
                let (mut t, ()) = t.validated(|_| check_parent_key(&new))?;
                let bytes = t.value(rec)?;
                // The reference removes first. A self-rename gets a fresh
                // address. Allocate before redirecting the existing entry.
                if k == new {
                    let (next, _) = t.upsert_record(k.into_owned(), bytes.as_deref(), None)?;
                    return Ok(Some(next.ptr.to_be_bytes()));
                }
                let restrictions = t.child_update(&[], Some(&k), Some(&new));
                let prev = t.lookup_for_write(&new)?;
                let has_slots = [Some(rec), prev]
                    .iter()
                    .flatten()
                    .any(|r| r.size.is_some_and(|s| s >= 64));
                let moved = has_slots.then(|| new.clone());
                let reusable = prev.filter(|_| !t.append_only);
                let ptr = t.upsert_record(new, bytes.as_deref(), reusable)?.0.ptr;
                t.unlink_record(&k)?;
                restrictions.apply(&mut t);
                if let Some(dest) = moved {
                    t.rename_slots(&[], k.into_owned(), dest);
                }
                Ok(Some(ptr.to_be_bytes()))
            },
        )
    }
    pub fn count(&self, name: &str) -> Result<u64> {
        let current = self.read(name)?;
        if matches!(
            self.restored_counts.get(name),
            Some(replaced::RestoredCount::Pending)
        ) && let Some(tree) = &current.tree
            && tree.crosses_replacement_end(current.base)?
            && let Some(draft) = self.writes.get(name)
        {
            // Count flushes the CLR generation map. A write crossing the
            // new EOF rolls the destination back to the donor's root.
            let donor = self.engine.read_table(name)?;
            draft.edit().state.table = donor;
            return Err(std::io::Error::other(
                "FSR.WriteByOffset: offset < _fsData.Length && offset + data.Length > _fsData.Length",
            ));
        }
        Ok(self
            .restored_count(name, &current)?
            .unwrap_or_else(|| current.count()))
    }
    fn restored_count(&self, name: &str, current: &Table) -> Result<Option<u64>> {
        if let Some(count) = self.restored_counts.get(name) {
            return Ok(Some(match count {
                replaced::RestoredCount::Previous(count) => *count,
                replaced::RestoredCount::Pending => current.count(),
            }));
        }
        if let Some(count) = current
            .tree
            .as_ref()
            .and_then(|tree| tree.replaced_write_count())
            && self.is_owner()
            && self.engine.lock()?.uses_write_root(name)
        {
            return Ok(Some(count));
        }
        Ok(None)
    }
    /// Traverse and validate the primary index, including its record count.
    /// Values and structures inside payloads are not interpreted.
    pub fn verify_table(&self, name: &str) -> Result<u64> {
        let mut count = 0;
        for row in self.select_forward::<Vec<u8>, Vec<u8>>(name)? {
            row?;
            count += 1;
        }
        Ok(count)
    }
    /// Read your own draft or a live committed row. A committed point lookup
    /// keeps the record address without retaining the old table version.
    /// Use [Self::select_snapshot] when the selection must survive a commit.
    pub fn select<K: Key, V: Decode>(&self, name: &str, key: K) -> Result<Row<'_, K, V>> {
        let (table, draft) = self.read_table_source(name)?;
        self.check_point_table(name, &table)?;
        self.point_row(name, key, table, draft)
    }
    /// Select and pin the same version in a single lookup, including this
    /// transaction's own changes. No other publication can intervene between
    /// finding the record and retaining its version.
    pub fn select_snapshot<K: Key, V: Decode>(&self, name: &str, key: K) -> Result<Row<'_, K, V>> {
        Row::select(
            self.point_table(name)?,
            key,
            ReadPolicy::Strict,
            Some(&self.table_reads.point),
        )?
        .pin_snapshot()
        .load_if(!self.values_lazy_loading_is_on)
    }
    fn point_row<K: Key, V: Decode>(
        &self,
        name: &str,
        key: K,
        table: Arc<Table>,
        draft: bool,
    ) -> Result<Row<'_, K, V>> {
        let mut row = Row::select(
            table,
            key,
            ReadPolicy::Strict,
            Some(&self.table_reads.point),
        )?
        .load_if(!self.values_lazy_loading_is_on)?;
        if !draft
            && let Some(source) = &mut row.source
            && let RowTable::Held(t) = &source.table
        {
            source.table = RowTable::Live(self.table_reads.point_view(self.engine, name, t));
        }
        Ok(row)
    }
    fn point_table(&self, name: &str) -> Result<Arc<Table>> {
        let t = self.read(name)?;
        self.check_point_table(name, &t)?;
        Ok(t)
    }
    fn check_point_table(&self, name: &str, t: &Table) -> Result<()> {
        if self.restored_count(name, t)?.is_some() {
            return Err(crate::exceptions::DBreezeErrorCode::StaleTableLinks
                .wrap(std::io::ErrorKind::InvalidData.into()));
        }
        Ok(())
    }
    pub fn select_direct<K: Decode, V: Decode>(
        &self,
        name: &str,
        ptr: Pointer,
    ) -> Result<Row<'_, K, V>> {
        direct::read(self.read(name)?, ptr, RecordAccess::Direct, true, false)
    }
    /// Read a DBreeze 1.144 link. Invalid root offsets and out-of-range
    /// integers return None. The main table always loads the full value.
    pub fn select_direct_net8<K: Decode, V: Decode>(
        &self,
        name: &str,
        link: Option<&[u8]>,
    ) -> Result<Option<Net8DirectSelection<'_, K, V>>> {
        let table = self.read(name)?;
        if table.is_absent() {
            return Ok(None);
        }
        direct::link(link, |ptr| {
            direct::read(table, ptr, RecordAccess::Net8Link, true, false)
        })
    }
    /// Replay 1.143 link folding and short reads on disposable fixtures.
    /// Never use the returned bytes to repair or update a database.
    pub fn select_direct_replay_net8<K: Decode, V: Decode>(
        &self,
        name: &str,
        link: Option<&[u8]>,
    ) -> Result<Option<Net8DirectSelection<'_, K, V>>> {
        let table = self.read(name)?;
        if table.is_absent() {
            return Ok(None);
        }
        replay_direct_link(
            link,
            || {
                if self.writes.contains_key(name) {
                    let committed = self.engine.read_table(name)?;
                    direct_zero_net8(&committed, table.end())
                } else {
                    direct_zero_net8(&table, table.end())
                }
            },
            |ptr| {
                // Only a truncated noncanonical link needs the CLR root
                // selection. Keep the hot path free of another engine lock.
                let write_root = || {
                    if !self.is_owner() {
                        return Ok(self.read_visibility_scope_modifier_dirty_read);
                    }
                    Ok(self.writes.contains_key(name) || self.engine.lock()?.uses_write_root(name))
                };
                direct::select(table.clone(), ptr, direct::Mode::Main(&write_root), true)?
                    .load_if(!self.values_lazy_loading_is_on)
            },
        )
    }
    pub fn min<K: Decode, V: Decode>(&self, name: &str) -> Result<Option<Row<'_, K, V>>> {
        // Min and Max in DBreeze.Net8 return the value observed on lookup.
        self.scan(name, Scan::default().pin_snapshot())?.extreme()
    }
    pub fn max<K: Decode, V: Decode>(&self, name: &str) -> Result<Option<Row<'_, K, V>>> {
        self.scan(name, Scan::default().backward().pin_snapshot())?
            .extreme()
    }
    /// Unpinned scans open the table on first advance, like .NET MoveNext.
    /// Use Scan::pin_snapshot to capture it immediately.
    pub fn scan<K: Decode, V: Decode>(&self, name: &str, scan: Scan) -> Result<Rows<'_, K, V>> {
        self.scan_source(name, scan)
    }
    fn scan_source<K: Decode, V: Decode>(
        &self,
        name: impl AsRef<str> + Into<Arc<str>>,
        mut scan: Scan,
    ) -> Result<Rows<'_, K, V>> {
        scan.prefetch |= !self.values_lazy_loading_is_on;
        if scan.pinned {
            Ok(Rows::new(self.scan_table(name.as_ref(), &scan)?, scan))
        } else {
            self.ensure_active()?;
            Ok(Rows::with_source(RowSource::Primary(
                self,
                name.into(),
                scan,
            )))
        }
    }
    fn scan_table(&self, name: &str, scan: &Scan) -> Result<Arc<Table>> {
        if scan.scoped {
            self.scoped_read(name)
        } else if scan.committed {
            self.ensure_active()?;
            self.engine.read_table(name)
        } else {
            self.read(name)
        }
    }
    pub fn select_forward<K: Decode, V: Decode>(&self, name: &str) -> Result<Rows<'_, K, V>> {
        self.scan(name, Scan::default())
    }
    pub fn select_backward<K: Decode, V: Decode>(&self, name: &str) -> Result<Rows<'_, K, V>> {
        self.scan(name, Scan::default().backward())
    }
    pub fn insert_data_block(&mut self, name: &str, data: impl Encode) -> Result<BlockAddress> {
        self.put_block(name, None, data.encode_value()?.as_deref())
    }
    pub fn insert_nullable_data_block(
        &mut self,
        name: &str,
        initial: Option<BlockAddress>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        self.put_block(name, initial, data)
    }
    fn put_block(
        &mut self,
        name: &str,
        initial: Option<BlockAddress>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        let address = initial.unwrap_or_default();
        let (mut t, reservation) = self
            .write(name)?
            .validated(|t| t.block_reservation(&address))?;
        let append = t.append_only;
        write_reserved_block(&mut t, address, reservation, data, append)
    }
    pub fn technical_set_table_overwrite_is_not_allowed(&mut self, name: &str) -> Result<()> {
        self.ensure_active()?;
        valid(name)?;
        let mut t = self.write(name)?;
        t.disallow_overwrite(&[]);
        t.append_only = true;
        t.unchanged();
        Ok(())
    }
    pub fn update_data_block(
        &mut self,
        name: &str,
        address: BlockAddress,
        data: impl Encode,
    ) -> Result<BlockAddress> {
        self.put_block(name, Some(address), data.encode_value()?.as_deref())
    }
    pub fn select_data_block(&self, name: &str, ptr: BlockAddress) -> Result<Vec<u8>> {
        self.read(name)?.block(&ptr)
    }
    pub fn select_nullable_data_block(
        &self,
        name: &str,
        ptr: BlockAddress,
    ) -> Result<Option<Vec<u8>>> {
        self.read(name)?.nullable_block(&ptr)
    }
    pub fn insert_data_block_with_fixed_address(
        &mut self,
        name: &str,
        initial: Option<BlockAddress>,
        data: impl Encode,
    ) -> Result<BlockAddress> {
        let b = data.encode_value()?;
        write_fixed(self.write(name)?, initial, b.as_deref())
    }
    pub fn insert_nullable_data_block_with_fixed_address(
        &mut self,
        name: &str,
        initial: Option<BlockAddress>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        write_fixed(self.write(name)?, initial, data)
    }
    pub fn select_data_block_with_fixed_address<V: Decode>(
        &self,
        name: &str,
        addr: BlockAddress,
    ) -> Result<V> {
        V::decode(&self.read(name)?.fixed(&addr)?)
    }
    pub fn select_nullable_data_block_with_fixed_address<V: Decode>(
        &self,
        name: &str,
        addr: BlockAddress,
    ) -> Result<Option<V>> {
        self.read(name)?
            .nullable_fixed(&addr)?
            .as_deref()
            .map(V::decode)
            .transpose()
    }
    /// Validate the complete slot and encoded key before reserving a writer.
    pub fn insert_table_net8(
        &mut self,
        name: &str,
        key: impl Key,
        slot: u32,
    ) -> Result<NestedTable<'_>> {
        self.insert_table(name, key, slot)
    }
    /// Historical 1.143 only. A null key resets the main draft and a large
    /// slot may alias another root. Use only on disposable databases.
    pub fn insert_table_replay_net8(
        &mut self,
        name: &str,
        key: impl Key,
        slot: u32,
    ) -> Result<NestedTable<'_>> {
        if key.is_null_key() {
            self.draft(name)?;
            self.discard_draft(name);
            return Err(crate::utils::FieldError::NullReference.into());
        }
        self.insert_table(name, key, slot % (1 << 26))
    }
    /// As in 1.144, an unrepresentable slot is absent.
    pub fn select_table_net8(
        &self,
        name: &str,
        key: impl Key,
        slot: u32,
    ) -> Result<NestedRead<'_>> {
        self.select_table(name, key, slot)
    }
    pub fn select_table(&self, name: &str, key: impl Key, slot: u32) -> Result<NestedRead<'_>> {
        if nested_offset(slot).is_none() {
            self.ensure_active()?;
            return Ok(NestedRead::absent(Arc::new(Table::absent()), true));
        }
        let t = self.read(name)?;
        // GetReadTableFromBuffer returns before key conversion on a missing
        // main table. That empty CLR handle keeps its default lazy setting.
        if t.is_absent() {
            return Ok(NestedRead::absent(t, true));
        }
        let Some(k) = key.encode_optional_key()? else {
            return Ok(NestedRead::absent(t, self.values_lazy_loading_is_on));
        };
        self.select_table_from(name, t, k, slot)
    }
    pub fn insert_table(
        &mut self,
        name: &str,
        key: impl Key,
        slot: u32,
    ) -> Result<NestedTable<'_>> {
        self.require_owner()?;
        self.ensure_active()?;
        nested_write_offset(slot)?;
        let k = nested_write_key(key)?;
        let lazy = self.values_lazy_loading_is_on;
        let engine = self.engine;
        let draft = self.draft(name)?;
        let committed = engine.read_table(name)?;
        let mut nested = NestedTable::open(draft, k, slot, committed)?;
        nested.values_lazy_loading_is_on = lazy;
        Ok(nested)
    }
    fn select_table_from(
        &self,
        name: &str,
        t: Arc<Table>,
        k: Vec<u8>,
        slot: u32,
    ) -> Result<NestedRead<'_>> {
        let hit = self
            .nested_reads
            .borrow()
            .iter()
            .find(|c| c.slot == slot && c.key == k && c.incarnation == t.incarnation)
            .map(|c| {
                (
                    c.table.as_ptr() == Arc::as_ptr(&t),
                    c.root.clone(),
                    c.cache.clone(),
                )
            });
        let (root, points) = match hit {
            Some((true, root, cache)) => (root, cache),
            prior => {
                let root = nested(&t, &k, slot)?;
                let points = prior.map(|(_, _, p)| p).unwrap_or_default();
                let mut cache = self.nested_reads.borrow_mut();
                cache.retain(|c| !(c.slot == slot && c.key == k && c.incarnation == t.incarnation));
                if cache.len() >= 8 {
                    cache.remove(0);
                }
                cache.push(NestedCache {
                    table: Arc::downgrade(&t),
                    incarnation: t.incarnation,
                    key: k.clone(),
                    slot,
                    root: root.clone(),
                    cache: points.clone(),
                });
                (root, points)
            }
        };
        let baseline = if self.writes.contains_key(name) {
            Some(self.engine.read_table(name)?)
        } else {
            None
        };
        let mut view = NestedRead::by_key(t, root, k, slot, baseline)?;
        view.cache = points;
        view.values_lazy_loading_is_on = self.values_lazy_loading_is_on;
        Ok(view)
    }
    pub fn select_table_committed(
        &self,
        name: &str,
        key: impl Key,
        slot: u32,
    ) -> Result<NestedRead<'_>> {
        self.ensure_active()?;
        if nested_offset(slot).is_none() {
            return Ok(NestedRead::absent(Arc::new(Table::absent()), true));
        }
        let table = self.engine.read_table(name)?;
        if table.is_absent() {
            return Ok(NestedRead::absent(table, true));
        }
        let Some(key) = key.encode_optional_key()? else {
            return Ok(NestedRead::absent(table, self.values_lazy_loading_is_on));
        };
        let root = nested(&table, &key, slot)?;
        let mut nested = NestedRead::by_key(table, root, key, slot, None)?;
        nested.values_lazy_loading_is_on = self.values_lazy_loading_is_on;
        Ok(nested)
    }
}
pub(crate) fn write_fixed(
    edit: Edit<'_>,
    initial: Option<BlockAddress>,
    b: Option<&[u8]>,
) -> Result<BlockAddress> {
    let addr = initial.unwrap_or_default();
    let (mut t, target) = edit.validated(|t| {
        let Some(link) = block_descriptor(&addr, 5)? else {
            return Ok(None);
        };
        if link.length != Some(16) {
            return Err(crate::utils::FieldError::Argument.into());
        }
        let off = link.offset;
        // A fixed address names the 16-byte link. Only the payload is
        // subject to the append-only policy, including when it becomes null.
        let previous = BlockAddress::decode(&t.read(off, 16)?)?;
        let (data, capacity) = t.block_reservation(&previous)?;
        check(
            data + capacity <= off || off + 16 <= data,
            "fixed link overlaps payload",
        )?;
        Ok(Some((off, previous, (data, capacity))))
    })?;
    if let Some((off, previous, reservation)) = target {
        let append = t.append_only;
        let next = write_reserved_block(&mut t, previous, reservation, b, append)?;
        t.patch(off, next.to_vec())?;
        Ok(addr)
    } else {
        let next = write_block(&mut t, None, b, false)?;
        append_block(&mut t, &next)
    }
}
fn write_block(
    t: &mut Table,
    initial: Option<BlockAddress>,
    value: Option<&[u8]>,
    append: bool,
) -> Result<BlockAddress> {
    let address = initial.unwrap_or_default();
    let reservation = t.block_reservation(&address)?;
    write_reserved_block(t, address, reservation, value, append)
}
fn write_reserved_block(
    t: &mut Table,
    mut address: BlockAddress,
    (offset, capacity): (u64, u64),
    value: Option<&[u8]>,
    append: bool,
) -> Result<BlockAddress> {
    let Some(value) = value else {
        if append {
            address = [0; 16];
        }
        address[12..].copy_from_slice(&0x80000000u32.to_be_bytes());
        return Ok(address);
    };
    check(value.len() <= i32::MAX as usize, "data block too large")?;
    if append || capacity == 0 || value.len() as u64 > capacity {
        return append_block(t, value);
    }
    address[12..].copy_from_slice(&(value.len() as u32).to_be_bytes());
    // The logical size lives in the descriptor. An empty update keeps
    // the reserved bytes without submitting a zero-length write to storage.
    if !value.is_empty() {
        t.patch_payload(offset, value)?;
    }
    Ok(address)
}
fn append_block(t: &mut Table, data: &[u8]) -> Result<BlockAddress> {
    check(data.len() <= i32::MAX as usize, "data block too large")?;
    let mut addr = [0; 16];
    addr[..8].copy_from_slice(&t.append(data)?.to_be_bytes());
    let len = (data.len() as u32).to_be_bytes();
    addr[8..12].copy_from_slice(&len);
    addr[12..].copy_from_slice(&len);
    Ok(addr)
}

fn short_value(bytes: Option<&[u8]>) -> Option<[u8; 16]> {
    let b = bytes.filter(|b| b.len() <= 16)?;
    let mut data = [0; 16];
    data[..b.len()].copy_from_slice(b);
    Some(data)
}
// A noncanonical direct link never has inline payload bytes. Sharing
// this space keeps ordinary scan rows as compact as a 16-byte hint.
#[derive(Clone, Copy)]
enum RowHint<'a> {
    None,
    Recent(&'a crate::disk_trie::PointReads),
    Inline([u8; 16]),
    Linked(RecordAccess),
    Direct(direct::Slice),
}
impl RowHint<'_> {
    fn access(self) -> RecordAccess {
        match self {
            Self::Linked(access) => access,
            _ => RecordAccess::Index,
        }
    }
    fn check_value(&self) -> Result<()> {
        if let Self::Direct(direct::Slice {
            error: Some(error), ..
        }) = self
        {
            return Err((*error).into());
        }
        Ok(())
    }
}
// A miss has no physical record and must not keep an old table version alive.
struct RowRecord {
    table: RowTable,
    record: Record,
}

enum RowTable {
    Held(Arc<Table>),
    Live(Arc<crate::engine::PointView>),
    PinFailed(std::io::Error),
}

impl RowTable {
    // Keep the selected Arc until the entire operation (including a block
    // or object read) is finished. Only an unchanged version can use hints.
    fn resolve(&self, pinned: bool) -> Result<(Cow<'_, Arc<Table>>, bool)> {
        match self {
            Self::Live(view) => {
                let (table, changed) = view.resolve()?;
                Ok((Cow::Owned(table), changed))
            }
            Self::Held(table) => {
                if !pinned && let Some(next) = table.successor.get() {
                    return Ok((Cow::Owned(next.latest(table.incarnation)?), true));
                }
                Ok((Cow::Borrowed(table), false))
            }
            Self::PinFailed(error) => Err(std::io::Error::new(error.kind(), error.to_string())),
        }
    }
}
pub struct Row<'a, K, V> {
    pub key: K,
    /// Set only for a row returned by a multi-table scan, as in Row.TableName.
    pub table_name: Option<Arc<str>>,
    source: Option<RowRecord>,
    cached: std::sync::OnceLock<Option<crate::liana_trie::Payload>>,
    // Keep at most 16 resident bytes here to avoid retaining a 4 KiB
    // page for every unread row.
    hint: RowHint<'a>,
    pinned: bool,
    null_key_net8: bool,
    lifetime: PhantomData<&'a V>,
}

macro_rules! stored_numeric_key {
    ($key:ty, $width:literal) => {
        impl<V: Decode> Row<'_, $key, V> {
            /// Copy this row's exact physical key without re-encoding its
            /// number. Use the copy for an update or removal when historical
            /// encodings of the same number coexist in a table.
            pub fn copy_stored_numeric_key(&self) -> Result<[u8; $width]> {
                self.with_stored_key(|key| {
                    let bytes = key.ok_or(crate::utils::FieldError::InvalidOperation)?;
                    crate::array(bytes)
                })
            }
        }
    };
}
stored_numeric_key!(f32, 4);
stored_numeric_key!(f64, 9);
stored_numeric_key!(crate::data_types::Decimal, 15);
stored_numeric_key!(crate::data_types::DecimalBits, 15);

impl<'a, K, V: Decode> Row<'a, K, V> {
    fn select(
        t: Arc<Table>,
        key: K,
        policy: ReadPolicy,
        reads: Option<&'a crate::disk_trie::PointReads>,
    ) -> Result<Self>
    where
        K: Key,
    {
        let (record, hint) = t
            .lookup_key(&key, policy, reads, |r, bytes| {
                (Some(r), short_value(bytes))
            })?
            .unwrap_or_default();
        let hint = match (hint, reads) {
            (Some(data), _) => RowHint::Inline(data),
            (_, Some(reads)) if t.disk.is_some() => RowHint::Recent(reads),
            _ => RowHint::None,
        };
        let mut row = Self::new(None, key, t, record);
        row.hint = hint;
        Ok(row)
    }
    fn new(name: Option<Arc<str>>, key: K, t: Arc<Table>, record: Option<Record>) -> Self {
        Self {
            key,
            table_name: name,
            source: record.map(|record| RowRecord {
                table: RowTable::Held(t),
                record,
            }),
            cached: Default::default(),
            hint: RowHint::None,
            pinned: false,
            null_key_net8: false,
            lifetime: PhantomData,
        }
    }
    pub fn exists(&self) -> bool {
        self.source.is_some()
    }
    pub fn link_to_value(&self) -> Option<Pointer> {
        self.source.as_ref().map(|s| s.record.ptr.to_be_bytes())
    }
    pub fn value(&self) -> Result<Option<V>> {
        self.value_bytes()?.map(V::decode).transpose()
    }
    /// CLR Row.Key is decoded from the stored bytes even for a point lookup.
    /// On a miss it returns the type's default. The public key field retains
    /// the original query key for point lookups.
    pub fn key_net8(&self) -> Result<K::Output>
    where
        K: crate::data_types::FromDbValue,
    {
        self.with_stored_key(K::from_db_value)
    }
    fn with_stored_key<T>(&self, read: impl FnOnce(Option<&[u8]>) -> Result<T>) -> Result<T> {
        if self.null_key_net8 {
            return read(None);
        }
        let Some(RowRecord { table, record }) = &self.source else {
            return read(None);
        };
        let (table, _) = table.resolve(true)?;
        if let RowHint::Direct(slice) = self.hint {
            let key =
                table.read_direct(record.ptr + u64::from(slice.start), usize::from(slice.len))?;
            return read(Some(&key));
        }
        table.with_record_data(record.ptr, self.hint.access(), |key, _, _| read(Some(key)))
    }
    /// CLR Row.Value uses the type's default on a missing or null record.
    /// This reads and caches the same payload as [Self::value].
    pub fn value_net8(&self) -> Result<V::Output>
    where
        V: crate::data_types::FromDbValue,
    {
        V::from_db_value(self.value_bytes()?)
    }
    fn load_if(self, prefetch: bool) -> Result<Self> {
        if prefetch {
            self.value_bytes()?;
        }
        Ok(self)
    }
    fn for_scan(mut self, scan: &Scan) -> Result<Self> {
        self.pinned = scan.pinned;
        self.load_if(scan.prefetch)
    }
    pub fn is_value_loaded(&self) -> bool {
        self.cached.get().is_some()
    }
    /// Retain the selected version if it is still current. If a committed
    /// point row has already been superseded, subsequent storage reads fail
    /// instead of presenting newer data as the old snapshot. Materialized
    /// bytes stay cached. Prefer [Transaction::select_snapshot] for an atomic
    /// lookup and pin. Rows from an iterator or draft already hold a version.
    pub fn pin_snapshot(mut self) -> Self {
        if let Some(source) = &mut self.source
            && let RowTable::Live(view) = &source.table
        {
            source.table = match view.resolve() {
                Ok((table, false)) => RowTable::Held(table),
                Ok((_, true)) => {
                    RowTable::PinFailed(crate::invalid("selected version is no longer current"))
                }
                Err(error) => RowTable::PinFailed(error),
            };
        }
        self.pinned = true;
        self
    }
    /// The first full read of a committed row observes the latest bytes
    /// at its original record address. Subsequent reads share those bytes.
    pub fn value_bytes(&self) -> Result<Option<&[u8]>> {
        let Some(source) = &self.source else {
            return Ok(None);
        };
        let record = source.record;
        self.hint.check_value()?;
        if let Some(value) = self.cached.get() {
            return Ok(value.as_deref());
        }
        if let RowTable::Live(view) = &source.table
            && view.current()
        {
            let preview = match self.hint {
                RowHint::Inline(bytes) => record
                    .size
                    .map(|len| crate::liana_trie::Payload::Inline(bytes, len as u8)),
                RowHint::Recent(reads) => view.recent(reads, record),
                _ => None,
            };
            if let Some(value) = preview {
                return Ok(self.cached.get_or_init(|| Some(value)).as_deref());
            }
        }
        let payload = |t: &Table, r: Record| {
            if matches!(self.hint, RowHint::Linked(_))
                && r.offset + r.size.unwrap_or_default() as u64 > t.end()
            {
                return Err(crate::utils::FieldError::InvalidOperation.into());
            }
            t.payload(r)
        };
        let (table, changed) = source.table.resolve(self.pinned)?;
        let value = if changed {
            table.with_record_data(record.ptr, self.hint.access(), |_, r, _| payload(&table, r))?
        } else if record.ptr < 64 && matches!(self.hint, RowHint::Direct(_)) {
            record
                .size
                .map(|n| {
                    table
                        .read_direct(record.offset, n)
                        .map(crate::liana_trie::Payload::Owned)
                })
                .transpose()?
        } else if let RowHint::Inline(data) = self.hint {
            record
                .size
                .map(|n| crate::liana_trie::Payload::Inline(data, n as u8))
        } else if let RowHint::Recent(reads) = self.hint
            && let Some(data) = reads.value(Arc::as_ptr(&table), table.base, record)
        {
            Some(data)
        } else {
            payload(&table, record)?
        };
        Ok(self.cached.get_or_init(|| value).as_deref())
    }
    /// Read-only Row.GetTable in DBreeze.Net8 1.144.
    pub fn get_table_net8(&self, slot: u32) -> Result<NestedRead<'a>> {
        self.get_table(slot)
    }
    pub fn get_table(&self, slot: u32) -> Result<NestedRead<'a>> {
        let Some(source) = &self.source else {
            return Ok(NestedRead::absent(Arc::new(Table::absent()), true));
        };
        let (table, changed) = source.table.resolve(self.pinned)?;
        if nested_offset(slot).is_none() {
            return Ok(NestedRead::absent(table.into_owned(), true));
        }
        let r = source.record;
        if changed {
            let (key, record) = table.record(r.ptr)?;
            // A moved parent no longer receives the updated slot header.
            // Only a primary row can be checked against the primary index.
            if table.lookup(&key)?.is_some_and(|new| new.ptr != r.ptr) {
                match &source.table {
                    // Live point handles only originate in the primary index.
                    RowTable::Live(_) => {
                        return NestedRead::relocated(table.into_owned(), None, record, slot);
                    }
                    RowTable::Held(original)
                        if original.lookup(&key)?.is_some_and(|old| old.ptr == r.ptr) =>
                    {
                        return NestedRead::relocated(table.into_owned(), Some(original), r, slot);
                    }
                    _ => {}
                }
            }
            return NestedRead::from_row(table.into_owned(), Some(record), slot, false);
        }
        NestedRead::from_row(table.into_owned(), Some(r), slot, self.pinned)
    }
    // Choose the publication once for the descriptor and every indirection.
    // A cached value fixes the descriptor bytes, not the contents of the
    // block at that address. An explicit pin fixes both.
    fn with_link<T>(
        &self,
        start: usize,
        read: impl FnOnce(&Table, &[u8]) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let Some(source) = &self.source else {
            return Ok(None);
        };
        let (table, changed) = source.table.resolve(self.pinned)?;
        let Some(bytes) = self.part_from(source.record, &table, changed, start, 16)? else {
            return Ok(None);
        };
        read(&table, &bytes)
    }
    pub fn get_data_block(&self, start: usize) -> Result<Option<Vec<u8>>> {
        self.with_link(start, |table, bytes| {
            table.nullable_block(&BlockAddress::decode(bytes)?)
        })
    }
    pub fn get_data_block_with_fixed_address<T: Decode>(&self, start: usize) -> Result<Option<T>> {
        self.with_link(start, |table, bytes| {
            table.nullable_fixed(&BlockAddress::decode(bytes)?)
        })?
        .as_deref()
        .map(T::decode)
        .transpose()
    }
    pub fn object_get<T: Decode>(&self) -> Result<Option<crate::objects::Object<T>>> {
        self.with_link(0, |table, bytes| {
            crate::objects::Object::load(table, BlockAddress::decode(bytes)?).map(Some)
        })
    }
    /// A missing row yields None. An empty field zero gives an object with
    /// entity None, as for a null reference in DBreeze.Net8.
    pub fn object_get_nullable<T: Decode>(
        &self,
    ) -> Result<Option<crate::objects::Object<Option<T>>>> {
        self.with_link(0, |table, bytes| {
            crate::objects::Object::load_nullable(table, BlockAddress::decode(bytes)?).map(Some)
        })
    }
    /// Retain the serialized object as the baseline for object_insert_net8.
    pub fn object_get_net8<T: Decode>(&self) -> Result<Option<crate::objects::Net8Object<T>>> {
        self.with_link(0, |table, bytes| {
            crate::objects::Net8Object::load(table, BlockAddress::decode(bytes)?).map(Some)
        })
    }
    /// Read the first 16 bytes as a CLR object link, then apply ConvertBack
    /// defaults to the entity. A missing or short link yields None.
    pub fn object_get_converted_net8<T: crate::data_types::FromDbValue>(
        &self,
    ) -> Result<Option<crate::objects::Net8Object<T::Output>>> {
        self.with_link(0, |table, bytes| {
            crate::objects::load_by_link::<T>(table, Some(bytes))
        })
    }
    pub fn print_out(&self, leading_text: &str) -> Result<()>
    where
        K: std::fmt::Debug,
    {
        self.print_out_net8(Some(leading_text));
        Ok(())
    }
    /// In the reference Release build, Debug.WriteLine never evaluates
    /// Row.Value. Rust diagnostics also leave deferred values untouched.
    pub fn print_out_net8(&self, leading_text: Option<&str>)
    where
        K: std::fmt::Debug,
    {
        if cfg!(debug_assertions) {
            if self.exists() {
                let bytes = self.cached.get().map(|value| value.as_deref());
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
    /// Read the suffix beginning at start without materializing the prefix.
    pub fn get_value_from(&self, start: usize) -> Result<Option<Vec<u8>>> {
        self.get_value_part(start, usize::MAX)
    }
    pub fn get_value_part(&self, start: usize, length: usize) -> Result<Option<Vec<u8>>> {
        let Some(source) = &self.source else {
            return Ok(None);
        };
        if let Some(value) = self.cached.get() {
            return Ok(Self::slice_value(value.as_deref(), start, length));
        }
        let (table, changed) = source.table.resolve(self.pinned)?;
        self.part_from(source.record, &table, changed, start, length)
    }
    fn slice_value(value: Option<&[u8]>, start: usize, length: usize) -> Option<Vec<u8>> {
        let bytes = value?;
        if bytes.is_empty() || length == 0 {
            return Some(Vec::new());
        }
        let rest = bytes.get(start..)?;
        Some(rest[..length.min(rest.len())].to_vec())
    }
    fn part_from(
        &self,
        r: Record,
        table: &Table,
        changed: bool,
        start: usize,
        length: usize,
    ) -> Result<Option<Vec<u8>>> {
        fn part(
            n: usize,
            start: usize,
            length: usize,
            read: impl FnOnce(usize) -> Result<Vec<u8>>,
        ) -> Result<Option<Vec<u8>>> {
            if n == 0 || length == 0 {
                return Ok(Some(Vec::new()));
            }
            if start > n {
                return Ok(None);
            }
            read(length.min(n - start)).map(Some)
        }
        self.hint.check_value()?;
        if let Some(value) = self.cached.get() {
            return Ok(Self::slice_value(value.as_deref(), start, length));
        }
        let read = |t: &Table, r: Record| {
            let Some(n) = r.size else {
                return Ok(None);
            };
            part(n, start, length, |count| {
                if matches!(self.hint, RowHint::Linked(_)) {
                    let available = (t.end() - r.offset) as usize;
                    return t.read(
                        r.offset + start.min(available) as u64,
                        count.min(available.saturating_sub(start)),
                    );
                }
                if r.ptr < 64 && matches!(self.hint, RowHint::Direct(_)) {
                    t.read_direct(r.offset + start as u64, count)
                } else {
                    t.read(r.offset + start as u64, count)
                }
            })
        };
        if changed {
            return table.with_record_data(r.ptr, self.hint.access(), |_, record, _| {
                read(table, record)
            });
        }
        if let RowHint::Inline(data) = &self.hint {
            return Ok(Self::slice_value(
                Some(&data[..r.size.unwrap()]),
                start,
                length,
            ));
        }
        read(table, r)
    }
}
#[derive(Clone, Debug)]
pub struct Scan {
    prefetch: bool,
    committed: bool,
    scoped: bool,
    pinned: bool,
    leading: usize,
    closest: Option<Vec<u8>>,
    low: Bound<Vec<u8>>,
    high: Bound<Vec<u8>>,
    descending: bool,
    skip: usize,
}
impl Default for Scan {
    fn default() -> Self {
        Self {
            low: Unbounded,
            prefetch: false,
            committed: false,
            scoped: false,
            pinned: false,
            leading: 0,
            closest: None,
            high: Unbounded,
            descending: false,
            skip: 0,
        }
    }
}
impl Scan {
    /// Preserve the scanned version for lazy values, including rows not
    /// yet yielded by the iterator when a subsequent write is committed.
    pub fn pin_snapshot(mut self) -> Self {
        self.pinned = true;
        self
    }
    pub fn eager(mut self) -> Self {
        self.prefetch = true;
        self
    }
    pub fn committed(mut self) -> Self {
        self.committed = true;
        self.scoped = false;
        self
    }
    /// DBreeze AsReadVisibilityScope=true, including opt-in dirty reads.
    pub fn with_read_visibility_scope(mut self) -> Self {
        self.scoped = true;
        self.committed = false;
        self
    }
    pub fn leading(mut self, n: usize) -> Self {
        self.leading = n;
        self
    }
    pub fn closest_prefix(mut self, k: impl Key) -> Result<Self> {
        self.closest = Some(k.encode_key()?);
        Ok(self)
    }
    pub fn backward(mut self) -> Self {
        self.descending = true;
        self
    }
    pub fn skip(mut self, n: usize) -> Self {
        self.skip = n;
        self
    }
    pub fn start(mut self, k: impl Key, inclusive: bool) -> Result<Self> {
        let b = k.encode_key()?;
        let bound = if inclusive { Included(b) } else { Excluded(b) };
        if self.descending {
            self.high = bound
        } else {
            self.low = bound
        }
        Ok(self)
    }
    pub fn stop(mut self, k: impl Key, inclusive: bool) -> Result<Self> {
        let b = k.encode_key()?;
        let bound = if inclusive { Included(b) } else { Excluded(b) };
        if self.descending {
            self.low = bound
        } else {
            self.high = bound
        }
        Ok(self)
    }
    pub fn prefix(mut self, k: impl Key) -> Result<Self> {
        let mut b = k.encode_key()?;
        if b.is_empty() {
            self.low = Excluded(vec![]);
            self.high = Excluded(vec![]);
            return Ok(self);
        }
        self.low = Included(b.clone());
        self.high = Unbounded;
        while let Some(x) = b.pop() {
            if x != 255 {
                b.push(x + 1);
                self.high = Excluded(b);
                break;
            }
        }
        Ok(self)
    }
    // An empty byte string is a real bound, distinct from Unbounded.
    fn index_bounds(&mut self, index: &Index) -> std::vec::IntoIter<(Vec<u8>, Record)> {
        self.leading_rows(|start, reverse| {
            let pair = if reverse {
                index.range::<[u8], _>((Unbounded, start)).next_back()
            } else {
                index.range::<[u8], _>((start, Unbounded)).next()
            };
            pair.map(|(k, r)| (k.as_slice(), r))
        })
    }

    fn leading_rows<'a>(
        &mut self,
        seek: impl Fn(Bound<&[u8]>, bool) -> Option<(&'a [u8], &'a Record)>,
    ) -> std::vec::IntoIter<(Vec<u8>, Record)> {
        let scan = self;
        if let Some(prefix) = scan.closest.take() {
            let before = seek(Excluded(&prefix), true);
            let after = seek(Included(&prefix), false);
            let common = before
                .into_iter()
                .chain(after)
                .map(|(k, _)| k.iter().zip(&prefix).take_while(|(a, b)| a == b).count())
                .max()
                .unwrap_or(0);
            *scan = std::mem::take(scan)
                .prefix(&prefix[..common])
                .expect("byte slice encoding");
        }
        let bound = if scan.descending {
            &scan.high
        } else {
            &scan.low
        };
        if let Included(b) | Excluded(b) = bound {
            let mut start = b.as_slice();
            let mut keys = Vec::new();
            for _ in 0..scan.leading {
                let Some((key, &record)) = seek(Excluded(start), !scan.descending) else {
                    break;
                };
                keys.push((key.to_vec(), record));
                start = key;
            }
            keys.reverse();
            keys.into_iter()
        } else {
            Vec::new().into_iter()
        }
    }
    pub(crate) fn index_rows(
        mut self,
        index: &Index,
    ) -> impl Iterator<Item = Result<(Vec<u8>, Record)>> + '_ {
        let leading = self.index_bounds(index);
        let mut range = (!self.empty()).then(|| index.range((self.low, self.high)));
        leading
            .chain(
                std::iter::from_fn(move || {
                    let r = range.as_mut()?;
                    if self.descending {
                        r.next_back()
                    } else {
                        r.next()
                    }
                })
                .skip(self.skip)
                .map(|(k, &r)| (k.clone(), r)),
            )
            .map(Ok)
    }
    pub(crate) fn is_committed(&self) -> bool {
        self.committed
    }
    pub(crate) fn is_eager(&self) -> bool {
        self.prefetch
    }
    fn empty(&self) -> bool {
        match (&self.low, &self.high) {
            (Unbounded, _) | (_, Unbounded) => false,
            (Included(a), Included(b)) => a > b,
            (Included(a) | Excluded(a), Included(b) | Excluded(b)) => a >= b,
        }
    }
}
/// An iterator bound to the transaction's thread. Opening an unpinned
/// table is deferred until the first call to next, including open errors.
pub struct Rows<'a, K, V> {
    source: RowSource<'a>,
    name: Option<Arc<str>>,
    lifetime: PhantomData<(K, &'a V)>,
}
enum RowSource<'a> {
    Primary(&'a Transaction<'a>, Arc<str>, Scan),
    Child(Arc<Table>, nested::Root, nested::Location, Scan),
    Active(ActiveRows),
    Failed(std::io::Error),
    End,
}
impl<'a, K, V> Rows<'a, K, V> {
    fn with_source(source: RowSource<'a>) -> Self {
        Self {
            source,
            name: None,
            lifetime: PhantomData,
        }
    }
    pub(crate) fn new(t: Arc<Table>, scan: Scan) -> Self {
        Self::with_source(RowSource::Active(ActiveRows::from_tree(t, None, scan)))
    }
}
impl<'a, K: Decode, V: Decode + 'a> Rows<'a, K, V> {
    fn extreme(mut self) -> Result<Option<Row<'a, K, V>>> {
        self.next().transpose()
    }
}
impl<'a, K: Decode, V: Decode + 'a> Iterator for Rows<'a, K, V> {
    type Item = Result<Row<'a, K, V>>;
    fn next(&mut self) -> Option<Self::Item> {
        if let RowSource::Active(rows) = &mut self.source {
            return rows.next(&self.name);
        }
        // A failed open must not be retried on a subsequent next().
        let opened = match std::mem::replace(&mut self.source, RowSource::End) {
            RowSource::Primary(tx, name, scan) => tx
                .scan_table(&name, &scan)
                .map(|table| ActiveRows::from_tree(table, None, scan)),
            RowSource::Child(table, root, location, scan) => location
                .resolve(&table, &root)
                .map(|(table, root)| ActiveRows::from_child(table, root, scan)),
            RowSource::Failed(e) => return Some(Err(e)),
            RowSource::End => return None,
            RowSource::Active(_) => unreachable!(),
        };
        let mut rows = match opened {
            Ok(rows) => rows,
            Err(e) => return Some(Err(e)),
        };
        let item = rows.next(&self.name);
        self.source = RowSource::Active(rows);
        item
    }
}
struct ActiveRows {
    disk: Option<Box<crate::disk_trie::Cursor>>,
    memory: Option<crate::liana_trie::MemoryPosition>,
    nested: Option<Arc<Index>>,
    nested_tree: Option<Arc<crate::disk_trie::Tree>>,
    init_error: Option<std::io::Error>,
    leading: std::vec::IntoIter<(Vec<u8>, Record)>,
    t: Arc<Table>,
    scan: Scan,
}
impl ActiveRows {
    fn disk_bounds(
        t: &Table,
        tree: &crate::disk_trie::Tree,
        scan: &mut Scan,
    ) -> Result<Vec<(Vec<u8>, Record)>> {
        use crate::disk_trie::Cursor;
        if let Some(prefix) = scan.closest.take() {
            let before =
                Cursor::default().next(t, tree, &Unbounded, &Excluded(prefix.clone()), true)?;
            let after =
                Cursor::default().next(t, tree, &Included(prefix.clone()), &Unbounded, false)?;
            let common = before
                .into_iter()
                .chain(after)
                .map(|(k, _)| k.iter().zip(&prefix).take_while(|(a, b)| a == b).count())
                .max()
                .unwrap_or(0);
            *scan = std::mem::take(scan).prefix(&prefix[..common])?;
        }
        let mut keys = vec![];
        if scan.leading > 0 {
            let bound = if scan.descending {
                &scan.high
            } else {
                &scan.low
            };
            if let Included(b) | Excluded(b) = bound {
                let (low, high) = if scan.descending {
                    (Excluded(b.clone()), Unbounded)
                } else {
                    (Unbounded, Excluded(b.clone()))
                };
                let mut cursor = Cursor::default();
                while keys.len() < scan.leading {
                    let Some(row) = cursor.next(t, tree, &low, &high, !scan.descending)? else {
                        break;
                    };
                    keys.push(row);
                }
                keys.reverse();
            }
        }
        Ok(keys)
    }
    fn from_child(table: Arc<Table>, root: nested::Root, scan: Scan) -> Self {
        use nested::Root;
        match root {
            Root::Physical(tree) => Self::from_tree(table, Some(tree), scan),
            Root::Local(index, _) => Self::from_index(table, Some(index), scan),
            Root::Absent => Self::from_index(table, Some(Arc::default()), Scan::default()),
        }
    }
    fn from_tree(
        t: Arc<Table>,
        nested_tree: Option<Arc<crate::disk_trie::Tree>>,
        mut scan: Scan,
    ) -> Self {
        if let Some(tree) = nested_tree.as_deref().or(t.tree.as_ref()) {
            let (leading, init_error) = match Self::disk_bounds(&t, tree, &mut scan) {
                Ok(keys) => (keys, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            return Self {
                disk: Some(Box::default()),
                memory: None,
                nested: None,
                nested_tree,
                init_error,
                leading: leading.into_iter(),
                t,
                scan,
            };
        }
        Self::from_index(t, None, scan)
    }
    fn from_index(t: Arc<Table>, nested: Option<Arc<Index>>, mut scan: Scan) -> Self {
        let leading = match (&nested, &t.rows) {
            (None, Some(rows)) => scan.leading_rows(|bound, reverse| rows.seek(bound, reverse, 0)),
            _ => scan.index_bounds(nested.as_ref().unwrap_or(&t.index)),
        };
        Self {
            disk: None,
            memory: None,
            nested,
            nested_tree: None,
            init_error: None,
            leading,
            t,
            scan,
        }
    }
    fn next<'a, K: Decode, V: Decode + 'a>(
        &mut self,
        name: &Option<Arc<str>>,
    ) -> Option<Result<Row<'a, K, V>>> {
        if let Some(e) = self.init_error.take() {
            self.disk = None;
            return Some(Err(e));
        }
        if let Some((k, r)) = self.leading.next() {
            return Some(K::decode(&k).and_then(|key| {
                Row::new(name.clone(), key, self.t.clone(), Some(r)).for_scan(&self.scan)
            }));
        }
        if self.scan.empty() {
            return None;
        }
        if self.nested.is_none()
            && let Some(tree) = self.nested_tree.as_deref().or(self.t.tree.as_ref())
        {
            let cursor = self.disk.as_mut()?;
            loop {
                let skip = self.scan.skip > 0;
                match cursor.next_with(
                    &self.t,
                    tree,
                    &self.scan.low,
                    &self.scan.high,
                    self.scan.descending,
                    |key, r, bytes| (!skip).then(|| (K::decode(key), r, short_value(bytes))),
                ) {
                    Ok(None) => {
                        self.disk = None;
                        return None;
                    }
                    Err(e) => {
                        self.disk = None;
                        return Some(Err(e));
                    }
                    Ok(Some(None)) => self.scan.skip -= 1,
                    Ok(Some(Some((key, r, hint)))) => {
                        return Some(key.and_then(|key| {
                            let mut row = Row::new(name.clone(), key, self.t.clone(), Some(r));
                            // Decode may itself have advanced the live table.
                            // For an eager row the inline bytes or page are
                            // the first read if this is still the active
                            // version or a pinned scan. Avoid initializing
                            // the same value again through the lazy path.
                            if self.scan.prefetch
                                && (self.scan.pinned || self.t.successor.get().is_none())
                                && let Some(data) = match (hint, r.size) {
                                    (Some(bytes), Some(n)) => {
                                        Some(crate::liana_trie::Payload::Inline(bytes, n as u8))
                                    }
                                    _ => cursor.payload(r),
                                }
                            {
                                row.pinned = self.scan.pinned;
                                row.cached = std::sync::OnceLock::from(Some(data));
                                return Ok(row);
                            }
                            row.hint = hint.map_or(RowHint::None, RowHint::Inline);
                            row.for_scan(&self.scan)
                        }));
                    }
                }
            }
        }
        let skip = std::mem::take(&mut self.scan.skip);
        let low = self.scan.low.as_ref().map(Vec::as_slice);
        let high = self.scan.high.as_ref().map(Vec::as_slice);
        let item = if self.nested.is_none()
            && let Some(rows) = &self.t.rows
        {
            let start = if self.scan.descending { high } else { low };
            rows.advance(&mut self.memory, start, self.scan.descending, skip)
                .filter(|(k, _)| std::ops::RangeBounds::<[u8]>::contains(&(low, high), *k))
        } else {
            let mut range = self
                .nested
                .as_ref()
                .unwrap_or(&self.t.index)
                .range::<[u8], _>((low, high));
            let pair = if self.scan.descending {
                range.nth_back(skip)
            } else {
                range.nth(skip)
            };
            pair.map(|(k, r)| (k.as_slice(), r))
        };
        let Some((k, &r)) = item else {
            self.scan.low = Excluded(vec![]);
            self.scan.high = Excluded(vec![]);
            return None;
        };
        if self.memory.is_none() {
            if self.scan.descending {
                self.scan.high = Excluded(k.to_vec())
            } else {
                self.scan.low = Excluded(k.to_vec())
            }
        }
        Some(K::decode(k).and_then(|key| {
            Row::new(name.clone(), key, self.t.clone(), Some(r)).for_scan(&self.scan)
        }))
    }
}
use crate::liana_trie::Index;
pub(crate) mod block_net8;
mod direct;
mod live_value;
pub use live_value::LiveValue;
mod merge;
pub use merge::MergeRows;
mod nested;
use nested::{NestedCache, nested};
pub use nested::{NestedRead, NestedTable, Net8NestedHandle};
mod replaced;
pub use replaced::Net8ReplacedTable;
type Mutations = BTreeMap<Vec<u8>, Option<Vec<u8>>>;

/// Keep CLR enumeration order. Distinct reference keys can encode to
/// identical bytes. Replacing a collection removes old reference keys
/// before inserting the new entries in their original order.
type CollectionItem = (Vec<u8>, Option<Vec<u8>>);
/// The input dictionary's CLR comparer. Pass entries already deduplicated
/// by that comparer. The DBreeze removal pass uses default equality in
/// both modes, including for a zero-length key at the end of the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Net8DictionaryComparer {
    #[default]
    Default,
    Custom,
}

struct CollectionBatch {
    items: Vec<CollectionItem>,
    fresh: Vec<bool>,
}
impl CollectionBatch {
    fn encode<K: Key, V: Encode>(
        values: impl IntoIterator<Item = (K, V)>,
        replace: bool,
    ) -> Result<Self> {
        let iter = values.into_iter();
        let mut items = Vec::with_capacity(iter.size_hint().0.min(4096));
        let mut fresh = Vec::new();
        for (k, v) in iter {
            if replace {
                fresh.push(!k.matches_reloaded_key())
            }
            items.push((k.encode_key()?, v.encode_value()?));
        }
        Ok(Self { items, fresh })
    }
    fn keys<K: Key>(values: impl IntoIterator<Item = K>, replace: bool) -> Result<Self> {
        Self::encode(values.into_iter().map(|k| (k, None::<Vec<u8>>)), replace)
    }
    fn retained(&self) -> std::collections::BTreeSet<&[u8]> {
        self.items
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.fresh.get(*i).copied().unwrap_or(false))
            .map(|(_, (k, _))| k.as_slice())
            .collect()
    }
}
fn net8_set<K: crate::data_types::FromDbValue>(
    rows: Rows<'_, Vec<u8>, Vec<u8>>,
) -> Result<std::collections::HashSet<K::Output>>
where
    K::Output: Eq + std::hash::Hash,
{
    rows.map(|r| {
        let row = r?;
        K::from_db_value((!row.null_key_net8).then_some(&row.key))
    })
    .collect()
}
fn net8_dictionary<K: crate::data_types::FromDbValue, V: crate::data_types::FromDbValue>(
    rows: Rows<'_, Vec<u8>, Vec<u8>>,
) -> Result<BTreeMap<K::Output, V::Output>>
where
    K::Output: Ord + Key,
{
    use crate::utils::FieldError;
    let mut result = BTreeMap::new();
    for row in rows {
        let row = row?;
        let key = K::from_db_value((!row.null_key_net8).then_some(&row.key))?;
        let value = V::from_db_value(row.value_bytes()?)?;
        // Dictionary.Add rejects both null and duplicate decoded keys.
        if key.is_null_key() {
            return Err(FieldError::ArgumentNull.into());
        }
        if result.insert(key, value).is_some() {
            return Err(FieldError::Argument.into());
        }
    }
    Ok(result)
}
enum Pending {
    Remove,
    Insert(Option<Vec<u8>>),
    Shared(crate::storage::StorageBuffer),
}
/// Transaction-bound view of the RandomKeySorter buffer. Writes are applied only
/// by flush or commit. Dropping this view keeps the buffer in the transaction.
pub struct RandomKeySorter<'tx, 'engine> {
    tx: Option<&'tx mut Transaction<'engine>>,
    detached_limit: i32,
}

impl<'tx, 'engine> RandomKeySorter<'tx, 'engine> {
    pub fn new(tx: &'tx mut Transaction<'engine>) -> Self {
        Self {
            tx: Some(tx),
            detached_limit: Self::DEFAULT_LIMIT,
        }
    }
    const DEFAULT_LIMIT: i32 = 1_000_000;
    /// Like the CLR's public parameterless constructor. Only the limit
    /// field is usable until a sorter belongs to a transaction.
    pub fn detached() -> Self {
        Self {
            tx: None,
            detached_limit: Self::DEFAULT_LIMIT,
        }
    }
    fn transaction(&mut self) -> Result<&mut Transaction<'engine>> {
        self.tx
            .as_deref_mut()
            .ok_or_else(|| crate::utils::FieldError::NullReference.into())
    }
    /// Kept for API compatibility. 1.143 does not flush automatically.
    pub fn automatic_flush_limit_quantity_per_table(&mut self) -> &mut i32 {
        match self.tx.as_deref_mut() {
            Some(tx) => &mut tx.sorter_limit,
            None => &mut self.detached_limit,
        }
    }
    pub fn insert(&mut self, table: &str, key: impl Key, value: impl Encode) -> Result<()> {
        self.transaction()?
            .insert_random_key_sorter(table, key, value)
    }
    /// The caller can change the bytes until this table is flushed.
    pub fn insert_net8(
        &mut self,
        table: Option<&str>,
        key: impl Key,
        value: Option<&crate::storage::StorageBuffer>,
    ) -> Result<()> {
        self.transaction()?
            .insert_random_key_sorter_net8(table, key, value)
    }
    pub fn remove(&mut self, table: &str, key: impl Key) -> Result<()> {
        self.transaction()?.remove_random_key_sorter(table, key)
    }
    pub fn remove_net8(&mut self, table: Option<&str>, key: impl Key) -> Result<()> {
        self.transaction()?
            .remove_random_key_sorter_net8(table, key)
    }
    pub fn flush(&mut self, table: Option<&str>) -> Result<()> {
        self.transaction()?.flush(table)
    }
    /// The single-table CLR overload rejects a null name. Use flush(None)
    /// for the parameterless overload that processes all tables.
    pub fn flush_table_net8(&mut self, table: Option<&str>) -> Result<()> {
        let tx = self.transaction()?;
        tx.require_owner()?;
        tx.flush(Some(table.ok_or(crate::utils::FieldError::ArgumentNull)?))
    }
}

/// A transaction whose public CLR sorter field has been replaced.
/// The transaction always uses its own queue. Direct calls through the
/// public field act on the assigned object, which keeps its original owner.
pub struct Net8SorterField<'engine, 'sorter, 'target> {
    local: Transaction<'engine>,
    assigned: AssignedSorter<'sorter, 'target>,
}

struct AssignedSorter<'sorter, 'target> {
    value: Option<RandomKeySorter<'sorter, 'target>>,
    replay: bool,
}
impl AssignedSorter<'_, '_> {
    fn reset(&mut self) -> Result<()> {
        let sorter = self
            .value
            .as_mut()
            .ok_or(crate::utils::FieldError::NullReference)?;
        if let Some(tx) = sorter.tx.as_deref_mut() {
            tx.pending.clear();
        }
        Ok(())
    }
}
impl Drop for AssignedSorter<'_, '_> {
    fn drop(&mut self) {
        if self.replay {
            let _ = self.reset();
        }
    }
}

impl<'engine, 'sorter, 'target> Net8SorterField<'engine, 'sorter, 'target> {
    pub fn transaction(&self) -> &Transaction<'engine> {
        &self.local
    }
    pub fn original_sorter(&mut self) -> RandomKeySorter<'_, 'engine> {
        self.local.random_key_sorter()
    }
    pub fn random_key_sorter(&mut self) -> Option<&mut RandomKeySorter<'sorter, 'target>> {
        self.assigned.value.as_mut()
    }
    pub fn set_random_key_sorter(
        &mut self,
        value: Option<RandomKeySorter<'sorter, 'target>>,
    ) -> Option<RandomKeySorter<'sorter, 'target>> {
        std::mem::replace(&mut self.assigned.value, value)
    }
    fn selected(&mut self) -> Result<&mut RandomKeySorter<'sorter, 'target>> {
        self.random_key_sorter()
            .ok_or_else(|| crate::utils::FieldError::NullReference.into())
    }
    pub fn insert_random_key_sorter(
        &mut self,
        name: &str,
        key: impl Key,
        value: impl Encode,
    ) -> Result<()> {
        if self.assigned.replay {
            self.selected()?.insert(name, key, value)
        } else {
            self.local.insert_random_key_sorter(name, key, value)
        }
    }
    pub fn remove_random_key_sorter(&mut self, name: &str, key: impl Key) -> Result<()> {
        if self.assigned.replay {
            self.selected()?.remove(name, key)
        } else {
            self.local.remove_random_key_sorter(name, key)
        }
    }
    /// Flush and publish local writes without touching the assigned queue.
    pub fn commit(&mut self) -> Result<()> {
        if !self.assigned.replay {
            return self.local.commit();
        }
        self.local.require_owner()?;
        self.local.ensure_active()?;
        self.selected()?.flush(None)?;
        self.local.commit_flushed()
    }
    pub fn rollback_net8(&mut self) -> Result<()> {
        if !self.assigned.replay {
            return self.local.rollback_net8();
        }
        self.local.require_owner()?;
        self.local.ensure_active()?;
        self.local.check_disposed_donor(false)?;
        self.local.discard_writes(true);
        self.assigned.reset()
    }
    /// Restore the original public field without resetting the replacement.
    pub fn restore(mut self) -> Transaction<'engine> {
        self.assigned.value.take();
        self.local
    }
    /// Drop releases the local transaction even if the public field is null.
    pub fn dispose(self) -> Result<()> {
        let present = !self.assigned.replay || self.assigned.value.is_some();
        drop(self);
        if present {
            Ok(())
        } else {
            Err(crate::utils::FieldError::NullReference.into())
        }
    }
}

impl<'engine> Transaction<'engine> {
    /// Assign a nullable public sorter. Transaction operations retain the
    /// local queue, even when the public field is null or detached.
    pub fn with_random_key_sorter_net8<'sorter, 'target>(
        self,
        assigned: Option<RandomKeySorter<'sorter, 'target>>,
    ) -> Net8SorterField<'engine, 'sorter, 'target> {
        Net8SorterField {
            local: self,
            assigned: AssignedSorter {
                value: assigned,
                replay: false,
            },
        }
    }
    /// Replay 1.143 on disposable fixtures only. Transaction methods can
    /// insert into, flush or clear a different transaction's queue.
    pub fn with_random_key_sorter_replay_net8<'sorter, 'target>(
        self,
        assigned: Option<RandomKeySorter<'sorter, 'target>>,
    ) -> Net8SorterField<'engine, 'sorter, 'target> {
        let mut field = self.with_random_key_sorter_net8(assigned);
        field.assigned.replay = true;
        field
    }
    pub fn random_key_sorter(&mut self) -> RandomKeySorter<'_, 'engine> {
        RandomKeySorter::new(self)
    }
    pub(crate) fn pending_address(&self, table: &str, key: &[u8]) -> Result<Option<BlockAddress>> {
        match self.pending.get(table).and_then(|ops| ops.get(key)) {
            Some(Pending::Insert(Some(_)) | Pending::Shared(_)) => self
                .buffered_value(table, key)?
                .as_deref()
                .and_then(|value| value.get(..16))
                .ok_or(crate::utils::FieldError::InvalidOperation)
                .map_err(std::io::Error::from)
                .and_then(BlockAddress::decode)
                .map(Some),
            Some(Pending::Remove | Pending::Insert(None)) => Ok(None),
            None => {
                let table = self.read(table)?;
                let Some(row) = table.lookup(key)? else {
                    return Ok(None);
                };
                if row.size.is_none_or(|n| n < 16) {
                    return Err(crate::utils::FieldError::InvalidOperation.into());
                }
                BlockAddress::decode(&table.read(row.offset, 16)?).map(Some)
            }
        }
    }
    pub(crate) fn buffered_value(
        &self,
        table: &str,
        key: &[u8],
    ) -> Result<Option<std::borrow::Cow<'_, [u8]>>> {
        use std::borrow::Cow;
        Ok(match self.pending.get(table).and_then(|ops| ops.get(key)) {
            Some(Pending::Insert(Some(bytes))) => Some(Cow::Borrowed(bytes.as_slice())),
            Some(Pending::Shared(data)) => Some(Cow::Owned(data.snapshot_bytes()?)),
            _ => None,
        })
    }
    fn enqueue(&mut self, table: &str, key: Vec<u8>, op: Pending) {
        if let Some(ops) = self.pending.get_mut(table) {
            ops.insert(key, op);
        } else {
            self.pending
                .insert(table.to_owned(), BTreeMap::from([(key, op)]));
        }
    }
    pub(crate) fn queue_insert(&mut self, table: &str, key: Vec<u8>, bytes: Option<Vec<u8>>) {
        self.enqueue(table, key, Pending::Insert(bytes));
    }
    pub(crate) fn queue_remove(&mut self, table: &str, key: Vec<u8>) {
        self.enqueue(table, key, Pending::Remove);
    }
    pub fn insert_random_key_sorter(
        &mut self,
        table: &str,
        key: impl Key,
        value: impl Encode,
    ) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.queue_insert(table, key.encode_key()?, value.encode_value()?);
        Ok(())
    }
    /// Queue a shared CLR byte array. The serialized key is captured on
    /// insertion. The value is copied when the operation leaves the queue.
    pub fn insert_random_key_sorter_net8(
        &mut self,
        table: Option<&str>,
        key: impl Key,
        value: Option<&crate::storage::StorageBuffer>,
    ) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        let key = key.encode_key()?;
        let table = table.ok_or(crate::utils::FieldError::ArgumentNull)?;
        self.enqueue(
            table,
            key,
            value
                .cloned()
                .map_or(Pending::Insert(None), Pending::Shared),
        );
        Ok(())
    }
    pub fn remove_random_key_sorter_net8(
        &mut self,
        table: Option<&str>,
        key: impl Key,
    ) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        let key = key.encode_key()?;
        self.queue_remove(table.ok_or(crate::utils::FieldError::ArgumentNull)?, key);
        Ok(())
    }
    pub fn remove_random_key_sorter(&mut self, table: &str, key: impl Key) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.queue_remove(table, key.encode_key()?);
        Ok(())
    }
    pub fn flush(&mut self, table: Option<&str>) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        let mut names = match table {
            Some(name) if self.pending.contains_key(name) => vec![name.to_owned()],
            Some(_) => return Ok(()),
            None => self.pending.keys().cloned().collect::<Vec<_>>(),
        };
        // StringComparer.Ordinal compares UTF-16 code units.
        if names.iter().any(|name| !name.is_ascii()) {
            names.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        }
        for n in names {
            // Reserve at flush, so buffering alone never creates a table.
            self.draft(&n)?;
            let ops = &self.pending[&n];
            let mut t = self.writes[&n].edit();
            for (k, v) in ops {
                if matches!(v, Pending::Remove) {
                    t.remove(k)?;
                }
            }
            for (k, v) in ops {
                match v {
                    Pending::Remove => continue,
                    Pending::Insert(value) => {
                        t.replace_value(k.clone(), value.as_deref())?;
                    }
                    Pending::Shared(data) => {
                        let bytes = data.snapshot_bytes()?;
                        t.replace_value(k.clone(), Some(&bytes))?;
                    }
                }
            }
            self.pending.remove(&n);
        }
        Ok(())
    }
    /// Equivalent to Select(..., AsReadVisibilityScope: true).
    pub fn select_with_read_visibility_scope<K: Key, V: Decode>(
        &self,
        name: &str,
        key: K,
    ) -> Result<Row<'_, K, V>> {
        if self.is_owner()
            && !(self.read_visibility_scope_modifier_generate_new_table_for_read
                && self.read_visibility_scope_modifier_dirty_read)
        {
            return self.select_committed(name, key);
        }
        let (table, draft) = self.scoped_table(name)?;
        self.point_row(name, key, table, draft)
    }
    pub fn select_committed<K: Key, V: Decode>(&self, name: &str, key: K) -> Result<Row<'_, K, V>> {
        self.ensure_active()?;
        let t = self.table_reads.read(self.engine, name)?;
        self.point_row(name, key, t, false)
    }
    pub fn multi_scan<K: Decode, V: Decode>(
        &self,
        names: &[&str],
        scan: Scan,
    ) -> Result<MergeRows<'_, K, V>> {
        let mut sources = MergeRows::with_capacity(names.len(), scan.descending);
        let mut unique = std::collections::HashSet::with_capacity(names.len());
        for name in names {
            if unique.insert(*name) {
                let name = Arc::<str>::from(*name);
                let mut stream = self.scan_source::<Vec<u8>, V>(name.clone(), scan.clone())?;
                stream.name = Some(name);
                sources.push(stream);
            }
        }
        Ok(sources)
    }
    fn collection(
        &mut self,
        name: &str,
        parent: Option<(&[u8], u32)>,
        items: CollectionBatch,
        replace: bool,
    ) -> Result<()> {
        if let Some((key, slot)) = parent {
            self.insert_table(name, key, slot)?
                .write_collection(items, replace)
        } else {
            self.ensure_active()?;
            // An empty collection with no rows to remove performs no
            // writes. In particular it must not allocate a schema entry.
            if items.items.is_empty() && (!replace || self.count(name)? == 0) {
                return Ok(());
            }
            let mut t = self.write(name)?;
            if replace {
                t.retain_keys(&items.retained())?;
            }
            for (k, v) in items.items {
                t.replace_value(k, v.as_deref())?;
            }
            Ok(())
        }
    }
    pub fn insert_dictionary<K: Key, V: Encode>(
        &mut self,
        name: &str,
        parent: Option<(&[u8], u32)>,
        values: impl IntoIterator<Item = (K, V)>,
        replace: bool,
    ) -> Result<()> {
        let items = CollectionBatch::encode(values, replace)?;
        self.collection(name, parent, items, replace)
    }
    /// Both comparer modes receive an empty key at EOF in 1.144.
    pub fn insert_dictionary_net8<K: Key, V: Encode>(
        &mut self,
        name: &str,
        parent: Option<(&[u8], u32)>,
        values: impl IntoIterator<Item = (K, V)>,
        replace: bool,
        _comparer: Net8DictionaryComparer,
    ) -> Result<()> {
        let items = CollectionBatch::encode(values, replace)?;
        self.collection(name, parent, items, replace)
    }
    pub fn insert_hash_set<K: Key>(
        &mut self,
        name: &str,
        parent: Option<(&[u8], u32)>,
        values: impl IntoIterator<Item = K>,
        replace: bool,
    ) -> Result<()> {
        let items = CollectionBatch::keys(values, replace)?;
        self.collection(name, parent, items, replace)
    }
    pub fn select_dictionary<K: Decode + Ord, V: Decode>(
        &self,
        name: &str,
        parent: Option<(&[u8], u32)>,
    ) -> Result<BTreeMap<K, Option<V>>> {
        if let Some((key, slot)) = parent {
            return self.select_table(name, key, slot)?.select_dictionary();
        }
        self.scan::<K, V>(name, Scan::default().pin_snapshot())?
            .map(|row| {
                let row = row?;
                let value = row.value()?;
                Ok((row.key, value))
            })
            .collect()
    }
    /// CLR scalar defaults, null keys and duplicate-key validation.
    pub fn select_dictionary_net8<
        K: crate::data_types::FromDbValue,
        V: crate::data_types::FromDbValue,
    >(
        &self,
        name: &str,
        parent: Option<(&[u8], u32)>,
    ) -> Result<BTreeMap<K::Output, V::Output>>
    where
        K::Output: Ord + Key,
    {
        if let Some((key, slot)) = parent {
            return self
                .select_table_net8(name, key, slot)?
                .select_dictionary_net8::<K, V>();
        }
        net8_dictionary::<K, V>(self.scan(name, Scan::default().pin_snapshot())?)
    }
    /// Includes a CLR null key when lazy traversal encounters a zero-byte
    /// terminal key at the very end of the storage.
    pub fn select_hash_set_net8<K: crate::data_types::FromDbValue>(
        &self,
        name: &str,
        parent: Option<(&[u8], u32)>,
    ) -> Result<std::collections::HashSet<K::Output>>
    where
        K::Output: Eq + std::hash::Hash,
    {
        if let Some((key, slot)) = parent {
            return self
                .select_table_net8(name, key, slot)?
                .select_hash_set_net8::<K>();
        }
        net8_set::<K>(self.scan(name, Scan::default().pin_snapshot())?)
    }
    pub fn select_hash_set<K: Decode + Eq + std::hash::Hash>(
        &self,
        name: &str,
        parent: Option<(&[u8], u32)>,
    ) -> Result<std::collections::HashSet<K>> {
        if let Some((key, slot)) = parent {
            return self.select_table(name, key, slot)?.select_hash_set();
        }
        self.scan::<K, Vec<u8>>(name, Scan::default().pin_snapshot())?
            .map(|row| row.map(|r| r.key))
            .collect()
    }
}
