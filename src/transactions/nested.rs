//! A nested root occupies a 64-byte slot in the parent value. Descendants
//! share the primary table's address space and transaction.
use super::*;
use crate::{
    disk_trie::{PointCache, PointPath, Tree},
    invalid,
};
use std::{collections::HashSet, sync::Mutex};
type Steps = Vec<(Vec<u8>, u32)>;
type Baseline = (Arc<Table>, Steps);

// A read of one root must not copy all of the parent's sibling slots.
pub(super) fn slot_bytes(t: &Table, record: Option<Record>, slot: u32) -> Result<Option<Vec<u8>>> {
    let Some(pos) = nested_offset(slot) else {
        return Ok(None);
    };
    let Some(r) = record.filter(|r| r.size.is_some_and(|len| len >= pos + 64)) else {
        return Ok(None);
    };
    t.read(r.offset + pos as u64, 64).map(Some)
}
pub(super) fn nested(t: &Table, k: &[u8], slot: u32) -> Result<Root> {
    Root::read(t, slot_bytes(t, t.lookup(k)?, slot)?)
}
#[derive(Clone, Default)]
pub(super) enum Root {
    #[default]
    Absent,
    Physical(Arc<Tree>),
    Local(Arc<Index>, usize),
}
impl Root {
    fn read(t: &Table, bytes: Option<Vec<u8>>) -> Result<Self> {
        let Some(bytes) = bytes else {
            return Ok(Self::Absent);
        };
        Ok(Self::Physical(Arc::new(Tree::nested(&bytes, t.end())?)))
    }
    fn count(&self) -> usize {
        match self {
            Self::Absent => 0,
            Self::Physical(tree) => tree.count as usize,
            Self::Local(_, n) => *n,
        }
    }
    fn find(&self, t: &Table, key: &[u8]) -> Result<Option<Record>> {
        match self {
            Self::Absent => Ok(None),
            Self::Physical(tree) => tree.find(t, key, |r, _| r),
            Self::Local(index, _) => Ok(index.get(key).copied()),
        }
    }
    fn visit(&self, t: &Table, mut visit: impl FnMut(&[u8], Record) -> Result<()>) -> Result<()> {
        match self {
            Self::Absent => {}
            Self::Physical(tree) => {
                let mut cursor = crate::disk_trie::Cursor::default();
                while let Some(item) =
                    cursor.next_with(t, tree, &Unbounded, &Unbounded, false, |k, r, _| {
                        visit(k, r)
                    })?
                {
                    item?;
                }
            }
            Self::Local(index, _) => {
                for (key, r) in &**index {
                    visit(key, *r)?
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone)]
pub(super) enum Location {
    Keys(Arc<Steps>),
    Address(u64, u32),
}
impl Location {
    pub(super) fn resolve(&self, table: &Arc<Table>, root: &Root) -> Result<(Arc<Table>, Root)> {
        if let Some(successor) = table.successor.get() {
            let t = successor.latest(table.incarnation)?;
            let root = Root::read(&t, self.bytes(&t)?)?;
            return Ok((t, root));
        }
        Ok((table.clone(), root.clone()))
    }
    fn bytes(&self, table: &Table) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Address(ptr, slot) => {
                table.with_record(*ptr, |_, r, _| slot_bytes(table, Some(r), *slot))
            }
            Self::Keys(path) => Self::path_bytes(table, table.live_slot(path)?),
        }
    }
    fn path_bytes(table: &Table, path: &Steps) -> Result<Option<Vec<u8>>> {
        let mut last: Option<Vec<u8>> = None;
        for (i, (key, slot)) in path.iter().enumerate() {
            let r = if i == 0 {
                table.lookup(key)?
            } else if let Some(bytes) = &last {
                let tree = Tree::nested(bytes, table.end())?;
                tree.find(table, key, |r, _| r)?
            } else {
                return Ok(None);
            };
            last = slot_bytes(table, r, *slot)?;
        }
        Ok(last)
    }
}

pub(super) struct NestedCache {
    pub table: std::sync::Weak<Table>,
    pub key: Vec<u8>,
    pub slot: u32,
    pub root: Root,
    pub incarnation: u64,
    pub cache: Arc<PointCache>,
}

pub struct NestedRead<'a> {
    pub values_lazy_loading_is_on: bool,
    table: Arc<Table>,
    root: Root,
    location: Option<Location>,
    points: Arc<Mutex<Option<PointPath>>>,
    pub(super) cache: Arc<PointCache>,
    pinned: bool,
    baseline: Option<Baseline>,
    lifetime: PhantomData<&'a ()>,
}
impl<'a> NestedRead<'a> {
    fn new(table: Arc<Table>, root: Root, location: Option<Location>, pinned: bool) -> Self {
        Self {
            table,
            location: location.filter(|_| matches!(root, Root::Physical(_)) && !pinned),
            root,
            pinned,
            points: Default::default(),
            cache: Default::default(),
            values_lazy_loading_is_on: true,
            baseline: None,
            lifetime: PhantomData,
        }
    }
    pub(super) fn by_key(
        mut table: Arc<Table>,
        mut root: Root,
        key: Vec<u8>,
        slot: u32,
        baseline: Option<Arc<Table>>,
    ) -> Result<Self> {
        let path = vec![(key, slot)];
        if let Some(previous) = baseline {
            let mut view = Self::new(table, root, None, true);
            view.baseline = Some((previous, path));
            return Ok(view);
        }
        if !matches!(root, Root::Physical(_)) {
            return Ok(Self::new(table, root, None, false));
        }
        let watch = table.watch_slot(path);
        // If publication already visited the registry while the reader
        // opened the slot, bind to the current root before returning it.
        if let Some(successor) = table.successor.get() {
            table = successor.latest(table.incarnation)?;
            let path = table.live_slot(&watch)?;
            root = nested(&table, &path[0].0, slot)?;
        }
        Ok(Self::new(table, root, Some(Location::Keys(watch)), false))
    }
    pub(super) fn relocated(
        table: Arc<Table>,
        previous: Option<&Table>,
        r: Record,
        slot: u32,
    ) -> Result<Self> {
        let Some(bytes) = slot_bytes(previous.unwrap_or(&table), Some(r), slot)? else {
            return Ok(Self::new(table, Root::default(), None, false));
        };
        let (index, count) = table.relocated_index(previous, &bytes)?;
        let root = Root::Local(Arc::new(index), count);
        Ok(Self::new(table, root, None, false))
    }
    pub(crate) fn from_record(
        table: Arc<Table>,
        record: Option<Record>,
        slot: u32,
    ) -> Result<Self> {
        Self::from_row(table, record, slot, true)
    }
    pub(super) fn from_row(
        table: Arc<Table>,
        record: Option<Record>,
        slot: u32,
        pinned: bool,
    ) -> Result<Self> {
        let mut view = Self::at_address(table, record, slot, pinned)?;
        if let Some(Location::Address(ptr, _)) = &view.location {
            let (key, _) = view.table.record(*ptr)?;
            if view.table.lookup(&key)?.is_some_and(|r| r.ptr == *ptr) {
                let path = view.table.watch_slot(vec![(key, slot)]);
                view.location = Some(Location::Keys(path));
            }
        }
        Ok(view)
    }
    fn at_address(
        table: Arc<Table>,
        record: Option<Record>,
        slot: u32,
        pinned: bool,
    ) -> Result<Self> {
        let root = Root::read(&table, slot_bytes(&table, record, slot)?)?;
        Ok(Self::new(
            table,
            root,
            record.map(|r| Location::Address(r.ptr, slot)),
            pinned,
        ))
    }
    /// Keep the index and all subsequent row reads at the version
    /// captured on opening this handle, including descendant slots.
    pub fn pin_snapshot(mut self) -> Self {
        // A live lookup can already have crossed a publication. Keep the
        // opening root, but never carry its mixed path into a snapshot.
        self.points = Default::default();
        self.cache = Default::default();
        self.location = None;
        self.pinned = true;
        self
    }
    fn latest(&self) -> Result<Option<Arc<Table>>> {
        if self.location.is_none() {
            return Ok(None);
        }
        let latest = self
            .table
            .successor
            .get()
            .map(|s| s.latest(self.table.incarnation))
            .transpose()?;
        if let (Some(t), Some(Location::Keys(path))) = (&latest, &self.location) {
            t.live_slot(path)?;
        }
        Ok(latest)
    }
    fn current(&self) -> Result<(Arc<Table>, Root)> {
        if let Some(location) = &self.location {
            return location.resolve(&self.table, &self.root);
        }
        Ok((self.table.clone(), self.root.clone()))
    }
    /// Stream keys from the opening view without decoding their values.
    pub(crate) fn visit_keys(&self, mut visit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.root.visit(&self.table, |k, _| visit(k))
    }
    /// Measure this root's shared point cache, excluding the previous
    /// path, page cache, scans and retained snapshots.
    pub fn point_cache_usage(&self) -> Result<crate::NestedCacheUsage> {
        self.cache.usage()
    }
    /// Check every branch and the record count, including empty slots.
    pub fn validate(&self) -> Result<()> {
        let (table, root) = self.current()?;
        let mut count = 0usize;
        root.visit(&table, |_, _| {
            count += 1;
            Ok(())
        })?;
        check(count == root.count(), "incorrect nested root count")
    }
    /// Return the committed count or report an inaccessible root.
    pub fn try_count(&self) -> Result<usize> {
        if let (Some(t), Some(location)) = (self.latest()?, &self.location) {
            let Some(bytes) = location.bytes(&t)? else {
                return Ok(0);
            };
            return usize::try_from(Tree::nested(&bytes, t.end())?.count)
                .map_err(|_| invalid("nested count overflow"));
        }
        Ok(self.root.count())
    }
    /// For an unavailable newer version retain the opening count.
    /// Use try_count when the storage error must be reported.
    pub fn count(&self) -> usize {
        self.try_count().unwrap_or(self.root.count())
    }
    pub fn select<V: Decode>(&self, key: impl Key) -> Result<Option<V>> {
        self.select_row::<_, V>(key)?.value()
    }
    fn lookup(&self, key: &[u8]) -> Result<(Arc<Table>, Option<Record>)> {
        if self.location.is_none()
            && !matches!(&self.root,Root::Physical(tree) if !tree.is_staged())
        {
            return Ok((self.table.clone(), self.root.find(&self.table, key)?));
        }
        let mut point = self
            .points
            .lock()
            .map_err(|_| invalid("nested read path poisoned"))?;
        let t = self.latest()?.unwrap_or_else(|| self.table.clone());
        if let Some(path) = point.as_mut()
            && path.belongs_to(&t)
        {
            let record = path.find(&t, key)?;
            return Ok((t, record));
        }
        // Resolve the slot against the same publication used for the lookup.
        // A writer may have moved the parent to add another slot.
        *point = None;
        let root = match &self.location {
            Some(location) if !Arc::ptr_eq(&self.table, &t) => Root::read(&t, location.bytes(&t)?)?,
            _ => self.root.clone(),
        };
        let Root::Physical(tree) = root else {
            return Ok((t, None));
        };
        let mut path = PointPath::new(&tree, &t, self.cache.clone(), self.pinned)?;
        let record = path.find(&t, key)?;
        *point = Some(path);
        Ok((t, record))
    }
    fn row<K, V: Decode>(&self, key: K, t: Arc<Table>, r: Option<Record>) -> Result<Row<'a, K, V>> {
        let mut row = Row::new(None, key, t, r);
        row.pinned = self.pinned;
        row.load_if(!self.values_lazy_loading_is_on)
    }
    pub fn select_row<K: Key, V: Decode>(&self, key: K) -> Result<Row<'a, K, V>> {
        if key.is_null_key() {
            return self.row(key, self.table.clone(), None);
        }
        let (table, r) = self.lookup(&key.key_bytes(&mut [0u8; 16])?)?;
        self.row(key, table, r)
    }
    pub fn select_direct<K: Decode, V: Decode>(&self, ptr: Pointer) -> Result<Row<'a, K, V>> {
        let table = self.latest()?.unwrap_or_else(|| self.table.clone());
        direct::read(
            table,
            ptr,
            RecordAccess::Direct,
            self.pinned,
            self.values_lazy_loading_is_on,
        )
    }
    /// Read a 1.144 link using this nested table's own loading mode.
    pub fn select_direct_net8<K: Decode, V: Decode>(
        &self,
        link: Option<&[u8]>,
    ) -> Result<Option<Net8DirectSelection<'a, K, V>>> {
        if matches!(self.root, Root::Absent) {
            return Ok(None);
        }
        direct::link(link, |ptr| {
            let table = self.latest()?.unwrap_or_else(|| self.table.clone());
            direct::read(
                table,
                ptr,
                RecordAccess::Net8Link,
                self.pinned,
                self.values_lazy_loading_is_on,
            )
        })
    }
    /// Replay 1.143 on a disposable fixture, including unconditionally
    /// lazy reads and historical link folding.
    pub fn select_direct_replay_net8<K: Decode, V: Decode>(
        &self,
        link: Option<&[u8]>,
    ) -> Result<Option<Net8DirectSelection<'a, K, V>>> {
        if matches!(self.root, Root::Absent) {
            return Ok(None);
        }
        replay_direct_link(
            link,
            || Ok(()),
            |ptr| {
                let table = self.latest()?.unwrap_or_else(|| self.table.clone());
                let mode = if self.baseline.is_some() {
                    direct::Mode::NestedDraft
                } else {
                    direct::Mode::NestedCommitted
                };
                direct::select(table, ptr, mode, self.pinned)
            },
        )
    }
    pub(super) fn absent(table: Arc<Table>, lazy: bool) -> Self {
        let mut view = Self::new(table, Root::Absent, None, true);
        view.values_lazy_loading_is_on = lazy;
        view
    }
    // A row-derived first-level handle has a record pointer. Resolve its
    // identity against its opening table, never against a replacement row.
    fn policy_path<'b>(
        &'b self,
        version: &'b Table,
    ) -> Result<Option<std::borrow::Cow<'b, Steps>>> {
        use std::borrow::Cow;
        if matches!(self.root, Root::Absent) {
            return Ok(None);
        }
        if let Some((_, path)) = &self.baseline {
            return Ok(Some(Cow::Borrowed(path)));
        }
        match &self.location {
            Some(Location::Keys(path)) => Ok(version.live_slot(path).ok().map(Cow::Borrowed)),
            Some(Location::Address(ptr, slot)) => {
                let (key, _) = self.table.record(*ptr)?;
                Ok(self
                    .table
                    .lookup(&key)?
                    .is_some_and(|r| r.ptr == *ptr)
                    .then(|| Cow::Owned(vec![(key, *slot)])))
            }
            None => Ok(None),
        }
    }
    /// Retain a slot handle across commit or rollback. An
    /// absent table or detached snapshot owns no coordinator entry.
    pub fn into_handle(self) -> Result<Option<Net8NestedHandle>> {
        self.retain_slot(true)
    }
    fn retain_slot(self, ancestors: bool) -> Result<Option<Net8NestedHandle>> {
        let current = match (&self.location, self.table.successor.get()) {
            (Some(Location::Keys(_)), Some(s)) => s.latest(self.table.incarnation)?,
            _ => self.table.clone(),
        };
        let Some(path) = self.policy_path(&current)? else {
            return Ok(None);
        };
        let (_, lease) = current.nested_policy(&path, true);
        Ok(lease.map(|mut lease| {
            if ancestors {
                lease.retain_ancestors();
            }
            Net8NestedHandle {
                lease,
                owner: PhantomData,
            }
        }))
    }
    /// Explicit CloseTable or Dispose for an open read view.
    pub fn close_table(self) -> Result<()> {
        drop(self.retain_slot(false)?);
        Ok(())
    }
    /// A missing slot is a no-op. An existing slot needs a writable handle.
    pub fn technical_set_table_overwrite_is_not_allowed(&self) -> Result<()> {
        crate::exceptions::DBreezeErrorCode::ReadOnlyNestedTable
            .require(matches!(self.root, Root::Absent))
    }
    /// Read an existing slot without converting a key for an absent parent.
    pub fn get_table_net8(&self, key: impl Key, slot: u32) -> Result<Self> {
        self.get_table(key, slot)
    }
    pub fn get_table(&self, key: impl Key, slot: u32) -> Result<Self> {
        if matches!(self.root, Root::Absent) || nested_offset(slot).is_none() {
            return Ok(Self::absent(self.table.clone(), true));
        }
        let Some(k) = key.encode_optional_key()? else {
            return Ok(Self::absent(self.table.clone(), true));
        };
        loop {
            let (table, root) = self.current()?;
            let record = root.find(&table, &k)?;
            let mut sub = Self::at_address(table, record, slot, self.pinned)?;
            if let Some((table, path)) = &self.baseline {
                let mut steps = path.clone();
                steps.push((k, slot));
                sub.baseline = Some((table.clone(), steps));
            } else if matches!(sub.root, Root::Physical(_))
                && let Some(Location::Keys(path)) = &self.location
            {
                let mut steps = sub.table.live_slot(path)?.clone();
                steps.push((k.clone(), slot));
                let watch = sub.table.watch_slot(steps);
                if sub.table.successor.get().is_some() {
                    continue;
                }
                sub.location = Some(Location::Keys(watch));
            }
            return Ok(sub);
        }
    }
    pub fn committed(&self) -> Result<Self> {
        let mut view = if let Some((table, path)) = &self.baseline {
            let bytes = Location::path_bytes(table, path)?;
            Self::new(table.clone(), Root::read(table, bytes)?, None, true)
        } else {
            let mut copy = Self::new(
                self.table.clone(),
                self.root.clone(),
                self.location.clone(),
                self.pinned,
            );
            copy.points = self.points.clone();
            copy.cache = self.cache.clone();
            copy
        };
        view.values_lazy_loading_is_on = self.values_lazy_loading_is_on;
        Ok(view)
    }
    pub fn scan<K: Decode, V: Decode>(&self, mut scan: Scan) -> Rows<'a, K, V> {
        scan.prefetch |= !self.values_lazy_loading_is_on;
        scan.pinned |= self.pinned;
        if !scan.pinned
            && let Some(location) = &self.location
        {
            return Rows::with_source(RowSource::Child(
                self.table.clone(),
                self.root.clone(),
                location.clone(),
                scan,
            ));
        }
        let result = if (scan.committed || scan.scoped) && self.baseline.is_some() {
            self.committed().and_then(|view| view.current())
        } else {
            self.current()
        };
        Rows::with_source(match result {
            Ok((t, root)) => RowSource::Active(ActiveRows::from_child(t, root, scan)),
            Err(e) => RowSource::Failed(e),
        })
    }
    pub fn min<K: Decode, V: Decode + 'a>(&self) -> Result<Option<Row<'a, K, V>>> {
        // Min and Max in DBreeze.Net8 capture the original value. Pin the
        // bytes here while retaining the caller's choice of eager decoding.
        self.scan(Scan::default().pin_snapshot()).extreme()
    }
    pub fn max<K: Decode, V: Decode + 'a>(&self) -> Result<Option<Row<'a, K, V>>> {
        self.scan(Scan::default().backward().pin_snapshot())
            .extreme()
    }
    pub fn select_data_block(&self, ptr: BlockAddress) -> Result<Vec<u8>> {
        self.latest()?.as_ref().unwrap_or(&self.table).block(&ptr)
    }
    /// A missing child has no CLR backing trie.
    pub fn select_data_block_net8(&self, addr: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        let (table, root) = self.current()?;
        if matches!(root, Root::Absent) {
            return Err(crate::utils::FieldError::NullReference.into());
        }
        block_net8::read(&table, addr)
    }
    pub fn select_nullable_data_block(&self, ptr: BlockAddress) -> Result<Option<Vec<u8>>> {
        self.latest()?
            .as_ref()
            .unwrap_or(&self.table)
            .nullable_block(&ptr)
    }
    pub fn select_dictionary<K: Decode + Ord, V: Decode>(&self) -> Result<BTreeMap<K, Option<V>>> {
        let (table, root) = self.current()?;
        let mut result = BTreeMap::new();
        root.visit(&table, |k, r| {
            result.insert(
                K::decode(k)?,
                table.value(r)?.as_deref().map(V::decode).transpose()?,
            );
            Ok(())
        })?;
        Ok(result)
    }
    /// Use the same defaults and key checks as CLR Dictionary.Add.
    pub fn select_dictionary_net8<
        K: crate::data_types::FromDbValue,
        V: crate::data_types::FromDbValue,
    >(
        &self,
    ) -> Result<BTreeMap<K::Output, V::Output>>
    where
        K::Output: Ord + Key,
    {
        net8_dictionary::<K, V>(self.scan(Scan::default().pin_snapshot()))
    }
    /// Select a hash set with the CLR's null and default conversions.
    pub fn select_hash_set_net8<K: crate::data_types::FromDbValue>(
        &self,
    ) -> Result<HashSet<K::Output>>
    where
        K::Output: Eq + std::hash::Hash,
    {
        net8_set::<K>(self.scan(Scan::default().pin_snapshot()))
    }
    pub fn select_hash_set<K: Decode + Eq + std::hash::Hash>(&self) -> Result<HashSet<K>> {
        let (table, root) = self.current()?;
        let mut result = HashSet::new();
        root.visit(&table, |k, _| {
            result.insert(K::decode(k)?);
            Ok(())
        })?;
        Ok(result)
    }
}

