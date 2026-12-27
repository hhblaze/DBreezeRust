//! LianaTrie v1. Disk tables follow native nodes. System tables, nested
//! views and memory tables keep an ordered index of record locations.
mod codec;
mod direct;
pub mod iterations;
mod memory;
mod nested_links;
mod ordered;
pub(crate) use ordered::Position as MemoryPosition;
mod pending;
mod tail;
use tail::Tail;
mod participant;
use crate::{
    Result, array, check, invalid,
    storage::{Disk, Patches, Readers, pointer},
};
pub use direct::{
    DetachedLTrieRow, DirectRow, LTrie, LTrieNestedRead, LTrieNestedTable, LTrieRootEditor,
    LTrieRootNode, LTrieRow, Net8DirectRow, Net8LTrieRootNode, Net8LTrieRow, TrieRootNode,
};
pub use participant::{LTrieSetupKidResult, Net8OpenTable, OpenTable, SharedTrie, Transactable};
use std::{borrow::Cow, collections::BTreeMap, path::Path, sync::Arc};

// The complete child root has to fit in the signed parent value length.
// Check the index before multiplying, including on 32-bit platforms.
pub(crate) fn nested_offset(slot: u32) -> Option<usize> {
    (slot < i32::MAX as u32 / 64).then(|| slot as usize * 64)
}

pub(crate) fn nested_write_offset(slot: u32) -> Result<usize> {
    nested_offset(slot).ok_or_else(|| crate::utils::FieldError::ArgumentOutOfRange.into())
}

pub(crate) fn check_parent_key(key: &[u8]) -> Result<()> {
    crate::exceptions::DBreezeErrorCode::KeyTooLong.require(key.len() <= u16::MAX as usize)
}

pub(crate) fn nested_write_key(key: impl crate::Key) -> Result<Vec<u8>> {
    let Some(key) = key.encode_optional_key()? else {
        return Err(crate::exceptions::DBreezeException::from_code(
            crate::exceptions::DBreezeErrorCode::NullKey,
        )?
        .into());
    };
    check_parent_key(&key)?;
    Ok(key)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Record {
    pub ptr: u64,
    pub offset: u64,
    pub size: Option<usize>,
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum RecordAccess {
    Index,
    Direct,
    Net8Link,
}
pub(crate) type Index = BTreeMap<Vec<u8>, Record>;
pub(crate) enum Payload {
    Page(crate::storage::Page, std::ops::Range<usize>),
    Memory(Arc<Vec<u8>>, std::ops::Range<usize>),
    Inline([u8; 16], u8),
    Owned(Vec<u8>),
}

// Keep one immutable page for consecutive records in a disk traversal.
// The weak identity prevents address reuse without extending a snapshot.
pub(crate) struct ScanPage {
    snapshot: std::sync::Weak<crate::storage::Snapshot>,
    start: u64,
    page: crate::storage::Page,
    #[cfg(all(windows, target_pointer_width = "64"))]
    ahead: Option<Box<ScanWindow>>,
}

// A scan crossing consecutive pages in a mapped file can
// amortize the OS copy. Only a cursor keeps this buffer. Returned rows
// retain at most a single page or a copy of their own crossing payload.
#[cfg(all(windows, target_pointer_width = "64"))]
struct ScanWindow {
    start: u64,
    bytes: Vec<u8>,
    valid: usize,
}

#[cfg(all(windows, target_pointer_width = "64"))]
impl ScanWindow {
    fn at(&self, offset: u64) -> Option<&[u8]> {
        let i = offset.checked_sub(self.start)? as usize;
        (i < self.valid).then(|| &self.bytes[i..self.valid])
    }
}

impl ScanPage {
    fn advance(
        &mut self,
        disk: &Disk,
        version: &crate::storage::Snapshot,
        ptr: u64,
        start: u64,
    ) -> Result<()> {
        #[cfg(all(windows, target_pointer_width = "64"))]
        if self.start.abs_diff(start) == crate::storage::PAGE && disk.cached_reads() {
            let window = self.ahead.get_or_insert_with(|| {
                Box::new(ScanWindow {
                    start: 0,
                    bytes: vec![0; disk.scan_window(version)],
                    valid: 0,
                })
            });
            if window.at(start).is_none() {
                // In reverse order a record may extend into the next page.
                window.start = if start > self.start {
                    start
                } else {
                    start.saturating_sub(
                        (window.bytes.len() as u64).saturating_sub(2 * crate::storage::PAGE),
                    )
                };
                window.valid = disk.read_window(version, window.start, &mut window.bytes);
            }
            if let Some(data) = window.at(start) {
                self.page = Arc::from(&data[..data.len().min(crate::storage::PAGE as usize)]);
                self.start = start;
                return Ok(());
            }
        }
        self.page = disk.pin(version, ptr)?.0;
        self.start = start;
        Ok(())
    }

    fn bytes(&self, ptr: u64) -> &[u8] {
        #[cfg(all(windows, target_pointer_width = "64"))]
        if let Some(data) = self.ahead.as_ref().and_then(|w| w.at(ptr)) {
            return data;
        }
        &self.page[(ptr - self.start) as usize..]
    }

    pub(crate) fn payload(&self, record: Record) -> Option<Payload> {
        let len = record.size?;
        let start = usize::try_from(record.offset.checked_sub(self.start)?).ok()?;
        let end = start.checked_add(len)?;
        if end <= self.page.len() {
            return Some(Payload::Page(self.page.clone(), start..end));
        }
        #[cfg(all(windows, target_pointer_width = "64"))]
        if let Some(bytes) = self.ahead.as_ref().and_then(|w| w.at(record.offset))
            && let Some(data) = bytes.get(..len)
        {
            return Some(Payload::Owned(data.to_vec()));
        }
        None
    }
}
impl Record {
    pub(crate) fn may_contain_slots(&self) -> bool {
        self.size.is_some_and(|len| len >= 64)
    }
}
impl std::ops::Deref for Payload {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Page(p, r) => &p[r.clone()],
            Self::Memory(p, r) => &p[r.clone()],
            Self::Inline(bytes, n) => &bytes[..*n as usize],
            Self::Owned(v) => v,
        }
    }
}
// The root (empty path) and each nested table can disallow overwrites
// independently. Drafts share the switches through commit and rollback.
// The writer clears them before releasing its reservation.
type SlotPath = Vec<(Vec<u8>, u32)>;
#[derive(Default)]
struct OverwritePolicy {
    disabled: bool,
    handles: usize,
}
type SharedPolicy = Arc<std::sync::Mutex<OverwritePolicy>>;
type PolicyMap = std::collections::HashMap<SlotPath, SharedPolicy>;
type RestrictedPaths = std::sync::OnceLock<std::sync::Mutex<PolicyMap>>;

