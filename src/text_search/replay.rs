//! Explicit reproduction of the CLR TextSearchHandler retained
//! across commit and rollback. Never retain a cancelled database draft.
use super::{IndexInput, IndexPass, Result, TextEdits, TextOperation, Transaction, invalid};
use std::collections::{BTreeMap, BTreeSet};

// The original .NET read scope can keep a removed address and miss
// a word added after the scope opened. Cache only the terms we touched.
pub(super) type WordScope = BTreeMap<Vec<u8>, Option<(u32, u32)>>;

#[derive(Default)]
pub(super) struct Replay {
    registered_on_new_roots: bool,
    encrypted: bool,
    // These are internal document numbers, not external IDs.
    changed: BTreeSet<u32>,
    // Independent of changed: the CLR can process an ID twice. This set
    // survives Rollback and is consumed once when the task is published.
    pub(super) deferred: Option<BTreeSet<u32>>,
    // A read with its old nested root can miss a newly allocated reference
    // or still point at an earlier, shorter version of a word list.
    pub(super) words: WordScope,
    pub(super) moved: BTreeMap<i32, Vec<u8>>,
    detached: Option<Detached>,
}

// Rollback can unlink newly created roots 1..3 from the parent. The CLR
// handler still edits its private nested tables and indexes their words.
#[derive(Default)]
struct Detached {
    ids: BTreeMap<Vec<u8>, u32>,
    terms: BTreeMap<u32, String>,
    pending: BTreeMap<u32, String>,
}

impl Replay {
    pub(super) fn detached(&self) -> bool {
        self.detached.is_some()
    }

    fn remember(&mut self, edits: &mut TextEdits) {
        if let Some(marked) = &mut edits.marked {
            self.changed.extend(
                marked
                    .iter()
                    .filter_map(|(&id, &later)| (!later).then_some(id)),
            );
            marked.clear();
        }
    }
}

impl TextEdits {
    pub(super) fn mark_ids(&mut self, ids: impl IntoIterator<Item = u32>, deferred: bool) {
        let marked = self.marked.get_or_insert_default();
        for id in ids {
            if deferred && let Some(later) = self.replay.as_mut().and_then(|r| r.deferred.as_mut())
            {
                later.insert(id);
            }
            if self.replay.is_some() {
                *marked.entry(id).or_insert(true) &= deferred;
            } else {
                marked.insert(id, deferred);
            }
        }
    }

    pub(super) fn end_replay(&mut self) {
        if let Some(replay) = self.replay.take()
            && replay.detached()
        {
            // No pending marker here belongs to the restored table.
            self.marked = None;
        }
    }
}