// A growing slot or append-only parent needs a new complete value.
// Otherwise only the 64-byte slot belongs to this edit.
enum Parent {
    Slot { offset: u64, root: [u8; 64] },
    Whole { pos: usize, bytes: Vec<u8> },
}
impl Parent {
    fn open(t: &Table, record: Option<Record>, slot: u32, append: bool) -> Result<(Self, bool)> {
        let pos = nested_write_offset(slot)?;
        let new = record.and_then(|r| r.size).unwrap_or_default() < pos + 64;
        if !new && !append {
            let offset = record.unwrap().offset + pos as u64;
            let root = t.read(offset, 64)?.try_into().unwrap();
            return Ok((Self::Slot { offset, root }, false));
        }
        let mut bytes = record
            .map(|r| t.value(r))
            .transpose()?
            .flatten()
            .unwrap_or_default();
        if new {
            // A short value can overlap the requested slot. It has no
            // complete root here. Keep the prefix and initialize all 64
            // bytes of this slot, including any previous payload.
            bytes.truncate(pos);
            bytes.resize(pos + 64, 0);
        }
        Ok((Self::Whole { pos, bytes }, new))
    }
    fn root(&self) -> &[u8] {
        match self {
            Self::Slot { root, .. } => root,
            Self::Whole { pos, bytes } => &bytes[*pos..*pos + 64],
        }
    }
    fn update(&mut self, t: &mut Table, next: [u8; 64]) -> Result<bool> {
        if self.root() == next {
            return Ok(false);
        }
        match self {
            Self::Slot { offset, root } => {
                t.patch_root(*offset, &next)?;
                *root = next;
                Ok(false)
            }
            Self::Whole { pos, bytes } => {
                bytes[*pos..*pos + 64].copy_from_slice(&next);
                Ok(true)
            }
        }
    }
    fn write(&mut self, append: bool, put: impl FnOnce(&[u8]) -> Result<Record>) -> Result<()> {
        let Self::Whole { pos, bytes } = self else {
            return Err(invalid("unexpected parent slot"));
        };
        let record = put(bytes)?;
        if !append {
            *self = Self::Slot {
                offset: record.offset + *pos as u64,
                root: bytes[*pos..*pos + 64].try_into().unwrap(),
            };
        }
        Ok(())
    }
}

