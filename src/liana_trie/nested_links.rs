//! Resolve live keyed readers across committed moves, removals and replacements.
//! The table version owns the translations, so a lookup never mixes
//! a path from one commit with the root from another.
use super::{SlotPath, Table};
use crate::{Result, utils::FieldError};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone)]
enum Change {
    Rename(Rename),
    Detach {
        parent: SlotPath,
        keys: DetachedKeys,
    },
    Clear(SlotPath),
}

// A writer may remove a parent before the first reader opens its slot.
// Store only the validated u16 length and key. Without live readers
// commit simply drops this buffer, without sorting or indexing it.
#[derive(Clone, Default)]
struct DetachedKeys(Vec<u8>);

impl DetachedKeys {
    fn push(&mut self, key: &[u8]) {
        self.0.extend_from_slice(&(key.len() as u16).to_le_bytes());
        self.0.extend_from_slice(key);
    }

    fn iter(&self) -> impl Iterator<Item = &[u8]> {
        let mut bytes = self.0.as_slice();
        std::iter::from_fn(move || {
            let (&len, rest) = bytes.split_first_chunk::<2>()?;
            let (key, tail) = rest.split_at(usize::from(u16::from_le_bytes(len)));
            bytes = tail;
            Some(key)
        })
    }
}

#[derive(Clone)]
struct Rename {
    parent: SlotPath,
    from: Vec<u8>,
    to: Vec<u8>,
    open_slots: Vec<u32>,
}

// Only live views and cursors own strong references to their original
// path. The registry never keeps a table, cursor, engine or file alive.
#[derive(Clone, Default)]
pub(super) struct NestedLinks {
    readers: Arc<Mutex<Vec<Weak<SlotPath>>>>,
    changes: Option<Arc<Vec<Change>>>,
    translated: Option<Arc<HashMap<usize, Translation>>>,
    // Locations of existing primary slots edited in this draft. A later
    // expansion can move them before the writer publishes the new roots.
    edited: Option<Arc<BTreeSet<u64>>>,
}

#[derive(Clone)]
struct Translation {
    original: Weak<SlotPath>,
    path: Option<SlotPath>,
}

impl Table {
    pub(crate) fn note_root_edit(&mut self, offset: u64) {
        Arc::make_mut(self.links.edited.get_or_insert_with(Default::default)).insert(offset);
    }

    // Explicit payload edits supersede pending slot writes at these addresses.
    pub(super) fn forget_root_edits(&mut self, offset: u64, length: usize) {
        if length == 0 {
            return;
        }
        if let Some(edited) = self.links.edited.as_mut() {
            let range = offset.saturating_sub(63)..offset + length as u64;
            while let Some(&slot) = edited.range(range.clone()).next() {
                Arc::make_mut(edited).remove(&slot);
            }
        }
    }

    // On expansion the new parent already contains all pending slot roots.
    // Old physical links must still read the committed headers (including
    // their counts), even though the child nodes can change in place.
    pub(crate) fn displaced_roots(
        &self,
        committed: &Table,
        key: &[u8],
        record: super::Record,
    ) -> Result<Vec<(u64, Vec<u8>)>> {
        let Some(edited) = &self.links.edited else {
            return Ok(Vec::new());
        };
        let end = record.offset + record.size.unwrap_or_default() as u64;
        let mut offsets = edited.range(record.offset..end).peekable();
        if offsets.peek().is_none() {
            return Ok(Vec::new());
        }
        let Some(old) = committed
            .lookup(key)?
            .filter(|r| r.ptr == record.ptr && r.offset == record.offset)
        else {
            return Ok(Vec::new());
        };
        let limit = end.min(old.offset + old.size.unwrap_or_default() as u64);
        offsets
            .take_while(|&&offset| offset + 64 <= limit)
            .map(|&offset| Ok((offset, committed.read(offset, 64)?)))
            .collect()
    }

    pub(crate) fn watch_slot(&self, path: SlotPath) -> Arc<SlotPath> {
        let path = Arc::new(path);
        let mut readers = self.links.readers.lock().unwrap_or_else(|e| e.into_inner());
        if readers.len() == readers.capacity() {
            readers.retain(|p| p.strong_count() > 0);
            // Avoid rescanning every live reader on each short-lived open
            // when only one entry expired in a nearly full registry.
            let extra = readers.len() / 2;
            readers.reserve(extra);
        }
        readers.push(Arc::downgrade(&path));
        path
    }

    pub(crate) fn live_slot<'a>(&'a self, path: &'a Arc<SlotPath>) -> Result<&'a SlotPath> {
        // The Weak in Translation keeps the allocation identity unique
        // until its entry is removed, even after the last reader closes.
        match self
            .links
            .translated
            .as_ref()
            .and_then(|m| m.get(&(Arc::as_ptr(path) as usize)))
        {
            Some(entry) => entry
                .path
                .as_ref()
                .ok_or_else(|| FieldError::InvalidOperation.into()),
            None => Ok(path),
        }
    }

