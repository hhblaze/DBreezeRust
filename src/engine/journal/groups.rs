//! Take one registration out of the map for the duration of FinishTransaction.
//! The empty slot rejects a second finish, removal and late registrations.
//! Application callbacks and their destructors never run under this lock.
use crate::{Result, invalid, utils::FieldError};
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

#[derive(Clone, Copy)]
pub(super) enum DecisionKey {
    Memory,
    Stored(u64),
}

struct Group<T> {
    tables: Vec<(String, T)>,
    decision: Option<DecisionKey>,
    finalized: usize,
}

struct Entries<T> {
    disposed: bool,
    slots: HashMap<u64, Option<Group<T>>>,
}

pub(super) struct Groups<T>(Mutex<Entries<T>>);

impl<T> Default for Groups<T> {
    fn default() -> Self {
        Self(Mutex::new(Entries {
            disposed: false,
            slots: HashMap::new(),
        }))
    }
}

impl<T> Groups<T> {
    fn lock(&self) -> Result<MutexGuard<'_, Entries<T>>> {
        self.0
            .lock()
            .map_err(|_| invalid("journal registry poisoned"))
    }

    pub(super) fn add(&self, id: u64, name: String, participant: T) -> Result<()> {
        let mut entries = self.lock()?;
        if entries.disposed {
            return Err(FieldError::ObjectDisposed.into());
        }
        let slot = entries.slots.entry(id).or_insert_with(|| {
            Some(Group {
                tables: Vec::new(),
                decision: None,
                finalized: 0,
            })
        });
        let group = slot
            .as_mut()
            .filter(|g| g.decision.is_none())
            .ok_or(FieldError::InvalidOperation)?;
        if !group.tables.iter().any(|(n, _)| n == &name) {
            group.tables.push((name, participant));
        }
        Ok(())
    }

    pub(super) fn cancel(&self, id: u64) -> Result<()> {
        let mut entries = self.lock()?;
        if let Some(slot) = entries.slots.get(&id)
            && slot.as_ref().is_none_or(|g| g.decision.is_some())
        {
            return Err(FieldError::InvalidOperation.into());
        }
        let removed = entries.slots.remove(&id);
        drop(entries);
        drop(removed);
        Ok(())
    }

    pub(super) fn finish(
        &self,
        id: u64,
        persist: impl FnOnce(&[(String, T)]) -> Result<DecisionKey>,
        invoke: impl Fn(&T) -> Result<()>,
        clear: impl FnOnce(u64) -> Result<()>,
    ) -> Result<()> {
        let group = {
            let mut entries = self.lock()?;
            let Some(slot) = entries.slots.get_mut(&id) else {
                return Ok(());
            };
            slot.take().ok_or(FieldError::InvalidOperation)?
        };
        let mut attempt = Attempt {
            registry: self,
            id,
            group: Some(group),
        };
        let group = attempt.group.as_mut().unwrap();
        let decision = match group.decision {
            Some(key) => key,
            None => {
                let key = persist(&group.tables)?;
                group.decision = Some(key);
                key
            }
        };
        while let Some((_, participant)) = group.tables.get(group.finalized) {
            invoke(participant)?;
            group.finalized += 1;
            crate::storage::hit("finalized");
        }
        if let DecisionKey::Stored(key) = decision {
            clear(key)?;
        }
        self.lock()?.slots.remove(&id);
        // The number may already belong to a new group when we drop.
        drop(attempt.group.take());
        Ok(())
    }

    pub(super) fn dispose(&self) -> Result<()> {
        let mut entries = self.lock()?;
        entries.disposed = true;
        let removed = std::mem::take(&mut entries.slots);
        drop(entries);
        drop(removed);
        Ok(())
    }
}

struct Attempt<'a, T> {
    registry: &'a Groups<T>,
    id: u64,
    group: Option<Group<T>>,
}

impl<T> Drop for Attempt<'_, T> {
    fn drop(&mut self) {
        // If a callback returned an error or unwound, retain the cursor.
        // Disposal or a successful finish has already erased this slot.
        if self.group.is_some()
            && let Ok(mut entries) = self.registry.lock()
            && let Some(slot @ None) = entries.slots.get_mut(&self.id)
        {
            *slot = self.group.take();
        }
    }
}
