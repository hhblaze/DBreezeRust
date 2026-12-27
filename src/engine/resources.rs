use super::{DBreezeEngine, State};
use std::io;
mod net8;
use crate::{Decode, Encode, Result, liana_trie::Table};
pub use net8::ResourcePrefix;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
};

/// DBreezeResources.Settings. Reads always consult memory, then storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceSettings {
    pub hold_in_memory: bool,
    pub hold_on_disk: bool,
    pub fast_updates: bool,
    pub insert_with_verification: bool,
    pub sorting_ascending: bool,
}

impl Default for ResourceSettings {
    fn default() -> Self {
        Self {
            hold_in_memory: true,
            hold_on_disk: true,
            fast_updates: false,
            insert_with_verification: true,
            sorting_ascending: true,
        }
    }
}

type Value = Option<Arc<[u8]>>;

#[derive(Default)]
pub(super) struct ResourceCache {
    // An override has no backing store and must never be evicted.
    overrides: HashMap<String, Value>,
    persisted: HashMap<String, Value>,
    // Negative hits affect the order of the CLR batch overload. They share
    // the same name and byte budgets as successful loads.
    missing: HashSet<String>,
    // Optional CLR ordering metadata. Eviction still drops the value payload.
    // The disk table remains authoritative until the next mutation of this name.
    evicted: Option<HashSet<String>>,
    bytes: usize,
    version: u64,
    path: crate::disk_trie::ResourcePath,
}

// Load resource branches lazily. Iterators restart at an exclusive
// key bound when a writer publishes a new root.
pub(super) fn open(mut table: Table) -> Result<Table> {
    let root = if table.disk.is_some() {
        table.read(0, 64)?
    } else {
        vec![0; 64]
    };
    table.tree = Some(crate::disk_trie::Tree::nested(&root, table.end())?);
    table.index = Arc::default();
    Ok(table)
}

fn save(draft: &mut Table, path: &mut crate::disk_trie::ResourcePath) -> Result<()> {
    let reuse = !std::mem::take(&mut draft.append_only);
    let mut tree = draft
        .tree
        .take()
        .ok_or_else(|| crate::invalid("missing resources tree"))?;
    let root = tree.persist_resources(draft, reuse, path)?;
    draft.tree = Some(tree);
    // All operations hold State until publication. No disk snapshot
    // escapes the lock, so the rollback log suffices.
    if let Some(disk) = draft.disk.clone() {
        draft.prepare_root(&disk, &root, crate::storage::Readers::None)?;
    }
    draft.finish()
}

fn size(name: &str, value: &Value) -> usize {
    name.len() + value.as_deref().map_or(0, <[u8]>::len)
}

impl ResourceCache {
    fn lookup(&self, name: &str) -> Option<&Value> {
        self.overrides
            .get(name)
            .or_else(|| self.persisted.get(name))
    }
    fn was_evicted(&self, name: &str) -> bool {
        self.evicted.as_ref().is_some_and(|set| set.contains(name))
    }
    fn cached(&self, table: &Table, name: &str) -> Result<Option<Value>> {
        if let Some(value) = self.lookup(name) {
            return Ok(Some(value.clone()));
        }
        if self.missing.contains(name) {
            return Ok(Some(None));
        }
        if self.was_evicted(name) {
            let decoded = match table.lookup(&key(name))? {
                Some(row) => table.value(row)?.map(Arc::from),
                None => None,
            };
            return Ok(Some(decoded));
        }
        Ok(None)
    }
    fn forget(&mut self, name: &str) {
        if let Some(evicted) = self.evicted.as_mut() {
            evicted.remove(name);
        }
        self.overrides.remove(name);
        if let Some(old) = self.persisted.remove(name) {
            self.bytes -= size(name, &old);
        } else if self.missing.remove(name) {
            self.bytes -= name.len();
        }
    }

    fn account(&mut self, name: &str, n: usize) -> bool {
        const LIMIT: usize = 4 * 1024 * 1024;
        if n > LIMIT {
            if let Some(evicted) = self.evicted.as_mut() {
                evicted.insert(name.to_owned());
            }
            return false;
        }
        if n + self.bytes > LIMIT || self.persisted.len() + self.missing.len() >= 4096 {
            if let Some(evicted) = self.evicted.as_mut() {
                evicted.extend(self.persisted.drain().map(|(key, _)| key));
                evicted.extend(self.missing.drain());
            } else {
                self.persisted.clear();
                self.missing.clear();
            }
            self.bytes = 0;
        }
        self.bytes += n;
        true
    }