/// A handle retains only the policy for its slot, never a draft, file or
/// engine. The identity follows renames and differs after a replacement.
pub(crate) struct PolicyLease {
    paths: std::sync::Weak<RestrictedPaths>,
    path: SlotPath,
    policy: SharedPolicy,
    ancestors: Vec<SharedPolicy>,
}
impl PolicyLease {
    // A detached descendant can outlive every parent borrow. Retain the
    // actual policy objects so reusing a key cannot redirect their release.
    pub(crate) fn retain_ancestors(&mut self) {
        if self.path.len() < 2 || !self.ancestors.is_empty() {
            return;
        }
        let Some(paths) = self.paths.upgrade() else {
            return;
        };
        let mut map = paths
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.ancestors.reserve_exact(self.path.len() - 1);
        for depth in 1..self.path.len() {
            let prefix = &self.path[..depth];
            let policy = if let Some(policy) = map.get(prefix) {
                policy
            } else {
                map.entry(prefix.to_vec()).or_default()
            };
            policy.lock().unwrap_or_else(|e| e.into_inner()).handles += 1;
            self.ancestors.push(policy.clone());
        }
    }
}
impl Drop for PolicyLease {
    fn drop(&mut self) {
        let paths = self.paths.upgrade();
        let mut map = paths
            .as_ref()
            .and_then(|p| p.get())
            .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()));
        let mut release = |path: &[(Vec<u8>, u32)], policy: &SharedPolicy| {
            let mut state = policy.lock().unwrap_or_else(|e| e.into_inner());
            state.handles -= 1;
            if state.handles == 0 {
                state.disabled = false;
                if let Some(paths) = map.as_mut()
                    && paths.get(path).is_some_and(|p| Arc::ptr_eq(p, policy))
                {
                    paths.remove(path);
                }
            }
        };
        release(&self.path, &self.policy);
        for (i, policy) in self.ancestors.iter().enumerate().rev() {
            release(&self.path[..=i], policy);
        }
    }
}
// A full replacement detaches the descendants of a parent. Move or
// drop their flags only after the row mutation succeeds. The new path set
// belongs to this draft so rollback retains the original path bindings.
pub(crate) struct PathUpdate(Option<Arc<RestrictedPaths>>);
impl PathUpdate {
    pub fn apply(self, table: &mut Table) {
        if let Some(next) = self.0 {
            table.restricted = next;
        }
    }
}
#[derive(Clone)]
pub(crate) struct Table {
    pub tree: Option<crate::disk_trie::Tree>,
    pub index: Arc<Index>,
    pub(crate) rows: Option<Arc<ordered::Directory>>,
    pub disk: Option<Arc<Disk>>,
    snapshot: Option<Arc<crate::storage::Snapshot>>,
    pub append_only: bool,
    restricted: Arc<RestrictedPaths>,
    links: nested_links::NestedLinks,
    absent: bool,
    pub incarnation: u64,
    pub successor: std::sync::OnceLock<Box<crate::engine::ChangedTable>>,
    pub base: u64,
    stream: Option<Box<crate::storage::stream::Stream>>,
    prefix: Option<Arc<pending::Prefix>>,
    tail: Arc<Tail>,
    patches: Arc<Patches>,
    memory_root: memory::MemoryRoot,
}
impl Default for Table {
    fn default() -> Self {
        Self {
            tree: None,
            index: Arc::default(),
            rows: None,
            disk: None,
            snapshot: None,
            append_only: false,
            restricted: Arc::default(),
            links: Default::default(),
            absent: false,
            incarnation: 0,
            successor: Default::default(),
            base: 64,
            stream: None,
            prefix: None,
            tail: Arc::default(),
            patches: Arc::default(),
            memory_root: Default::default(),
        }
    }
}
impl Table {
    pub fn memory() -> Self {
        Self {
            rows: Some(Arc::default()),
            ..Self::default()
        }
    }
    fn location(&self, k: &[u8]) -> Option<&Record> {
        match &self.rows {
            Some(rows) => rows.get(k),
            None => self.index.get(k),
        }
    }
    fn index_record(&mut self, key: Cow<'_, [u8]>, record: Record) -> bool {
        match &mut self.rows {
            Some(rows) => {
                let old = Arc::make_mut(rows).replace(key, record);
                if let Some(old) = old
                    && old.ptr != record.ptr
                {
                    self.note_displaced(old.ptr, None);
                }
                old.is_some()
            }
            None => Arc::make_mut(&mut self.index)
                .insert(key.into_owned(), record)
                .is_some(),
        }
    }