impl Transaction<'_> {
    /// Reserve a dedicated text table and reproduce the synchronous .NET
    /// TextSearchHandler cache on subsequent *_net8 edits in this transaction.
    ///
    /// **Use a disposable database.** A second commit may clear word lists
    /// or publish an index without its document IDs after rollback_net8.
    /// Enable before the first edit. Native text edits, ordinary rollback
    /// and Drop end replay. Deferred edits end replay unless the table was
    /// explicitly selected by DBreezeEngine::with_text_queue_replay_net8.
    pub fn enable_text_cache_replay_net8(&mut self, table: &str) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        if table.is_empty() {
            return Err(invalid("missing text table name"));
        }
        if let Some(edits) = self.pending_text.get(table) {
            if edits.replay.is_some() {
                return Ok(());
            }
            return Err(invalid("enable text cache replay before the first edit"));
        }
        self.reserve_text(table, &[], true)?;
        self.start_text_replay(table)
    }

    pub(super) fn start_text_replay(&mut self, table: &str) -> Result<()> {
        let new_roots = !self.select::<_, Vec<u8>>(table, 3u8)?.exists();
        let engine = self.engine.lock()?;
        let replay = Replay {
            registered_on_new_roots: new_roots,
            encrypted: new_roots && engine.text_options()?.use_text_encryptor,
            deferred: engine.text_queue_replay.contains(table).then(BTreeSet::new),
            ..Default::default()
        };
        self.pending_text.get_mut(table).expect("reserved").replay = Some(Box::new(replay));
        Ok(())
    }

    pub(crate) fn discard_text_edits(&mut self, net8: bool) {
        if !net8 {
            self.pending_text.clear();
            return;
        }
        self.pending_text.retain(|_, edits| {
            let Some(mut replay) = edits.replay.take() else {
                return false;
            };
            replay.remember(edits);
            if replay.registered_on_new_roots && edits.marked.is_some() {
                replay.detached = Some(Detached::default());
            }
            edits.replay = Some(replay);
            true
        });
    }

    pub(super) fn mark_detached_text(
        &mut self,
        table: &str,
        change: &impl IndexInput,
        deferred: bool,
    ) -> Result<()> {
        self.write(table)?;
        let (limit, casing) = {
            let engine = self.engine.lock()?;
            (
                engine.text_options()?.maximal_word_size,
                engine.config.text_casing,
            )
        };
        let edits = self.pending_text.get_mut(table).expect("reserved");
        let private = edits
            .replay
            .as_mut()
            .and_then(|r| r.detached.as_mut())
            .expect("detached");
        let n = private.ids.get(change.id()).copied();
        let current = n.and_then(|id| private.terms.get(&id));
        let old: BTreeSet<_> = current
            .into_iter()
            .flat_map(|s| s.split_terminator(' '))
            .map(str::to_owned)
            .collect();
        let mut words = change.search_words(limit, casing);
        match change.op() {
            TextOperation::Replace => {}
            TextOperation::Append => words.terms.extend(old.iter().cloned()),
            TextOperation::Remove => words.terms = old.difference(&words.terms).cloned().collect(),
            TextOperation::RemoveAll => words.terms.clear(),
        }
        if words.terms == old {
            return Ok(());
        }
        let id = match n {
            Some(id) => id,
            None => {
                let id = i32::try_from(private.ids.len() + 1)
                    .map_err(|_| invalid("document limit"))? as u32;
                private.ids.insert(change.id().to_owned(), id);
                id
            }
        };
        let retained: Vec<_> =
            if matches!(change.op(), TextOperation::Append | TextOperation::Remove) {
                current
                    .into_iter()
                    .flat_map(|s| s.split_terminator(' '))
                    .collect()
            } else {
                Vec::new()
            };
        let mut plain = String::new();
        words.encode_payload(&old, &retained, None, |s| plain.push_str(s))?;
        private.pending.insert(id, plain);
        edits.mark_ids([id], deferred);
        Ok(())
    }

    pub(super) fn commit_replayed_text(
        &mut self,
        table: &str,
        edits: &mut TextEdits,
        pass: &mut IndexPass,
    ) -> Result<BTreeSet<u32>> {
        let mut replay = edits.replay.take().expect("replay enabled");
        replay.remember(edits);
        let later = replay
            .deferred
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        if edits.marked.is_some() {
            replay.registered_on_new_roots = false;
            if replay.changed.is_empty() {
                if later.is_empty() {
                    pass.unchanged.push(table.to_owned());
                } else {
                    if self
                        .engine
                        .lock()?
                        .text_options()?
                        .quantity_of_words_in_block
                        == 0
                    {
                        return Err(crate::utils::FieldError::InvalidOperation.into());
                    }
                    self.touch_text_index(table, pass.stamp())?;
                }
            } else {
                self.write(table)?;
                let ids = std::mem::take(&mut replay.changed);
                if let Some(private) = replay.detached.as_mut() {
                    let config = self.engine.lock()?.text_options()?;
                    if config.quantity_of_words_in_block == 0 {
                        return Err(crate::utils::FieldError::InvalidOperation.into());
                    }
                    let cipher = if replay.encrypted {
                        Some(
                            config
                                .text_encryptor
                                .as_deref()
                                .ok_or_else(|| invalid("missing text encryptor"))?,
                        )
                    } else {
                        None
                    };
                    let mut deltas = super::Deltas::new();
                    for &id in &ids {
                        let old = private.terms.remove(&id).unwrap_or_default();
                        let terms = old.split_terminator(' ').map(str::to_owned).collect();
                        let next = private.pending.remove(&id).unwrap_or_default();
                        super::add_changes(&mut deltas, id as i32, &terms, &next, None);
                        private.terms.insert(id, next);
                    }
                    self.update_bitmap_index(
                        table,
                        &config,
                        cipher,
                        deltas,
                        super::IndexSource::Replay(&mut replay.words),
                        pass.stamp(),
                    )?;
                } else {
                    self.index_markers(
                        table,
                        &ids,
                        pass,
                        super::MarkerPolicy::Net8Writer(&mut replay),
                    )?;
                }
                replay.changed = ids;
            }
        }
        edits.replay = Some(replay);
        Ok(later)
    }
}