    fn remember(&mut self, name: &str, value: Value) {
        if self.account(name, size(name, &value)) {
            self.persisted.insert(name.to_owned(), value);
        }
    }
    fn read(&mut self, table: &Table, name: &str, cache: bool) -> Result<Value> {
        if let Some(v) = self.cached(table, name)? {
            return Ok(v);
        }
        let Some(record) = table.lookup(&key(name))? else {
            if cache && self.account(name, name.len()) {
                self.missing.insert(name.to_owned());
            }
            return Ok(None);
        };
        let value = table.value(record)?.map(Arc::from);
        if cache {
            self.remember(name, value.clone());
        }
        Ok(value)
    }

    fn disk_matches(&self, table: &Table, name: &str, key: &[u8], value: &Value) -> Result<bool> {
        if let Some(cached) = self.persisted.get(name) {
            return Ok(cached == value);
        }
        let Some(record) = table.lookup(key)? else {
            return Ok(false);
        };
        Ok(table.value(record)?.as_deref() == value.as_deref())
    }
}

fn key(name: &str) -> Vec<u8> {
    format!("u{name}").into_bytes()
}
fn decode<V: Decode>(value: Value, operation: &str) -> Result<Option<V>> {
    value
        .as_deref()
        .map(V::decode)
        .transpose()
        .map_err(|e| net8::wrap(e, operation))
}

fn publish(
    state: &mut State,
    mut draft: Table,
    mut path: crate::disk_trie::ResourcePath,
) -> Result<()> {
    save(&mut draft, &mut path).inspect_err(|_| {
        state.fail("DBreezeResources.Commit");
    })?;
    state.resource_cache.version = state.resource_cache.version.wrapping_add(1);
    state.resource_cache.path = path;
    state.resources = draft;
    Ok(())
}

/// The shared resources table was explicitly closed.
#[derive(Debug)]
pub struct ResourcesDisposed;
impl std::fmt::Display for ResourcesDisposed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cannot access a disposed object.\nObject name: 'DBreezeResources'.")
    }
}
impl std::error::Error for ResourcesDisposed {}

/// Synchronized resources are committed independently of user transactions.
pub struct Resources<'a>(pub(super) &'a DBreezeEngine);