    pub fn disallow_overwrite(&self, path: &[(Vec<u8>, u32)]) {
        let mut paths = self
            .restricted
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let policy = if let Some(p) = paths.get(path) {
            p
        } else {
            paths.entry(path.to_vec()).or_default()
        };
        policy.lock().unwrap_or_else(|e| e.into_inner()).disabled = true;
    }
    pub fn overwrite_disabled(&self, path: &[(Vec<u8>, u32)]) -> bool {
        self.restricted.get().is_some_and(|m| {
            m.lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(path)
                .is_some_and(|p| p.lock().unwrap_or_else(|e| e.into_inner()).disabled)
        })
    }
    // Ordinary nested opens stay allocation-free when no explicit
    // handle is retained. An overlapping open joins a retained handle.
    pub fn nested_policy(
        &self,
        path: &[(Vec<u8>, u32)],
        retain: bool,
    ) -> (bool, Option<Box<PolicyLease>>) {
        let map = if retain {
            self.restricted.get_or_init(Default::default)
        } else if let Some(m) = self.restricted.get() {
            m
        } else {
            return (false, None);
        };
        let mut paths = map.lock().unwrap_or_else(|e| e.into_inner());
        let policy = if let Some(p) = paths.get(path) {
            p
        } else if retain {
            paths.entry(path.to_vec()).or_default()
        } else {
            return (false, None);
        };
        let mut state = policy.lock().unwrap_or_else(|e| e.into_inner());
        let handle = if retain || state.handles > 0 {
            state.handles += 1;
            Some(Box::new(PolicyLease {
                paths: Arc::downgrade(&self.restricted),
                path: path.to_vec(),
                policy: policy.clone(),
                ancestors: Vec::new(),
            }))
        } else {
            None
        };
        (state.disabled, handle)
    }
    pub fn child_update(
        &self,
        parent: &[(Vec<u8>, u32)],
        key: Option<&[u8]>,
        dest: Option<&[u8]>,
    ) -> PathUpdate {
        self.rewrite_children(
            parent,
            |k| key.is_none() || Some(k) == key || Some(k) == dest,
            key.zip(dest),
        )
    }
    // A batch can replace many rows. Scan the explicitly restricted
    // paths once instead of rebuilding the set for each input key.
    pub fn rewrite_children(
        &self,
        parent: &[(Vec<u8>, u32)],
        matches: impl Fn(&[u8]) -> bool,
        moved: Option<(&[u8], &[u8])>,
    ) -> PathUpdate {
        let Some(paths) = self.restricted.get() else {
            return PathUpdate(None);
        };
        let current = paths.lock().unwrap_or_else(|e| e.into_inner());
        let index = parent.len();
        let affected = |path: &[(Vec<u8>, u32)]| {
            path.len() > index && path.starts_with(parent) && matches(&path[index].0)
        };
        if !current.keys().any(|p| affected(p)) {
            return PathUpdate(None);
        }
        let mut next = PolicyMap::with_capacity(current.len());
        for (path, policy) in current.iter() {
            if !affected(path) {
                next.insert(path.clone(), policy.clone());
            } else if let Some((old, new)) = moved
                && path[index].0.as_slice() == old
            {
                let mut moved = path.clone();
                moved[index].0 = new.to_vec();
                next.insert(moved, policy.clone());
            }
        }
        let paths = if next.is_empty() {
            RestrictedPaths::default()
        } else {
            RestrictedPaths::from(std::sync::Mutex::new(next))
        };
        PathUpdate(Some(Arc::new(paths)))
    }
    pub fn reset_overwrite_policy(&mut self) {
        self.restricted = Arc::default();
        self.append_only = false;
    }
    // Keep explicit handles live, but do not transfer the writer's
    // restrictions to the next transaction, even for the same thread.
    pub(crate) fn release_overwrite_policy(&self) {
        let Some(paths) = self.restricted.get() else {
            return;
        };
        let mut paths = paths.lock().unwrap_or_else(|e| e.into_inner());
        paths.retain(|_, policy| {
            let mut state = policy.lock().unwrap_or_else(|e| e.into_inner());
            state.disabled = false;
            state.handles != 0
        });
    }
    pub(crate) fn replace_value<'k>(
        &mut self,
        key: impl Into<Cow<'k, [u8]>>,
        value: Option<&[u8]>,
    ) -> Result<(Record, bool)> {
        let key = key.into();
        let change = self.child_update(&[], Some(&key), None);
        if let (Some(tree), Some(disk)) = (&mut self.tree, &self.disk)
            && let Some(slot) = tree.vacant_edge(disk, &key)?
        {
            // Write the full record first. A failed append leaves the
            // validated slot empty, including at the stream boundary.
            let record = self.write_record(&key, value)?;
            self.tree
                .as_mut()
                .unwrap()
                .insert_edge(slot, &key, record.ptr);
            change.apply(self);
            return Ok((record, false));
        }
        let reusable = if self.append_only {
            None
        } else if let Some(rows) = &self.rows {
            match rows.lookup(&key) {
                Ok(record) => Some(record),
                Err(slot) => {
                    let record = self.write_record(&key, value)?;
                    Arc::make_mut(self.rows.as_mut().unwrap()).insert_at(slot, key, record);
                    self.memory_root.changed = true;
                    change.apply(self);
                    return Ok((record, false));
                }
            }
        } else {
            self.lookup_for_write(&key)?
        };
        let r = self.write_value(key, value, reusable, true)?;
        change.apply(self);
        Ok(r)
    }
    pub fn is_absent(&self) -> bool {
        self.absent
    }
    pub fn absent() -> Self {
        Self {
            absent: true,
            ..Self::default()
        }
    }
    /// Select on a missing table returns an empty row without converting
    /// the key. An existing empty table must still validate its type.
    pub fn lookup_key<T>(
        self: &Arc<Self>,
        key: &impl crate::Key,
        policy: crate::disk_trie::ReadPolicy,
        reads: Option<&crate::disk_trie::PointReads>,
        found: impl FnOnce(Record, Option<&[u8]>) -> T,
    ) -> Result<Option<T>> {
        if self.absent || key.is_null_key() {
            return Ok(None);
        }
        let mut scratch = [0; 16];
        let k = key.key_bytes(&mut scratch)?;
        if let Some(tree) = &self.tree {
            tree.select(self, &k, policy, reads, found)
        } else {
            Ok(self.location(k.as_ref()).map(|r| found(*r, None)))
        }
    }
    pub fn open(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        backup: Option<&crate::backup::Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        let logging = backup
            .map(|b| crate::backup::file_id(path).map(|id| (b, id)))
            .transpose()?;
        let disk = Disk::open_table(path, remote, logging, cache, 5)?;
        Self::from_disk(disk, cache)
    }
    /// Validate the published root even if another recovery attempt has
    /// already cleared this participant's helper. Retain only handles that
    /// still need a marker flush or rollback log recycling.
    pub fn open_committed(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        existing_only: bool,
        expected: &[u8],
        backup: Option<&crate::backup::Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Option<Disk>> {
        let (disk, pending) =
            Disk::open_decided(path, remote, existing_only, expected, backup, cache)?;
        // Recovery never reads rows here. Avoid allocating a snapshot and
        // loading a page of entries for each participant in a large group.
        crate::disk_trie::Tree::from_root(&disk.read_uncached_root()?, disk.len()?, cache)?;
        Ok(pending.then_some(disk))
    }
    fn attach_disk(disk: Disk) -> Result<Self> {
        let disk = Arc::new(disk);
        let base = disk.len()?;
        Ok(Self {
            base,
            snapshot: Some(disk.snapshot(base)?),
            disk: Some(disk),
            ..Default::default()
        })
    }
    pub(crate) fn from_disk(disk: Disk, cache: &Arc<crate::cache::Cache>) -> Result<Self> {
        let mut t = Self::attach_disk(disk)?;
        let root = t.read(0, 64)?;
        t.tree = Some(crate::disk_trie::Tree::from_root(&root, t.base, cache)?);
        Ok(t)
    }
    // The remote journal constructor already read this exact root. Reuse
    // it and still validate every reachable record before recovery.
    pub(crate) fn from_internal_root(disk: Disk, root: &[u8; 64]) -> Result<Self> {
        let mut t = Self::attach_disk(disk)?;
        t.index = Arc::new(t.load(root)?);
        Ok(t)
    }
    pub fn open_internal(
        path: &Path,
        remote: Option<&crate::remote::Remote>,
        backup: Option<&crate::backup::Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        let (disk, _) = Disk::open(path, false, remote, backup, cache)?;
        Self::from_internal_disk(disk, cache)
    }
    pub(crate) fn from_internal_disk(disk: Disk, cache: &Arc<crate::cache::Cache>) -> Result<Self> {
        let mut t = Self::from_disk(disk, cache)?;
        t.tree = None;
        t.index = Arc::new(t.load(&t.read(0, 64)?)?);
        Ok(t)
    }
    pub fn lookup(&self, k: &[u8]) -> Result<Option<Record>> {
        if let Some(tree) = &self.tree {
            tree.find(self, k, |r, _| r)
        } else {
            Ok(self.location(k).copied())
        }
    }
    // Reuse the depth from the original lookup. Re-reading the full
    // path only to note an in-place update doubles the node reads.
    pub(crate) fn lookup_for_write(&mut self, k: &[u8]) -> Result<Option<Record>> {
        if let (Some(tree), Some(disk)) = (&mut self.tree, &self.disk) {
            tree.warm_write(disk, k)?;
        }
        let Some(tree) = &self.tree else {
            return Ok(match &self.rows {
                Some(rows) => rows.get_for_write(k),
                None => self.index.get(k),
            }
            .copied());
        };
        let Some((record, depth)) = tree.find_with(
            self,
            k,
            crate::disk_trie::ReadPolicy::Strict,
            None,
            |r, _, depth| (r, depth),
        )?
        else {
            return Ok(None);
        };
        self.tree
            .as_mut()
            .expect("disk tree")
            .remember_write_path(&k[..depth]);
        Ok(Some(record))
    }
    pub fn count(&self) -> u64 {
        self.tree.as_ref().map_or_else(
            || {
                self.rows
                    .as_ref()
                    .map_or_else(|| self.index.len(), |r| r.len()) as u64
            },
            |tree| tree.count,
        )
    }
    pub(crate) fn disk_edits_pending(&self, original_count: u64) -> bool {
        self.end() != self.base || !self.patches.is_empty() || self.count() != original_count
    }

    pub fn clear(&mut self) {
        self.note_memory_clear(None);
        self.detach_slots(&[], None);
        self.child_update(&[], None, None).apply(self);
        if let Some(tree) = &mut self.tree {
            tree.clear();
        } else {
            self.memory_root.changed = true;
            if let Some(rows) = &mut self.rows {
                *rows = Arc::default();
            } else {
                self.index = Arc::default();
            }
        }
    }
    pub fn remove(&mut self, k: &[u8]) -> Result<bool> {
        let old = self.unlink_record(k)?;
        if old.is_some_and(|r| r.may_contain_slots()) {
            self.detach_slots(&[], Some(k));
        }
        Ok(old.is_some())
    }
    // ChangeKey rebinds the source slots and handles the destination
    // separately. Its physical unlink is not a logical parent removal.
    pub(crate) fn unlink_record(&mut self, k: &[u8]) -> Result<Option<Record>> {
        crate::exceptions::DBreezeErrorCode::KeyTooLong.require(k.len() <= u16::MAX as usize)?;
        let removed = if let Some(mut tree) = self.tree.take() {
            let result = tree.replace_link(self, k, None);
            self.tree = Some(tree);
            result?
        } else if let Some(rows) = &mut self.rows {
            let old = Arc::make_mut(rows).remove(k);
            if let Some(r) = old {
                self.note_removal(r.ptr, None);
            }
            old
        } else {
            Arc::make_mut(&mut self.index).remove(k)
        };
        if removed.is_some() {
            self.memory_root.changed = true;
            self.child_update(&[], Some(k), None).apply(self);
        }
        Ok(removed)
    }
    // Keep eligible records in place. Clearing the entire table before a
    // collection update breaks direct links even for equal-length values.
    pub(crate) fn retain_keys(&mut self, keep: &std::collections::BTreeSet<&[u8]>) -> Result<()> {
        if let Some(tree) = &self.tree {
            let mut cursor = crate::disk_trie::Cursor::default();
            let mut obsolete = Vec::new();
            let bound = std::ops::Bound::Unbounded;
            while let Some(key) =
                cursor.next_with(self, tree, &bound, &bound, false, |k, _, _| {
                    (!keep.contains(k)).then(|| k.to_vec())
                })?
            {
                if let Some(key) = key {
                    obsolete.push(key)
                }
            }
            for key in obsolete {
                self.remove(&key)?;
            }
        } else {
            // Collection replacement also overwrites every retained row.
            // A single marker covers all pre-existing children in MEMORY.
            self.detach_slots(&[], None);
            let retained = |key: &[u8]| keep.contains(key);
            self.rewrite_children(&[], |key| !retained(key), None)
                .apply(self);
            let before = self.count();
            if let Some(rows) = &mut self.rows {
                Arc::make_mut(rows).retain(retained);
            } else {
                Arc::make_mut(&mut self.index).retain(|key, _| retained(key));
            }
            self.memory_root.changed |= self.count() != before;
        }
        Ok(())
    }
    pub fn end(&self) -> u64 {
        self.buffer_start() + self.tail.len() as u64
    }
    pub fn read(&self, off: u64, n: usize) -> Result<Vec<u8>> {
        check(
            off <= self.end() && (n as u64) <= self.end() - off,
            "pointer outside table",
        )?;
        if off >= self.base {
            return self.read_pending(off, n);
        }
        if !self.patches.is_empty()
            && let Some((&start, b)) = self.patches.range(..=off).next_back()
        {
            let i = (off - start) as usize;
            if i + n <= b.len() {
                return Ok(b[i..i + n].to_vec());
            }
        }
        let mut bytes = vec![0; n];
        self.disk
            .as_ref()
            .ok_or_else(|| invalid("missing disk"))?
            .read(
                self.snapshot
                    .as_deref()
                    .ok_or_else(|| invalid("missing snapshot"))?,
                off,
                &mut bytes,
            )?;
        if !self.patches.is_empty() {
            let end = off + n as u64;
            for (&start, data) in self.patches.range(..end).rev() {
                let stop = (start + data.len() as u64).min(end);
                if stop <= off {
                    break;
                }
                let from = start.max(off);
                bytes[(from - off) as usize..(stop - off) as usize]
                    .copy_from_slice(&data[(from - start) as usize..(stop - start) as usize]);
            }
        }
        Ok(bytes)
    }
    pub fn value(&self, r: Record) -> Result<Option<Vec<u8>>> {
        r.size.map(|n| self.read(r.offset, n)).transpose()
    }
    fn pin(&self, off: u64) -> Result<Option<(crate::storage::Page, usize)>> {
        if off < self.base
            && self.patches.is_empty()
            && let (Some(d), Some(v)) = (&self.disk, &self.snapshot)
        {
            return d.pin(v, off).map(Some);
        }
        Ok(None)
    }
    pub fn payload(&self, r: Record) -> Result<Option<Payload>> {
        let Some(n) = r.size else { return Ok(None) };
        if self.disk.is_none()
            && r.offset >= self.base
            && let Some(data) = self.tail.pin_payload((r.offset - self.base) as usize, n)
        {
            return Ok(Some(data));
        }
        if n > 0
            && n <= crate::storage::PAGE as usize
            && let Some((page, i)) = self.pin(r.offset)?
            && i + n <= page.len()
            && r.offset + n as u64 <= self.base
        {
            return Ok(Some(Payload::Page(page, i..i + n)));
        }
        Ok(Some(Payload::Owned(self.read(r.offset, n)?)))
    }
    pub fn append(&mut self, bytes: &[u8]) -> Result<u64> {
        let pos = self.append_bytes(bytes)?;
        // A primary MEMORY table can recover an obsolete run of records
        // by walking its headers only if it never stored other blocks.
        self.memory_root.mixed_tail = true;
        Ok(pos)
    }
    fn append_bytes(&mut self, bytes: &[u8]) -> Result<u64> {
        let pos = self.end();
        check(
            pos + (bytes.len() as u64) < (1u64 << 40),
            "table exceeds pointer width",
        )?;
        self.append_pending([bytes])?;
        Ok(pos)
    }
    pub fn patch(&mut self, off: u64, bytes: Vec<u8>) -> Result<()> {
        check(
            (64..1 << 40).contains(&off) && off + bytes.len() as u64 <= self.end(),
            "invalid patch",
        )?;
        if off >= self.base {
            self.patch_pending(off, &bytes)?;
        } else {
            let end = off + bytes.len() as u64;
            check(end <= self.base, "patch crosses append boundary")?;
            if let Some((&start, prev)) = self.patches.range(..off).next_back() {
                check(start + prev.len() as u64 <= off, "overlapping patches")?;
            }
            if let Some((&start, _)) = self.patches.range(off + 1..).next() {
                check(end <= start, "overlapping patches")?;
            }
            Arc::make_mut(&mut self.patches).insert(off, bytes);
        }
        Ok(())
    }
    // A node in a nested writer is often rewritten many times before
    // commit. Reuse an existing buffer of the same size where possible.
    pub fn patch_node(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        if offset >= self.base {
            check(
                offset + bytes.len() as u64 <= self.end(),
                "invalid node patch",
            )?;
            self.patch_pending(offset, bytes)?;
            return Ok(());
        }
        if self
            .patches
            .get(&offset)
            .is_some_and(|p| p.len() == bytes.len())
        {
            Arc::make_mut(&mut self.patches)
                .get_mut(&offset)
                .unwrap()
                .copy_from_slice(bytes);
            return Ok(());
        }
        self.patch(offset, bytes.to_vec())
    }

    // The caller has verified the packed layout and one unused slot. Copy
    // only the shifted suffix before updating this draft. A record append
    // can spill the node, so resolve its location after appending.
    pub(crate) fn insert_packed_edge(
        &mut self,
        node: u64,
        index: usize,
        len: usize,
        edge: &[u8; 7],
        scratch: &mut Vec<u8>,
    ) -> Result<()> {
        let pos = 7 + 7 * index;
        let n = 7 * (len - index);
        let off = node + pos as u64;
        if node < self.base {
            let bytes = Arc::make_mut(&mut self.patches)
                .get_mut(&node)
                .ok_or_else(|| invalid("missing nested node patch"))?;
            check(pos + n + 7 <= bytes.len(), "short nested node patch")?;
            bytes.copy_within(pos..pos + n, pos + 7);
            bytes[pos..pos + 7].copy_from_slice(edge);
            return Ok(());
        }
        if n == 0 {
            return self.patch_node(off, edge);
        }
        let start = self.buffer_start();
        if off >= start {
            check(off + n as u64 + 7 <= self.end(), "short nested node")?;
            if Arc::make_mut(&mut self.tail).insert_edge((off - start) as usize, n, edge) {
                return Ok(());
            }
        }
        scratch.clear();
        scratch.extend_from_slice(edge);
        scratch.extend_from_slice(&self.read(off, n)?);
        self.patch_node(off, scratch)
    }

    // Payload edits and nested slot roots can overlap. Keep the existing
    // disjoint ranges for rollback. Fill only the gaps between ranges and
    // overwrite any intersecting portion inside its original allocation.
    pub(crate) fn patch_payload(&mut self, mut off: u64, mut bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if off >= self.base {
            return self.patch_node(off, bytes);
        }
        let end = off + bytes.len() as u64;
        check(off >= 64 && end <= self.base, "invalid payload patch")?;
        let patches = Arc::make_mut(&mut self.patches);
        while !bytes.is_empty() {
            if let Some((&start, prior)) = patches.range_mut(..=off).next_back() {
                let i = (off - start) as usize;
                if i < prior.len() {
                    let take = bytes.len().min(prior.len() - i);
                    prior[i..i + take].copy_from_slice(&bytes[..take]);
                    off += take as u64;
                    bytes = &bytes[take..];
                    continue;
                }
            }
            let stop = patches
                .range(off..end)
                .next()
                .map_or(end, |(&next, _)| next);
            // Empty patches carry no rollback data and need not split a write.
            if stop == off {
                patches.remove(&off);
                continue;
            }
            let take = (stop - off) as usize;
            patches.insert(off, bytes[..take].to_vec());
            off = stop;
            bytes = &bytes[take..];
        }
        Ok(())
    }
    pub fn patch_root(&mut self, offset: u64, root: &[u8; 64]) -> Result<()> {
        self.patch_payload(offset, root)
    }
    /// Preserve the header and pointer for an overwrite within a non-null
    /// value. A null record, even on a zero-length write, needs a new header.
    pub(crate) fn patch_part(&mut self, record: Record, start: u32, bytes: &[u8]) -> Result<bool> {
        if record
            .size
            .is_some_and(|n| start as usize + bytes.len() <= n)
        {
            let offset = record.offset + u64::from(start);
            self.patch_payload(offset, bytes)?;
            self.forget_root_edits(offset, bytes.len());
            return Ok(true);
        }
        Ok(false)
    }

    // Replacing a complete value supersedes any partial patches within it.
    // Descendants are separate records and retain their own patches.
    fn discard_value_patches(&mut self, old: Record) -> Result<()> {
        if self.patches.is_empty() || old.offset >= self.base {
            return Ok(());
        }
        let end = old.offset + old.size.unwrap_or_default() as u64;
        let mut offsets = Vec::new();
        for (&offset, bytes) in self.patches.range(old.offset..end) {
            check(
                offset + bytes.len() as u64 <= end,
                "overlapping record patch",
            )?;
            offsets.push(offset);
        }
        if !offsets.is_empty() {
            let patches = Arc::make_mut(&mut self.patches);
            for offset in offsets {
                patches.remove(&offset);
            }
        }
        Ok(())
    }
    pub fn put(&mut self, key: Vec<u8>, value: Option<&[u8]>) -> Result<Record> {
        Ok(self.upsert(key, value)?.0)
    }
    pub fn upsert(&mut self, key: Vec<u8>, value: Option<&[u8]>) -> Result<(Record, bool)> {
        let reusable = if self.append_only {
            None
        } else {
            self.lookup_for_write(&key)?
        };
        self.upsert_record(key, value, reusable)
    }

    /// The caller can supply the current record for this key when its
    /// address may be reused. Both full and partial replacements honor
    /// the overwrite policy.
    pub(crate) fn upsert_record(
        &mut self,
        key: Vec<u8>,
        value: Option<&[u8]>,
        reusable: Option<Record>,
    ) -> Result<(Record, bool)> {
        self.write_value(Cow::Owned(key), value, reusable, false)
    }

    fn write_value(
        &mut self,
        key: Cow<'_, [u8]>,
        value: Option<&[u8]>,
        reusable: Option<Record>,
        replace_parent: bool,
    ) -> Result<(Record, bool)> {
        let rec = if let Some(old) = reusable {
            let next = self.rewrite_record(&key, value, old)?;
            if next.ptr == old.ptr {
                // A draft shares the ordered index with all its readers.
                // Rewriting bytes alone keeps every record location valid.
                // Protocol conversion and null vs empty change the metadata.
                if replace_parent && old.may_contain_slots() {
                    self.detach_slots(&[], Some(&key));
                }
                if self.tree.is_none() && (next.offset != old.offset || next.size != old.size) {
                    self.index_record(key, next);
                }
                return Ok((next, true));
            }
            next
        } else {
            self.write_record(&key, value)?
        };
        let existed = if let Some(mut tree) = self.tree.take() {
            let result = tree.replace_link(self, &key, Some(rec.ptr));
            self.tree = Some(tree);
            let old = result?;
            if replace_parent && old.is_some_and(|r| r.may_contain_slots()) {
                self.detach_slots(&[], Some(&key));
            }
            old.is_some()
        } else {
            self.memory_root.changed = true;
            if replace_parent
                && (reusable.is_some_and(|r| r.may_contain_slots())
                    || (self.append_only
                        && self.location(&key).is_some_and(Record::may_contain_slots)))
            {
                self.detach_slots(&[], Some(&key));
            }
            self.index_record(key, rec)
        };
        Ok((rec, existed))
    }
    // Protocol 0 can save four bytes of value space to become protocol 1.
    // In the latter the capacity remains fixed until a larger value moves.
    pub(crate) fn rewrite_record(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        old: Record,
    ) -> Result<Record> {
        let size = value.map(<[u8]>::len);
        let (reuse, bytes) = codec::replacement(key, value, Some(old), |p| self.read(p, 4))?;
        let header = (bytes.len() - size.unwrap_or(0)) as u64;
        let ptr = if reuse {
            self.discard_value_patches(old)?;
            self.patch(old.ptr, bytes)?;
            if old.may_contain_slots() {
                self.forget_root_edits(old.offset, old.size.unwrap_or_default());
            }
            old.ptr
        } else {
            self.append_bytes(&bytes)?
        };
        Ok(Record {
            ptr,
            offset: ptr + header,
            size,
        })
    }
    pub fn write_record(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<Record> {
        crate::exceptions::DBreezeErrorCode::KeyTooLong.require(key.len() <= u16::MAX as usize)?;
        let size = value.map(<[u8]>::len);
        let len = size.unwrap_or(0);
        check(len <= i32::MAX as usize, "value too large")?;
        let ptr = self.end();
        let offset = ptr + 7 + key.len() as u64;
        check(
            offset + (len as u64) < (1u64 << 40),
            "table exceeds pointer width",
        )?;
        let mut header = [0; 7];
        header[1..3].copy_from_slice(&(key.len() as u16).to_be_bytes());
        header[3..].copy_from_slice(&size.map_or(0x80000000, |s| s as u32).to_be_bytes());
        self.append_pending([&header[..], key, value.unwrap_or_default()])?;
        Ok(Record { ptr, offset, size })
    }
    pub fn record(&self, ptr: u64) -> Result<(Vec<u8>, Record)> {
        self.with_record(ptr, |key, r, _| Ok((key.to_vec(), r)))
    }
    /// Most records fit within one cached page. Read their header and key
    /// directly, materializing a key only when the caller needs to keep it.
    pub fn with_record<T>(
        &self,
        ptr: u64,
        consume: impl FnOnce(&[u8], Record, Option<&[u8]>) -> Result<T>,
    ) -> Result<T> {
        self.with_record_data(ptr, RecordAccess::Index, consume)
    }
    pub(crate) fn scan_record<T>(
        &self,
        ptr: u64,
        page: &mut Option<ScanPage>,
        consume: impl FnOnce(&[u8], Record, Option<&[u8]>) -> Result<T>,
    ) -> Result<T> {
        if ptr < self.base
            && self.patches.is_empty()
            && let (Some(disk), Some(snapshot)) = (&self.disk, &self.snapshot)
        {
            check(ptr >= 64, "invalid record pointer")?;
            let start = ptr / crate::storage::PAGE * crate::storage::PAGE;
            if let Some(p) = page
                .as_mut()
                .filter(|p| p.snapshot.as_ptr() == Arc::as_ptr(snapshot))
            {
                if p.start != start {
                    p.advance(disk, snapshot, ptr, start)?;
                }
            } else {
                let (data, _) = disk.pin(snapshot, ptr)?;
                *page = Some(ScanPage {
                    snapshot: Arc::downgrade(snapshot),
                    start,
                    page: data,
                    #[cfg(all(windows, target_pointer_width = "64"))]
                    ahead: None,
                });
            }
            let bytes = page.as_ref().unwrap().bytes(ptr);
            let n = bytes.len().min((self.base - ptr) as usize);
            return self.decode_record(ptr, RecordAccess::Index, &bytes[..n], consume);
        }
        *page = None;
        self.with_record(ptr, consume)
    }
    pub(crate) fn with_point_record<T>(
        &self,
        ptr: u64,
        _point: Option<&mut crate::disk_trie::Point>,
        consume: impl FnOnce(&[u8], Record, Option<&[u8]>) -> Result<T>,
    ) -> Result<T> {
        #[cfg(all(windows, target_pointer_width = "64"))]
        if let Some(point) = _point
            && (64..self.base).contains(&ptr)
            && self.patches.is_empty()
            && let (Some(d), Some(v)) = (&self.disk, &self.snapshot)
            && d.cached_reads()
        {
            point.ptr = ptr;
            point.page = None;
            point.len = d
                .preview(v, ptr, &mut point.bytes)
                .min((self.base - ptr) as usize);
            if point.len > 0 {
                return self.decode_record(
                    ptr,
                    RecordAccess::Index,
                    &point.bytes[..point.len],
                    consume,
                );
            }
            // The page path already holds the header and usually the value.
            // Reuse it for this exact record until the next point lookup.
            // A lazy row still checks for a newer version before using it.
            let (page, off) = d.pin(v, ptr)?;
            let n = (page.len() - off).min((self.base - ptr) as usize);
            let result = self.decode_record(ptr, RecordAccess::Index, &page[off..off + n], consume);
            if result.is_ok() {
                point.page = Some((page, off));
            }
            return result;
        }
        self.with_record(ptr, consume)
    }

    // A direct lookup only needs a complete header and key. The consumer
    // validates the full payload when it is requested, possibly after a
    // concurrent commit. Keep index validation independent of that policy.
    pub(crate) fn with_record_data<T>(
        &self,
        ptr: u64,
        access: RecordAccess,
        consume: impl FnOnce(&[u8], Record, Option<&[u8]>) -> Result<T>,
    ) -> Result<T> {
        use crate::utils::FieldError::InvalidOperation;
        check(ptr >= 64, "invalid record pointer")?;
        if access != RecordAccess::Index && self.end().saturating_sub(ptr) < 7 {
            return Err(InvalidOperation.into());
        }
        let page = self.pin(ptr)?;
        let bytes = if let Some((p, i)) = &page {
            &p[*i..][..(p.len() - *i).min((self.base - ptr) as usize)]
        } else if (self.buffer_start()..=self.end()).contains(&ptr) {
            self.tail.contiguous((ptr - self.buffer_start()) as usize)
        } else {
            &[]
        };
        self.decode_record(ptr, access, bytes, consume)
    }

    fn decode_record<T>(
        &self,
        ptr: u64,
        access: RecordAccess,
        bytes: &[u8],
        consume: impl FnOnce(&[u8], Record, Option<&[u8]>) -> Result<T>,
    ) -> Result<T> {
        use crate::utils::FieldError::InvalidOperation;
        let read = |offset: usize, len: usize| -> Result<std::borrow::Cow<'_, [u8]>> {
            if let Some(b) = bytes.get(offset..offset + len) {
                Ok(std::borrow::Cow::Borrowed(b))
            } else {
                Ok(std::borrow::Cow::Owned(
                    self.read(ptr + offset as u64, len)?,
                ))
            }
        };
        let h = read(0, 7)?;
        if access != RecordAccess::Index && h[0] > 1 {
            return Err(InvalidOperation.into());
        }
        check(h[0] <= 1, "record protocol")?;
        let key_len = pointer(&h[1..3]) as usize;
        let n = pointer(&h[3..]);
        let size = if n & 0x80000000 != 0 {
            None
        } else {
            Some(n as usize)
        };
        let start = ptr + 7 + 4 * h[0] as u64;
        let offset = start + key_len as u64;
        if access != RecordAccess::Index && offset > self.end() {
            return Err(InvalidOperation.into());
        }
        if h[0] == 1 && access != RecordAccess::Net8Link {
            let cap = pointer(&read(7, 4)?);
            check(
                cap >= size.unwrap_or(0) as u64
                    && (access != RecordAccess::Index || offset + cap <= self.end()),
                "invalid reserved length",
            )?;
        }
        if access == RecordAccess::Index {
            check(
                offset + size.unwrap_or(0) as u64 <= self.end(),
                "truncated record",
            )?;
        }
        // Only offer bytes that are already available with the key. Never
        // fetch the next page or an uncommitted patch speculatively.
        let i = (offset - ptr) as usize;
        let resident = size.and_then(|n| bytes.get(i..i + n));
        consume(
            &read((start - ptr) as usize, key_len)?,
            Record { ptr, offset, size },
            resident,
        )
    }
    pub fn load(&self, root: &[u8]) -> Result<Index> {
        codec::load(root, 5, |p, n| self.read(p, n), |p| self.record(p))
    }
    /// Resolve the previous slot's addresses in this version. The count
    /// belongs to the validated old root, not to the current node bytes.
    pub fn relocated_index(&self, previous: Option<&Table>, root: &[u8]) -> Result<(Index, usize)> {
        let count = match previous {
            Some(old) => old.load(root)?.len(),
            None => usize::try_from(crate::disk_trie::Tree::nested(root, self.end())?.count)
                .map_err(|_| invalid("nested count overflow"))?,
        };
        let (index, _) = codec::walk(root, 5, |p, n| self.read(p, n), |p| self.record(p))?;
        Ok((index, count))
    }
    pub fn root(&mut self, index: &Index) -> Result<[u8; 64]> {
        codec::build(index, 5, |b| self.append(b))
    }
    /// State is locked, new readers are excluded and the draft is no longer
    /// registered. Check both table handles and detached clones of their
    /// shared snapshot. An older reader still needs its own preimages.
    pub(crate) fn readers(current: &Arc<Self>, draft: &Arc<Self>) -> Readers {
        if Arc::strong_count(current) != 1 || Arc::strong_count(draft) != 1 {
            return Readers::All;
        }
        let Some(disk) = &draft.disk else {
            return Readers::All;
        };
        if Arc::strong_count(disk) == 2 {
            return Readers::None;
        }
        if !disk.is_remote()
            && let (Some(a), Some(b)) = (&current.snapshot, &draft.snapshot)
            && Arc::ptr_eq(a, b)
            && Arc::strong_count(a) == 2
        {
            return Readers::Except(Arc::downgrade(a));
        }
        Readers::All
    }

    pub fn prepare(&mut self, readers: Readers) -> Result<()> {
        let reuse = matches!(readers, Readers::None);
        let append_only = std::mem::take(&mut self.append_only);
        if let Some(d) = self.disk.clone() {
            let root = if let Some(mut tree) = self.tree.take() {
                let result = tree.persist(self, reuse, append_only);
                self.tree = Some(tree);
                result?
            } else {
                let index = self.index.clone();
                self.root(&index)?
            };
            self.prepare_root(&d, &root, readers)?;
        } else {
            self.publish_memory_root(append_only);
        }
        Ok(())
    }
    pub(crate) fn prepare_root(
        &mut self,
        d: &Disk,
        root: &[u8; 64],
        readers: Readers,
    ) -> Result<()> {
        let Tail::Flat(bytes) = self.tail.as_ref() else {
            return Err(invalid("memory pages in disk table"));
        };
        d.prepare(
            self.base,
            self.stream.as_deref(),
            |out| {
                if let Some(prefix) = &self.prefix {
                    prefix.copy_to(out)?;
                }
                out.write_all(bytes)
            },
            root,
            &self.patches,
            readers,
        )?;
        self.base = self.end();
        self.snapshot = Some(d.snapshot(self.base)?);
        self.stream = None;
        self.prefix = None;
        self.tail = Arc::default();
        self.patches = Arc::default();
        Ok(())
    }
    // Use the committed version, never the draft's tree or its end offset.
    // Published snapshots keep their old end, even if prepare appended data.
    pub(crate) fn abort_prepare(&self, prepared: bool) -> Result<Option<Self>> {
        let Some(disk) = &self.disk else {
            return Ok(None);
        };
        let end = disk.abort_prepare(self.base, prepared)?;
        if end == self.base {
            return Ok(None);
        }
        let mut current = self.clone();
        current.base = end;
        current.snapshot = Some(disk.snapshot(end)?);
        Ok(Some(current))
    }
    pub fn finish(&self) -> Result<()> {
        if let Some(d) = &self.disk {
            d.finish()?;
        }
        Ok(())
    }
    pub fn save(&mut self) -> Result<()> {
        self.prepare(Readers::All)?;
        self.finish()
    }
    pub(crate) fn reset_local_journal(&mut self) -> Result<()> {
        let disk = self
            .disk
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or_else(|| invalid("journal requires exclusive local storage"))?;
        disk.reset_local_journal(self.base)?;
        self.base = 64;
        self.snapshot = Some(disk.snapshot(self.base)?);
        self.index = Arc::default();
        self.prefix = None;
        self.tail = Arc::default();
        self.patches = Arc::default();
        Ok(())
    }
    pub fn get(&self, k: &[u8]) -> Result<Option<Vec<u8>>> {
        match self.lookup(k)? {
            Some(r) => self.value(r),
            None => Ok(None),
        }
    }
    pub fn block(&self, addr: &[u8; 16]) -> Result<Vec<u8>> {
        let (off, n) = crate::storage::block_fields(addr)?;
        self.read(off, n)
    }
    /// A null block can retain an allocation. Validate the whole reservation
    /// before using it again, including a null block that has no bytes to read.
    pub fn block_reservation(&self, addr: &[u8; 16]) -> Result<(u64, u64)> {
        let Some(block) = crate::storage::block_descriptor(addr, 5)? else {
            return Ok((0, 0));
        };
        check(
            block.offset + block.capacity <= self.end(),
            "invalid block capacity",
        )?;
        Ok((block.offset, block.capacity))
    }
    pub fn nullable_block(&self, addr: &[u8; 16]) -> Result<Option<Vec<u8>>> {
        if addr[12] & 128 != 0 || addr[..8] == [0; 8] {
            self.block_reservation(addr)?;
            return Ok(None);
        }
        self.block(addr).map(Some)
    }
    pub fn nullable_fixed(&self, addr: &[u8; 16]) -> Result<Option<Vec<u8>>> {
        let Some(link) = self.nullable_block(addr)? else {
            return Ok(None);
        };
        self.nullable_block(&array(&link)?)
    }
    pub fn fixed(&self, addr: &[u8; 16]) -> Result<Vec<u8>> {
        self.block(&array(&self.block(addr)?)?)
    }
}
