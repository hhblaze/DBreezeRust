//! CLR value defaults, batch order and the live SelectStartsWith iterator.
use super::{DBreezeEngine, ResourceSettings, Resources, State, Value, key};
use crate::{
    Result,
    data_types::FromDbValue,
    exceptions::{DBreezeErrorCode, DBreezeException},
};
use std::{io, iter::FusedIterator, marker::PhantomData, ops::Bound, sync::Arc};

pub(super) fn wrap(error: io::Error, detail: &str) -> io::Error {
    if DBreezeException::from_io(&error).is_some() {
        return error;
    }
    let kind = error.kind();
    match DBreezeException::throw(DBreezeErrorCode::Resources, detail, Some(Box::new(error))) {
        Ok(e) => io::Error::new(kind, e),
        Err(e) => e,
    }
}

impl DBreezeEngine {
    /// Enable CLR cache-hit ordering for all resources handles of this engine.
    /// Call before the first use of resources. Evicted persisted values are
    /// read back from storage. Names (including misses) are retained until
    /// removed, overwritten without caching or disposed, as in DBreeze.Net8.
    pub fn resources_net8(&self) -> Result<Resources<'_>> {
        let resources = self.resources();
        resources
            .lock()?
            .resource_cache
            .evicted
            .get_or_insert_with(Default::default);
        Ok(resources)
    }
}

impl<'a> Resources<'a> {
    /// A null or empty resource name is ignored before disposal or encoding.
    pub fn insert_net8<'n>(
        &self,
        name: impl Into<Option<&'n str>>,
        value: impl crate::Encode,
        settings: ResourceSettings,
    ) -> Result<()> {
        self.insert_with_settings(name.into().unwrap_or_default(), value, settings)
    }

    /// The generic CLR dictionary overload treats a null dictionary as empty.
    pub fn insert_many_net8<K: AsRef<str>, V: crate::Encode>(
        &self,
        items: Option<impl IntoIterator<Item = (K, V)>>,
        settings: ResourceSettings,
    ) -> Result<()> {
        self.insert_many(items.into_iter().flatten(), settings)
    }

    /// The byte array overload distinguishes missing arrays from empty ones.
    pub fn insert_bytes_many_net8<'b, K: AsRef<str>>(
        &self,
        items: Option<impl IntoIterator<Item = (K, Option<&'b [u8]>)>>,
        settings: ResourceSettings,
    ) -> Result<()> {
        self.insert_bytes_many(items.into_iter().flatten(), settings)
    }

    /// CLR Select. Return the type's default for absent names and null
    /// records. Conversion failures retain their cause inside DBreezeException.
    pub fn select_net8<'n, V: FromDbValue>(
        &self,
        name: impl Into<Option<&'n str>>,
        settings: ResourceSettings,
    ) -> Result<V::Output> {
        let Some(name) = name.into().filter(|s| !s.is_empty()) else {
            return V::from_db_value(None);
        };
        let value = {
            let mut state = self.lock()?;
            let State {
                resources,
                resource_cache,
                ..
            } = &mut *state;
            resource_cache
                .read(resources, name, settings.hold_in_memory)
                .map_err(|e| wrap(e, "in Select"))?
        };
        V::from_db_value(value.as_deref()).map_err(|e| wrap(e, "in Select"))
    }

    /// The reference dictionary enumerates cache hits in request order
    /// and then previously uncached names in StringComparer.Ordinal order.
    /// Decode every occurrence, replacing the value at the first position for
    /// that name. Use an empty iterator for a null list.
    pub fn select_many_net8<'n, V: FromDbValue>(
        &self,
        names: impl IntoIterator<Item = impl Into<Option<&'n str>>>,
        settings: ResourceSettings,
    ) -> Result<Vec<(String, V::Output)>> {
        let names = self.batch(names)?;
        let mut positions = std::collections::HashMap::<&'n str, usize>::new();
        let mut rows = Vec::<(String, V::Output)>::new();
        let mut put = |name: &'n str, value: V::Output| {
            if let Some(&pos) = positions.get(name) {
                rows[pos].1 = value;
            } else {
                positions.insert(name, rows.len());
                rows.push((name.to_owned(), value));
            }
        };
        let mut misses = Vec::new();
        for name in names.filter_map(Into::into).filter(|s| !s.is_empty()) {
            // A user converter can change a cached value between occurrences.
            // Release the engine lock before calling it.
            let cached = {
                let state = self.lock()?;
                state.resource_cache.cached(&state.resources, name)?
            };
            if let Some(value) = cached {
                put(
                    name,
                    V::from_db_value(value.as_deref()).map_err(|e| wrap(e, "in Select batch"))?,
                );
            } else {
                misses.push(name);
            }
        }
        misses.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        for name in misses {
            let value = {
                let mut state = self.lock()?;
                let State {
                    resources,
                    resource_cache,
                    ..
                } = &mut *state;
                resource_cache
                    .read(resources, name, settings.hold_in_memory)
                    .map_err(|e| wrap(e, "in Select batch"))?
            };
            let decoded =
                V::from_db_value(value.as_deref()).map_err(|e| wrap(e, "in Select batch"))?;
            put(name, decoded);
        }
        Ok(rows)
    }

    /// Lazy SelectStartsWith. After a commit, resume strictly beyond
    /// the last returned key on the new root, in the original direction.
    /// Use select_starts_with for a materialized snapshot.
    pub fn select_starts_with_net8<'n, V: FromDbValue>(
        &self,
        prefix: impl Into<Option<&'n str>>,
        settings: ResourceSettings,
    ) -> ResourcePrefix<'a, V> {
        let prefix = prefix.into().unwrap_or_default();
        ResourcePrefix {
            engine: self.0,
            settings,
            scan: (!prefix.is_empty()).then(|| Scan::new(prefix)),
            marker: PhantomData,
        }
    }
}