struct State {
    tree: Tree,
    key: Vec<u8>,
    parent: Parent,
    slot: u32,
    append_only: bool,
}
impl State {
    fn remove(&mut self, table: &mut Table, key: &[u8], parent: Option<&Steps>) -> Result<bool> {
        let old = self.tree.replace_link(table, key, None)?;
        if let Some(record) = old {
            table.note_removal(record.ptr, Some(self.slot));
            if let Some(path) = parent
                && record.may_contain_slots()
            {
                table.detach_slots(path, Some(key));
            }
        }
        Ok(old.is_some())
    }
    fn put(
        &mut self,
        table: &mut Table,
        key: &[u8],
        value: Option<&[u8]>,
        parent: &Steps,
    ) -> Result<InsertResult> {
        if !self.append_only
            && let Some(rec) = self.tree.insert_nested_vacant(table, key, value)?
        {
            return Ok(InsertResult {
                pointer: rec.ptr.to_be_bytes(),
                was_updated: false,
            });
        }
        let prev = self.tree.find(table, key, |r, _| r)?;
        let (rec, was_updated) = self.upsert_record(table, key, value, prev, !self.append_only)?;
        if prev.is_some_and(|r| r.may_contain_slots()) {
            table.detach_slots(parent, Some(key));
        }
        Ok(InsertResult {
            pointer: rec.ptr.to_be_bytes(),
            was_updated,
        })
    }
    fn upsert(
        &mut self,
        table: &mut Table,
        key: &[u8],
        value: Option<&[u8]>,
    ) -> Result<(Record, bool)> {
        let prev = self.tree.find(table, key, |r, _| r)?;
        self.upsert_record(table, key, value, prev, !self.append_only)
    }
    fn upsert_record(
        &mut self,
        table: &mut Table,
        key: &[u8],
        value: Option<&[u8]>,
        prev: Option<Record>,
        reuse: bool,
    ) -> Result<(Record, bool)> {
        let rec = match prev {
            Some(old) if reuse => table.rewrite_record(key, value, old)?,
            _ => table.write_record(key, value)?,
        };
        if prev.is_none_or(|old| old.ptr != rec.ptr) {
            let found = self.tree.change(table, key, Some(rec.ptr))?;
            check(found == prev.is_some(), "inconsistent nested key")?;
            if let Some(old) = prev {
                table.note_displaced(old.ptr, Some(self.slot));
            }
        } else {
            table.note_child_rewrite(rec.ptr);
        }
        Ok((rec, prev.is_some()))
    }
}
/// Retain the lifetime of an explicitly open .NET nested table across
/// transaction boundaries without holding a writable view or data.
#[must_use = "Dropping the last handle releases its overwrite restriction"]
pub struct Net8NestedHandle {
    lease: Box<crate::liana_trie::PolicyLease>,
    owner: PhantomData<Rc<()>>,
}
impl Net8NestedHandle {
    /// Equivalent to disposing this retained handle.
    pub fn close_table(self) {}
}

