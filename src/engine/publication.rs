//! A writer keeps its reservations until drop. Disjoint local transactions
//! can prepare concurrently. A single local table can also finish flushing
//! its own marker independently. The group journal and installation of new
//! table versions remain serialized.
use super::{ChangedTable, DBreezeEngine, State};
use crate::{
    Result, invalid,
    liana_trie::Table,
    storage::{Readers, hit},
    utils::biser::SetMap,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, MutexGuard},
};

pub(super) type Tables = BTreeMap<String, crate::transactions::DraftState>;

// Readers cannot pin a fresh view after the exclusive reuse decision.
// Release the engine lock while waiting, including on an old row's first
// value access while a subsequent publication is preparing the same file.
pub(super) fn wait_readable<'a>(
    mut state: MutexGuard<'a, State>,
    changed: &std::sync::Condvar,
    name: &str,
) -> Result<MutexGuard<'a, State>> {
    loop {
        state.ensure_operable()?;
        if !state.preparing.contains(name) && !state.idle.closing(name)? {
            return Ok(state);
        }
        state = changed
            .wait(state)
            .map_err(|_| invalid("engine poisoned"))?;
    }
}

impl DBreezeEngine {
    pub(crate) fn readable(&self, name: &str) -> Result<MutexGuard<'_, State>> {
        wait_readable(self.lock()?, &self.health.changed, name)
    }
    pub(crate) fn read_table(&self, name: &str) -> Result<Arc<Table>> {
        self.readable(name)?.table(name, false)
    }
    pub(crate) fn publish<'a>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        mut tables: Tables,
        tasks: &SetMap,
        bm25: Vec<String>,
    ) -> Result<()> {
        if !bm25.is_empty() {
            // Reserve the wake-up before any participant can commit. The
            // worker must acquire this writer's reservation before reading.
            state.arm_bm25(bm25)?;
            self.schedule(&mut state)?;
        }
        // CaptureWriteTables includes writers opened in earlier cycles of
        // this transaction. A reservation alone has no tree. A consumed
        // donor is absent from State until a writer explicitly recreates it.
        if let Some(session) = state.active.get(&std::thread::current().id())
            && session.tables.len() > tables.len()
        {
            for (name, entry) in &session.tables {
                if entry.write_opened
                    && !tables.contains_key(name)
                    && let Some(table) = state.tables.get(name)
                {
                    tables.insert(
                        name.clone(),
                        crate::transactions::DraftState {
                            table: table.clone(),
                            modified: false,
                        },
                    );
                }
            }
        }
        if tables.is_empty() {
            return self.enqueue_index_tasks(&mut state, tasks);
        }
        let group = tables.len() > 1 || !tasks.is_empty();
        if !group && tables.values().all(|draft| !draft.modified) {
            return state.finish_commit(tables, self, None);
        }
        let reason = if !group {
            "TransactionsCoordinator.Commit tablesForTransaction.Count = 1"
        } else {
            "TransactionsCoordinator.Commit tablesForTransaction.Count > 1"
        };
        // Block cached upgrades of all previous handles before counting
        // readers. New lookups must reacquire State and wait on preparing.
        state.read_version.invalidate();
        // A live reader pins the current Arc. An older version (including
        // a detached nested view) pins another Arc to the underlying disk.
        let readers: Vec<_> = tables
            .iter()
            .map(|(name, draft)| {
                state
                    .tables
                    .get(name)
                    .filter(|_| draft.modified)
                    .map_or(Readers::All, |current| {
                        Table::readers(current, &draft.table)
                    })
            })
            .collect();

        let local = state.config.remote.is_none()
            && state.config.backup.is_none()
            && tables
                .values()
                .any(|t| t.modified && t.table.disk.is_some());
        let mut completed = 0;
        let prepared = if local {
            state.preparing.extend(tables.keys().cloned());
            drop(state);
            // No state lock while persisting participant bytes. Protect
            // against unwinding before we can report an ordinary I/O error.
            let mut pending = Preparing {
                engine: self,
                reason,
                armed: true,
            };
            let mut result = prepare(&mut tables, readers, &mut completed);
            state = self.lock()?;
            if !group && result.is_ok() {
                // The only decision is clearing this file's rollback marker.
                // Keep the reservation and preparing bit through sync_all.
                // Check engine health before starting this irreversible step.
                drop(state);
                let draft = tables.values().next().expect("single participant");
                result = draft.table.finish().map(|()| hit("finalized"));
                #[cfg(test)]
                tests::after_single_finish();
                // Once durable, this independent commit must still publish if
                // a different table failed while the marker was flushing.
                state = self.state.lock().map_err(|_| invalid("engine poisoned"))?;
            }
            pending.armed = false;
            for name in tables.keys() {
                state.preparing.remove(name);
            }
            // Readers only return after they can reacquire State. This also
            // wakes them if any subsequent operation poisons the mutex.
            self.health.changed.notify_all();
            if !group {
                result.inspect_err(|_| state.fail(reason))?;
                state.install_commit(tables, self);
                return Ok(());
            }
            result
        } else {
            prepare(&mut tables, readers, &mut completed)
        };
        // Only the pre-decision phase is reversible. Keep State locked
        // through queue preparation, rollback or publication so no reader
        // or indexing worker can observe a partially prepared group.
        let mut queue = None;
        let mut queue_prepared = false;
        let prepared = prepared.and_then(|()| {
            if !tasks.is_empty() {
                hit("index.before-enqueue");
                queue
                    .insert(state.indexer.stage(tasks)?)
                    .prepare(Readers::All)?;
                queue_prepared = true;
                hit("wabi.queue-prepared");
                #[cfg(test)]
                tests::after_queue_prepare()?;
            }
            Ok(())
        });
        if let Err(error) = prepared {
            if group {
                let rollback = (|| {
                    if queue.is_some() {
                        state.indexer.abort_prepare(queue_prepared)?;
                    }
                    self.abort_group(&mut state, &tables, completed)
                })();
                if let Err(failure) = rollback {
                    state.fail(reason);
                    return Err(std::io::Error::other(format!(
                        "{error}; rollback failed: {failure}"
                    )));
                }
            } else {
                state.fail(reason);
            }
            return Err(error);
        }
        state
            .finish_commit(tables, self, queue)
            .inspect_err(|_| state.fail(reason))?;
        if !tasks.is_empty() {
            state.indexer.track(tasks);
            self.schedule(&mut state)?;
        }
        Ok(())
    }

    fn abort_group(&self, state: &mut State, tables: &Tables, completed: usize) -> Result<()> {
        // Include the participant whose prepare returned an error. It may
        // already have written the rollback pointer and some data pages.
        for (i, (name, draft)) in tables.iter().take(completed + 1).enumerate() {
            if !draft.modified {
                continue;
            }
            let Some(disk) = &draft.table.disk else {
                continue;
            };
            let old = state
                .tables
                .get_mut(name)
                .filter(|t| t.disk.as_ref().is_some_and(|d| Arc::ptr_eq(disk, d)))
                .ok_or_else(|| invalid("missing original table during rollback"))?;
            if let Some(current) = old.abort_prepare(i < completed)? {
                if Arc::strong_count(old) > 1 {
                    old.successor
                        .get_or_init(|| Box::new(ChangedTable::new(self, name)));
                }
                *old = Arc::new(current);
            }
        }
        Ok(())
    }
}

fn prepare(tables: &mut Tables, readers: Vec<Readers>, completed: &mut usize) -> Result<()> {
    for (draft, active) in tables.values_mut().zip(readers) {
        // Keep clean writers in the group decision and in the abort cursor.
        // Like ITRCommit, leave their files untouched.
        if draft.modified {
            Arc::make_mut(&mut draft.table).prepare(active)?;
        }
        *completed += 1;
    }
    #[cfg(test)]
    tests::after_prepare()?;
    Ok(())
}

struct Preparing<'a> {
    engine: &'a DBreezeEngine,
    reason: &'static str,
    armed: bool,
}
impl Drop for Preparing<'_> {
    fn drop(&mut self) {
        if self.armed {
            match self.engine.state.lock() {
                Ok(mut state) => state.fail(self.reason),
                Err(_) => self.engine.health.changed.notify_all(),
            }
        }
    }
}

#[cfg(test)]
mod tests;