pub(super) struct Scan {
    cursor: crate::disk_trie::Cursor,
    low: Bound<Vec<u8>>,
    high: Bound<Vec<u8>>,
    start: Option<(u64, bool)>,
}
impl Scan {
    pub(super) fn new(prefix: &str) -> Self {
        let prefix = key(prefix);
        let mut end = prefix.clone();
        // Keys begin with u and end in valid UTF-8. The last byte can
        // never be 0xff, even for an empty prefix.
        *end.last_mut().unwrap() += 1;
        Self {
            cursor: Default::default(),
            low: Bound::Included(prefix),
            high: Bound::Excluded(end),
            start: None,
        }
    }

    pub(super) fn next(
        &mut self,
        state: &mut State,
        settings: ResourceSettings,
    ) -> Result<Option<(String, Value)>> {
        let State {
            resources,
            resource_cache,
            ..
        } = state;
        let (version, reverse) = self
            .start
            .get_or_insert((resource_cache.version, !settings.sorting_ascending));
        if *version != resource_cache.version {
            self.cursor.restart();
            *version = resource_cache.version;
        }
        let tree = resources
            .tree
            .as_ref()
            .ok_or_else(|| crate::invalid("missing resources tree"))?;
        let Some((key, record)) = self
            .cursor
            .next(resources, tree, &self.low, &self.high, *reverse)?
        else {
            return Ok(None);
        };
        let name = crate::data_types::strict_string(&key[1..])?;
        // The delivered key can disappear or move before the next step.
        // Keep the opposite bound at the edge of the requested prefix.
        if *reverse {
            self.high = Bound::Excluded(key);
        } else {
            self.low = Bound::Excluded(key);
        }
        let value = if let Some(value) = resource_cache.cached(resources, &name)? {
            value
        } else {
            let value = resources.value(record)?.map(Arc::from);
            if settings.hold_in_memory {
                resource_cache.remember(&name, value.clone());
            }
            value
        };
        Ok(Some((name, value)))
    }
}

/// A lazy CLR resource scan. Errors terminate the iterator. No engine
/// lock is held while decoding a value or between two steps.
pub struct ResourcePrefix<'a, V> {
    engine: &'a DBreezeEngine,
    settings: ResourceSettings,
    scan: Option<Scan>,
    marker: PhantomData<fn() -> V>,
}

impl<V> ResourcePrefix<'_, V> {
    /// As in the CLR iterator, sorting order is read on the first step,
    /// while HoldInMemory is read for each value.
    pub fn settings_mut(&mut self) -> &mut ResourceSettings {
        &mut self.settings
    }
    fn step(&mut self) -> Result<Option<(String, Value)>> {
        let Some(scan) = &mut self.scan else {
            return Ok(None);
        };
        let handle = Resources(self.engine);
        let mut state = handle.lock()?;
        scan.next(&mut state, self.settings)
    }
}
impl<V: FromDbValue> Iterator for ResourcePrefix<'_, V> {
    type Item = Result<(String, V::Output)>;
    fn next(&mut self) -> Option<Self::Item> {
        let result = self.step().transpose().map(|row| {
            let (name, value) = row?;
            Ok((
                name,
                V::from_db_value(value.as_deref()).map_err(|e| wrap(e, "in SelectStartsWith"))?,
            ))
        });
        if !matches!(result, Some(Ok(_))) {
            self.scan = None;
        }
        result
    }
}
impl<V: FromDbValue> FusedIterator for ResourcePrefix<'_, V> {}