    pub(crate) fn detach_slots(&mut self, parent: &[(Vec<u8>, u32)], key: Option<&[u8]>) {
        let changes = Arc::make_mut(self.links.changes.get_or_insert_with(Default::default));
        let Some(key) = key else {
            changes.push(Change::Clear(parent.to_vec()));
            return;
        };
        if matches!(changes.last(), Some(Change::Clear(p)) if parent.starts_with(p)) {
            return;
        }
        if let Some(Change::Detach {
            parent: previous,
            keys,
        }) = changes.last_mut()
            && previous == parent
        {
            keys.push(key);
            return;
        }
        let mut keys = DetachedKeys::default();
        keys.push(key);
        changes.push(Change::Detach {
            parent: parent.to_vec(),
            keys,
        });
    }

    pub(crate) fn rename_slots(&mut self, parent: &[(Vec<u8>, u32)], from: Vec<u8>, to: Vec<u8>) {
        // The coordinator moves only slots open at ChangeKey. A reader
        // first opening another source slot between ChangeKey and Commit
        // can read its prior contents only until the decision.
        let mut open_slots = Vec::new();
        let mut remember = |path: &SlotPath, key: &[u8]| {
            if let Some((parent_key, slot)) = path.get(parent.len())
                && parent_key == key
                && path.starts_with(parent)
            {
                open_slots.push(*slot);
            }
        };
        // The writer's policy paths have already moved to the new key.
        if let Some(policies) = self.restricted.get() {
            for (path, policy) in policies.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                if policy.lock().unwrap_or_else(|e| e.into_inner()).handles > 0 {
                    remember(path, &to);
                }
            }
        }
        let readers = self.links.readers.lock().unwrap_or_else(|e| e.into_inner());
        for path in readers.iter().filter_map(Weak::upgrade) {
            if let Ok(current) = self.live_slot(&path) {
                remember(current, &from);
            }
        }
        drop(readers);
        open_slots.sort_unstable();
        open_slots.dedup();
        Arc::make_mut(self.links.changes.get_or_insert_with(Default::default)).push(
            Change::Rename(Rename {
                parent: parent.to_vec(),
                from,
                to,
                open_slots,
            }),
        );
    }

    // Called with the engine publication lock held, after the durable
    // decision. Rollback simply discards the draft with its pending moves.
    pub(crate) fn publish_slot_moves(table: &mut Arc<Self>) {
        if table.links.changes.is_none()
            && table.links.translated.is_none()
            && table.links.edited.is_none()
        {
            return;
        }
        let links = &mut Arc::make_mut(table).links;
        links.edited = None;
        if let Some(paths) = &mut links.translated
            && paths
                .values()
                .any(|entry| entry.original.strong_count() == 0)
        {
            Arc::make_mut(paths).retain(|_, entry| entry.original.strong_count() > 0);
            if paths.is_empty() {
                links.translated = None;
            }
        }
        let Some(changes) = links.changes.take() else {
            return;
        };
        let mut readers = links.readers.lock().unwrap_or_else(|e| e.into_inner());
        readers.retain(|p| p.strong_count() > 0);
        if readers.is_empty() {
            return;
        }
        // Small reader sets need only a linear scan. For many readers,
        // index a large batch once, borrowing keys from the shared draft.
        let mut indexes = HashMap::new();
        if readers.len() > 8 {
            for (i, change) in changes.iter().enumerate() {
                if let Change::Detach { keys, .. } = change
                    && keys.0.len() > 256
                {
                    indexes.insert(i, keys.iter().collect::<std::collections::HashSet<_>>());
                }
            }
        }
        readers.retain(|weak| {
            let Some(original) = weak.upgrade() else {
                return false;
            };
            let id = weak.as_ptr() as usize;
            let mut followed = false;
            for (i, change) in changes.iter().enumerate() {
                let current = match links.translated.as_ref().and_then(|m| m.get(&id)) {
                    Some(entry) => match &entry.path {
                        Some(path) => path,
                        None => break,
                    },
                    None => original.as_ref(),
                };
                let parent = match change {
                    Change::Rename(r) => &r.parent,
                    Change::Detach { parent, .. } | Change::Clear(parent) => parent,
                };
                let depth = parent.len();
                if current.len() <= depth || !current.starts_with(parent) {
                    continue;
                }
                let (key, slot) = &current[depth];
                let path = match change {
                    Change::Rename(r)
                        if key == &r.from
                            && (followed || r.open_slots.binary_search(slot).is_ok()) =>
                    {
                        followed = true;
                        let mut moved = current.clone();
                        moved[depth].0.clone_from(&r.to);
                        Some(moved)
                    }
                    Change::Rename(r) if key == &r.to || key == &r.from => None,
                    Change::Detach { keys, .. }
                        if indexes.get(&i).map_or_else(
                            || keys.iter().any(|k| k == key.as_slice()),
                            |index| index.contains(key.as_slice()),
                        ) =>
                    {
                        None
                    }
                    Change::Clear(_) => None,
                    _ => continue,
                };
                Arc::make_mut(links.translated.get_or_insert_with(Default::default)).insert(
                    id,
                    Translation {
                        original: weak.clone(),
                        path,
                    },
                );
            }
            true
        });
    }
}