pub struct NestedTable<'a> {
    lease: Option<Net8NestedHandle>,
    pub values_lazy_loading_is_on: bool,
    table: &'a Draft,
    owner: PhantomData<Rc<()>>,
    state: State,
    ancestors: Vec<&'a mut State>,
    baseline: Baseline,
}
impl<'a> NestedTable<'a> {
    pub(super) fn open(
        table: &'a Draft,
        key: Vec<u8>,
        slot: u32,
        committed: Arc<Table>,
    ) -> Result<Self> {
        // Opening a writable slot counts as a tree edit in 1.147, even
        // for an existing slot. Release the draft lock before reading.
        let view = table.edit().state.table.clone();
        let record = view.lookup(&key)?;
        drop(view);
        let baseline = (committed, vec![(key.clone(), slot)]);
        Self::build(table, key, slot, record, Vec::new(), baseline)
    }
    fn build(
        table: &'a Draft,
        key: Vec<u8>,
        slot: u32,
        record: Option<Record>,
        ancestors: Vec<&'a mut State>,
        baseline: Baseline,
    ) -> Result<Self> {
        let view = table.snapshot();
        let append = ancestors.last().map_or(view.append_only, |p| p.append_only);
        let (parent, new) = Parent::open(&view, record, slot, append)?;
        let tree = Tree::nested(parent.root(), view.end())?;
        let track_slot = ancestors.is_empty() && view.track_slot_open(slot);
        let (append_only, lease) = view.nested_policy(&baseline.1, false);
        let state = State {
            tree,
            key,
            parent,
            slot,
            append_only,
        };
        drop(view);
        if track_slot {
            table.edit().note_slot_open(slot);
        }
        let mut handle = Self {
            lease: lease.map(|lease| Net8NestedHandle {
                lease,
                owner: PhantomData,
            }),
            table,
            values_lazy_loading_is_on: true,
            owner: PhantomData,
            state,
            ancestors,
            baseline,
        };
        if new {
            if handle.ancestors.is_empty()
                && let Some(previous) = record
            {
                let mut edit = table.edit();
                let old_roots =
                    edit.displaced_roots(&handle.baseline.0, &handle.state.key, previous)?;
                handle.flush_into(&mut edit)?;
                if !old_roots.is_empty()
                    && edit
                        .lookup(&handle.state.key)?
                        .is_some_and(|r| r.ptr != previous.ptr)
                {
                    for (offset, bytes) in old_roots {
                        edit.patch_payload(offset, &bytes)?;
                    }
                }
            } else {
                handle.flush()?;
            }
        }
        Ok(handle)
    }
    // A child handle borrows the entire chain exclusively. Propagate its
    // slot to each ancestor before returning, preserving all sibling slots.
    fn flush(&mut self) -> Result<()> {
        self.flush_into(&mut self.table.edit())
    }
    fn flush_into(&mut self, table: &mut Table) -> Result<()> {
        let deeper = !self.ancestors.is_empty();
        let mut next: Option<&mut State> = None;
        let primary = self.ancestors.len();
        for (depth, s) in std::iter::once(&mut self.state)
            .chain(self.ancestors.iter_mut().rev().map(|a| &mut **a))
            .enumerate()
        {
            if let Some(child) = next {
                child.parent.write(s.append_only, |bytes| {
                    s.upsert(table, &child.key, Some(bytes)).map(|(r, _)| r)
                })?;
            }
            let root = s.tree.persist(table, true, s.append_only)?;
            table.note_child_write(s.slot, s.append_only, deeper);
            if depth == primary
                && let Parent::Slot {
                    offset,
                    root: prior,
                } = &s.parent
                && prior != &root
                && *offset + 64 <= self.baseline.0.end()
            {
                table.note_root_edit(*offset);
            }
            if !s.parent.update(table, root)? {
                return Ok(());
            }
            next = Some(s);
        }
        let child = next.unwrap();
        child.parent.write(table.append_only, |bytes| {
            table.put(child.key.clone(), Some(bytes))
        })
    }
    pub fn get_table_net8(&mut self, key: impl Key, slot: u32) -> Result<NestedTable<'_>> {
        self.get_table(key, slot)
    }
    /// Historical 1.143 only. A null key resets this root without undoing
    /// in-place edits. Use disposable files and roll back after an error.
    pub fn get_table_replay_net8(&mut self, key: impl Key, slot: u32) -> Result<NestedTable<'_>> {
        if key.is_null_key() {
            let bytes = Location::path_bytes(&self.baseline.0, &self.baseline.1)?;
            self.state.tree = Tree::nested(
                bytes.as_deref().unwrap_or(&[0; 64]),
                self.table.snapshot().end(),
            )?;
            self.flush()?;
            return Err(crate::utils::FieldError::NullReference.into());
        }
        self.get_table(key, slot % (1 << 26))
    }
    pub fn get_table(&mut self, key: impl Key, slot: u32) -> Result<NestedTable<'_>> {
        nested_write_offset(slot)?;
        let k = nested_write_key(key)?;
        let record = self.state.tree.find(&self.table.snapshot(), &k, |r, _| r)?;
        let mut ancestors: Vec<_> = self.ancestors.iter_mut().map(|p| &mut **p).collect();
        ancestors.push(&mut self.state);
        let mut baseline = self.baseline.clone();
        baseline.1.push((k.clone(), slot));
        NestedTable::build(self.table, k, slot, record, ancestors, baseline)
    }
    pub fn as_read(&self) -> NestedRead<'_> {
        let root = Root::Physical(Arc::new(self.state.tree.clone()));
        let mut view = NestedRead::new(self.table.snapshot(), root, None, true);
        view.values_lazy_loading_is_on = self.values_lazy_loading_is_on;
        view.baseline = Some(self.baseline.clone());
        view
    }
    pub fn count(&self) -> usize {
        self.state.tree.count as usize
    }
    /// End the write borrow but keep a .NET-style open handle. The last
    /// handle to close releases this slot's overwrite restriction.
    pub fn into_handle(self) -> Net8NestedHandle {
        let mut handle = self.own_slot();
        handle.lease.retain_ancestors();
        handle
    }
    fn own_slot(self) -> Net8NestedHandle {
        self.lease.unwrap_or_else(|| {
            let (_, lease) = self.table.snapshot().nested_policy(&self.baseline.1, true);
            Net8NestedHandle {
                lease: lease.expect("retained slot"),
                owner: PhantomData,
            }
        })
    }
    /// Explicitly close this nested table like CloseTable or Dispose.
    /// Without explicit lifetime management the native API keeps the
    /// overwrite setting until the owning transaction is dropped.
    pub fn close_table(self) {
        if self.lease.is_some() || self.state.append_only {
            drop(self.own_slot())
        }
    }
    pub fn technical_set_table_overwrite_is_not_allowed(&mut self) {
        self.table.snapshot().disallow_overwrite(&self.baseline.1);
        self.state.append_only = true;
    }
    pub fn insert(&mut self, key: impl Key, value: impl Encode) -> Result<()> {
        self.insert_or_skip(key, value, false).map(|_| ())
    }
    pub fn insert_or_skip(
        &mut self,
        key: impl Key,
        value: impl Encode,
        dont_update: bool,
    ) -> Result<InsertResult> {
        let mut key_buf = [0; 16];
        let mut value_buf = [0; 16];
        let k = match key.borrowed_bytes(&mut key_buf) {
            Some(bytes) => Cow::Borrowed(bytes),
            None => Cow::Owned(write_key(key)?),
        };
        let value = match value.borrowed_bytes(&mut value_buf) {
            Some(bytes) => Some(Cow::Borrowed(bytes)),
            None => value.encode_value()?.map(Cow::Owned),
        };
        if dont_update
            && let Some(r) = self.state.tree.find(&self.table.snapshot(), &k, |r, _| r)?
        {
            return Ok(InsertResult {
                pointer: r.ptr.to_be_bytes(),
                was_updated: true,
            });
        }
        let mut edit = self.table.edit();
        let changed = edit.child_update(&self.baseline.1, Some(&k), None);
        let result = self
            .state
            .put(&mut edit, &k, value.as_deref(), &self.baseline.1)?;
        self.flush_into(&mut edit)?;
        changed.apply(&mut edit);
        Ok(result)
    }
    /// Report whether the key existed, including when a growing value
    /// requires a new record address (DBreeze.Net8 1.144).
    pub fn insert_part(
        &mut self,
        key: impl Key,
        value: impl Encode,
        start: u32,
    ) -> Result<InsertResult> {
        self.insert_part_with_status(key, value, start)
    }
    /// Writes the same bytes and reports whether the key existed.
    pub fn insert_part_with_status(
        &mut self,
        key: impl Key,
        value: impl Encode,
        start: u32,
    ) -> Result<InsertResult> {
        let k = write_key(key)?;
        let bytes = value.encode_value()?;
        let (bytes, end) = partial_value(&k, bytes, start)?;
        let mut edit = self.table.edit();
        let previous = self.state.tree.find(&edit, &k, |r, _| r)?;
        if !self.state.append_only
            && let Some(r) = previous
            && edit.patch_part(r, start, &bytes)?
        {
            edit.note_child_rewrite(r.ptr);
            edit.note_child_write(
                self.state.slot,
                self.state.append_only,
                !self.ancestors.is_empty(),
            );
            return Ok(InsertResult {
                pointer: r.ptr.to_be_bytes(),
                was_updated: true,
            });
        }
        let mut current = previous
            .map(|r| edit.value(r))
            .transpose()?
            .flatten()
            .unwrap_or_default();
        current.resize(end.max(current.len()), 0);
        current[start as usize..end].copy_from_slice(&bytes);
        let (r, was_updated) = self.state.upsert_record(
            &mut edit,
            &k,
            Some(&current),
            previous,
            !self.state.append_only,
        )?;
        self.flush_into(&mut edit)?;
        Ok(InsertResult {
            pointer: r.ptr.to_be_bytes(),
            was_updated,
        })
    }
    pub fn remove_key(&mut self, key: impl Key) -> Result<bool> {
        let Some(k) = key.encode_optional_key()? else {
            return Ok(false);
        };
        let mut edit = self.table.edit();
        check_parent_key(&k)?;
        if !self.state.remove(&mut edit, &k, Some(&self.baseline.1))? {
            return Ok(false);
        }
        self.flush_into(&mut edit)?;
        edit.child_update(&self.baseline.1, Some(&k), None)
            .apply(&mut edit);
        Ok(true)
    }
    pub fn remove_returning(&mut self, key: impl Key) -> Result<Option<Option<Vec<u8>>>> {
        let Some(k) = key.encode_optional_key()? else {
            return Ok(None);
        };
        check_parent_key(&k)?;
        let Some(rec) = self.state.tree.find(&self.table.snapshot(), &k, |r, _| r)? else {
            return Ok(None);
        };
        let bytes = self.table.snapshot().value(rec)?;
        self.remove_key(k)?;
        Ok(Some(bytes))
    }
    pub fn remove_all_keys(&mut self) -> Result<()> {
        let mut edit = self.table.edit();
        edit.note_memory_clear(Some((self.state.parent.root(), self.state.slot)));
        self.state.tree.clear();
        self.flush_into(&mut edit)?;
        edit.detach_slots(&self.baseline.1, None);
        edit.child_update(&self.baseline.1, None, None)
            .apply(&mut edit);
        Ok(())
    }
    pub fn change_key<K: Key>(&mut self, old: K, new: K) -> Result<Option<Pointer>> {
        self.rename(old, new)
    }
    /// Validate both keys before mutating this slot.
    pub fn change_key_net8<K: Key>(&mut self, old: K, new: K) -> Result<Option<Pointer>> {
        self.rename(old, new)
    }
    fn rename<K: Key>(&mut self, old: K, new: K) -> Result<Option<Pointer>> {
        if old.is_null_key() || new.is_null_key() {
            return Err(crate::exceptions::DBreezeException::from_code(
                crate::exceptions::DBreezeErrorCode::NullKey,
            )?
            .into());
        }
        let k = write_key(old)?;
        let new = write_key(new)?;
        let Some(r) = self.state.tree.find(&self.table.snapshot(), &k, |r, _| r)? else {
            return Ok(None);
        };
        check_parent_key(&new)?;
        let value = self.table.snapshot().value(r)?;
        let mut edit = self.table.edit();
        if k == new {
            let (next, _) =
                self.state
                    .upsert_record(&mut edit, &k, value.as_deref(), Some(r), false)?;
            self.flush_into(&mut edit)?;
            return Ok(Some(next.ptr.to_be_bytes()));
        }
        let changed = edit.child_update(&self.baseline.1, Some(&k), Some(&new));
        let prev = self.state.tree.find(&edit, &new, |r, _| r)?;
        let moved = [Some(r), prev]
            .iter()
            .flatten()
            .any(|r| r.size.is_some_and(|s| s >= 64))
            .then(|| new.clone());
        let (result, _) = self.state.upsert_record(
            &mut edit,
            &new,
            value.as_deref(),
            prev,
            !self.state.append_only,
        )?;
        self.state.remove(&mut edit, &k, None)?;
        self.flush_into(&mut edit)?;
        changed.apply(&mut edit);
        if let Some(dest) = moved {
            edit.rename_slots(&self.baseline.1, k, dest);
        }
        Ok(Some(result.ptr.to_be_bytes()))
    }
    pub fn insert_data_block(
        &mut self,
        initial: Option<BlockAddress>,
        data: impl Encode,
    ) -> Result<BlockAddress> {
        let bytes = data.encode_value()?;
        write_block(
            &mut self.table.edit(),
            initial,
            bytes.as_deref(),
            self.state.append_only,
        )
    }
    pub fn insert_data_block_net8(
        &mut self,
        initial: Option<&[u8]>,
        value: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        block_net8::write(
            &mut self.table.edit(),
            initial,
            value,
            self.state.append_only,
        )
    }
    pub fn select_data_block_net8(&self, addr: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        block_net8::read(&self.table.snapshot(), addr)
    }
    pub fn insert_nullable_data_block(
        &mut self,
        initial: Option<BlockAddress>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        write_block(
            &mut self.table.edit(),
            initial,
            data,
            self.state.append_only,
        )
    }
    pub fn select_nullable_data_block(&self, ptr: BlockAddress) -> Result<Option<Vec<u8>>> {
        self.table.snapshot().nullable_block(&ptr)
    }
    pub fn select_data_block(&self, ptr: BlockAddress) -> Result<Vec<u8>> {
        self.table.snapshot().block(&ptr)
    }
    pub fn select<V: Decode>(&self, key: impl Key) -> Result<Option<V>> {
        let Some(k) = key.encode_optional_key()? else {
            return Ok(None);
        };
        let table = self.table.snapshot();
        match self.state.tree.find(&table, &k, |r, _| r)? {
            Some(r) => table.value(r)?.as_deref().map(V::decode).transpose(),
            None => Ok(None),
        }
    }
    pub fn select_row<K: Key, V: Decode>(&self, key: K) -> Result<Row<'_, K, V>> {
        self.as_read().select_row(key)
    }
    pub fn select_direct<K: Decode, V: Decode>(&self, ptr: Pointer) -> Result<Row<'_, K, V>> {
        self.as_read().select_direct(ptr)
    }
    /// Accept the variable-length links used by NestedTable.SelectDirect.
    pub fn select_direct_net8<K: Decode, V: Decode>(
        &self,
        link: Option<&[u8]>,
    ) -> Result<Option<Net8DirectSelection<'_, K, V>>> {
        self.as_read().select_direct_net8(link)
    }
    /// Replay 1.143 direct reads on disposable fixtures.
    pub fn select_direct_replay_net8<K: Decode, V: Decode>(
        &self,
        link: Option<&[u8]>,
    ) -> Result<Option<Net8DirectSelection<'_, K, V>>> {
        self.as_read().select_direct_replay_net8(link)
    }
    pub fn scan<K: Decode, V: Decode>(&self, scan: Scan) -> Rows<'_, K, V> {
        self.as_read().scan(scan)
    }
    pub fn min<K: Decode, V: Decode>(&self) -> Result<Option<Row<'_, K, V>>> {
        self.as_read().min()
    }
    pub fn max<K: Decode, V: Decode>(&self) -> Result<Option<Row<'_, K, V>>> {
        self.as_read().max()
    }
    pub fn apply(&mut self, changes: Mutations) -> Result<()> {
        let mut edit = self.table.edit();
        let changed = edit.rewrite_children(&self.baseline.1, |k| changes.contains_key(k), None);
        for (k, v) in changes {
            if let Some(value) = v {
                self.state
                    .put(&mut edit, &k, Some(&value), &self.baseline.1)?;
            } else {
                self.state.remove(&mut edit, &k, Some(&self.baseline.1))?;
            }
        }
        self.flush_into(&mut edit)?;
        changed.apply(&mut edit);
        Ok(())
    }
    pub(crate) fn collection(&mut self, items: Mutations, replace: bool) -> Result<()> {
        self.write_collection(
            CollectionBatch {
                items: items.into_iter().collect(),
                fresh: Vec::new(),
            },
            replace,
        )
    }
    pub(super) fn write_collection(&mut self, items: CollectionBatch, replace: bool) -> Result<()> {
        let mut edit = self.table.edit();
        let keep = items.retained();
        let changed =
            edit.rewrite_children(&self.baseline.1, |k| replace || keep.contains(k), None);
        if replace {
            let mut removed = Vec::new();
            let mut cursor = crate::disk_trie::Cursor::default();
            while let Some(key) = cursor.next_with(
                &edit,
                &self.state.tree,
                &Unbounded,
                &Unbounded,
                false,
                |k, _, _| (!keep.contains(k)).then(|| k.to_vec()),
            )? {
                if let Some(k) = key {
                    removed.push(k);
                }
            }
            for key in removed {
                self.state.remove(&mut edit, &key, Some(&self.baseline.1))?;
            }
        }
        for (k, v) in items.items {
            self.state
                .put(&mut edit, &k, v.as_deref(), &self.baseline.1)?;
        }
        self.flush_into(&mut edit)?;
        changed.apply(&mut edit);
        Ok(())
    }
    pub fn insert_dictionary<K: Key, V: Encode>(
        &mut self,
        items: impl IntoIterator<Item = (K, V)>,
        replace: bool,
    ) -> Result<()> {
        self.write_collection(CollectionBatch::encode(items, replace)?, replace)
    }
    pub fn insert_hash_set<K: Key>(
        &mut self,
        keys: impl IntoIterator<Item = K>,
        replace: bool,
    ) -> Result<()> {
        self.write_collection(CollectionBatch::keys(keys, replace)?, replace)
    }
    pub fn select_dictionary<K: Decode + Ord, V: Decode>(&self) -> Result<BTreeMap<K, Option<V>>> {
        self.as_read().select_dictionary()
    }
    /// Use the same defaults and key checks as CLR Dictionary.Add.
    pub fn select_dictionary_net8<
        K: crate::data_types::FromDbValue,
        V: crate::data_types::FromDbValue,
    >(
        &self,
    ) -> Result<BTreeMap<K::Output, V::Output>>
    where
        K::Output: Ord + Key,
    {
        net8_dictionary::<K, V>(self.scan(Scan::default().pin_snapshot()))
    }
    /// Select a hash set with the CLR's null and default conversions.
    pub fn select_hash_set_net8<K: crate::data_types::FromDbValue>(
        &self,
    ) -> Result<HashSet<K::Output>>
    where
        K::Output: Eq + std::hash::Hash,
    {
        net8_set::<K>(self.scan(Scan::default().pin_snapshot()))
    }
    pub fn select_hash_set<K: Decode + Eq + std::hash::Hash>(&self) -> Result<HashSet<K>> {
        self.as_read().select_hash_set()
    }
}