impl Resources<'_> {
    fn ensure_open(&self) -> Result<()> {
        if self.0.health.resources_disposed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                ResourcesDisposed,
            ));
        }
        Ok(())
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        self.ensure_open()?;
        let state = self.0.lock()?;
        self.ensure_open()?;
        Ok(state)
    }
    // A nonempty collection checks disposal before ignoring blank names
    // and before invoking a user-supplied encoder.
    fn batch<I: IntoIterator>(&self, items: I) -> Result<std::iter::Peekable<I::IntoIter>> {
        let mut iter = items.into_iter().peekable();
        if iter.peek().is_some() {
            self.ensure_open()?;
        }
        Ok(iter)
    }
    /// Close shared resources for the rest of this engine's lifetime.
    /// Dropping just a borrowed Resources handle has no effect.
    pub fn dispose(&self) -> Result<()> {
        if !self
            .0
            .health
            .resources_disposed
            .swap(true, Ordering::AcqRel)
        {
            let mut state = self.0.lock()?;
            state.resource_cache = ResourceCache::default();
            let table = std::mem::take(&mut state.resources);
            drop(state);
            drop(table);
        }
        Ok(())
    }

    pub fn insert(&self, name: &str, value: impl Encode) -> Result<()> {
        self.insert_with_settings(name, value, ResourceSettings::default())
    }

    pub fn insert_with_settings(
        &self,
        name: &str,
        value: impl Encode,
        settings: ResourceSettings,
    ) -> Result<()> {
        if name.is_empty() {
            return Ok(());
        }
        self.ensure_open()?;
        self.write(
            [(name.to_owned(), value.encode_value()?.map(Arc::from))],
            settings,
        )
    }

    /// Encode the entire batch before locking. The last duplicate name wins.
    pub fn insert_many<K: AsRef<str>, V: Encode>(
        &self,
        items: impl IntoIterator<Item = (K, V)>,
        settings: ResourceSettings,
    ) -> Result<()> {
        let mut batch = BTreeMap::<String, Value>::new();
        for (name, value) in self.batch(items)? {
            let name = name.as_ref();
            if !name.is_empty() {
                batch.insert(name.to_owned(), value.encode_value()?.map(Arc::from));
            }
        }
        self.write_many(batch, settings)
    }
    /// The non-generic CLR overload accepts both null and empty arrays.
    pub fn insert_bytes_many<'b, K: AsRef<str>>(
        &self,
        items: impl IntoIterator<Item = (K, Option<&'b [u8]>)>,
        settings: ResourceSettings,
    ) -> Result<()> {
        let mut batch = BTreeMap::new();
        for (name, value) in self.batch(items)? {
            let name = name.as_ref();
            if !name.is_empty() {
                batch.insert(name.to_owned(), value.map(Arc::from));
            }
        }
        self.write_many(batch, settings)
    }
    fn write_many(&self, batch: BTreeMap<String, Value>, settings: ResourceSettings) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let mut items: Vec<_> = batch.into_iter().collect();
        if items.iter().any(|(name, _)| !name.is_ascii()) {
            items.sort_unstable_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
        }
        self.write(items, settings)
    }
    fn write(
        &self,
        batch: impl AsRef<[(String, Value)]> + IntoIterator<Item = (String, Value)>,
        settings: ResourceSettings,
    ) -> Result<()> {
        let mut state = self.lock()?;
        if !settings.hold_in_memory && !settings.hold_on_disk {
            return Ok(());
        }
        if !settings.hold_on_disk {
            let State {
                resources,
                resource_cache: cache,
                ..
            } = &mut *state;
            for (name, value) in batch {
                if settings.insert_with_verification
                    && (cache.lookup(&name) == Some(&value)
                        || (cache.was_evicted(&name)
                            && cache.disk_matches(resources, &name, &key(&name), &value)?))
                {
                    continue;
                }
                cache.forget(&name);
                cache.overrides.insert(name, value);
            }
            return Ok(());
        }
        let mut draft = state.resources.clone();
        let mut path = state.resource_cache.path.clone();
        draft.append_only = settings.fast_updates;
        let mut changed = false;
        for (name, value) in batch.as_ref() {
            let key = key(name);
            if settings.insert_with_verification
                && state
                    .resource_cache
                    .disk_matches(&state.resources, name, &key, value)?
            {
                continue;
            }
            draft.put(key.clone(), value.as_deref())?;
            path.visit(&draft, &key)?;
            changed = true;
        }
        if changed {
            publish(&mut state, draft, path)?;
        }
        for (name, value) in batch {
            state.resource_cache.forget(&name);
            if settings.hold_in_memory {
                state.resource_cache.remember(&name, value);
            }
        }
        Ok(())
    }

    pub fn select<V: Decode>(&self, name: &str) -> Result<Option<V>> {
        self.select_with_settings(name, ResourceSettings::default())
    }

    pub fn select_with_settings<V: Decode>(
        &self,
        name: &str,
        settings: ResourceSettings,
    ) -> Result<Option<V>> {
        if name.is_empty() {
            return Ok(None);
        }
        let value = {
            let mut state = self.lock()?;
            let State {
                resources,
                resource_cache,
                ..
            } = &mut *state;
            resource_cache.read(resources, name, settings.hold_in_memory)?
        };
        decode(value, "in Select")
    }

    /// Like the .NET dictionary overload, retain missing names in the result.
    pub fn select_many<V: Decode>(
        &self,
        names: impl IntoIterator<Item = impl AsRef<str>>,
        settings: ResourceSettings,
    ) -> Result<BTreeMap<String, Option<V>>> {
        let mut rows: BTreeMap<String, Value> = self
            .batch(names)?
            .filter_map(|s| {
                let name = s.as_ref();
                (!name.is_empty()).then(|| (name.to_owned(), None))
            })
            .collect();
        if !rows.is_empty() {
            let mut state = self.lock()?;
            let State {
                resources,
                resource_cache,
                ..
            } = &mut *state;
            for (name, value) in &mut rows {
                *value = resource_cache.read(resources, name, settings.hold_in_memory)?;
            }
        }
        rows.into_iter()
            .map(|(name, v)| Ok((name, decode(v, "in Select batch")?)))
            .collect()
    }

    /// Enumerate persisted names, including any in-memory overrides of those names.
    pub fn select_starts_with<V: Decode>(
        &self,
        prefix: &str,
        settings: ResourceSettings,
    ) -> Result<Vec<(String, Option<V>)>> {
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        let mut scan = net8::Scan::new(prefix);
        let mut rows = Vec::new();
        {
            let mut state = self.lock()?;
            while let Some(row) = scan.next(&mut state, settings)? {
                rows.push(row);
            }
        }
        rows.into_iter()
            .map(|(name, v)| Ok((name, decode(v, "in SelectStartsWith")?)))
            .collect()
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        if name.is_empty() {
            return Ok(());
        }
        self.remove_many([name])
    }

    pub fn remove_many(&self, names: impl IntoIterator<Item = impl AsRef<str>>) -> Result<()> {
        let names: Vec<_> = self
            .batch(names)?
            .map(|s| s.as_ref().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        let mut state = self.lock()?;
        let mut draft = state.resources.clone();
        let mut path = state.resource_cache.path.clone();
        let mut changed = false;
        for name in &names {
            let key = key(name);
            changed |= draft.remove(&key)?;
            path.visit(&draft, &key)?;
        }
        if changed {
            publish(&mut state, draft, path)?;
        }
        for name in names {
            state.resource_cache.forget(&name);
        }
        Ok(())
    }
}
