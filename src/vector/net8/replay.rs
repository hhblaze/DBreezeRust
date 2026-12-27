//! Explicit reproduction of the CLR Composer surviving Flush and Rollback.
//! Graph.Flush writes nodes and bucket metadata. FlushAddItems has already
//! written external addresses and coordinates into the cancelled draft.
//! Never restore those rows or keep a reference to the discarded draft.
use super::{Access, Bindings, Component, Net8VectorTableParameters, Transaction};
use crate::{
    Result,
    data_types::to_index,
    invalid,
    liana_trie::Table,
    vector::{build, key2, removal},
};
use std::{any::TypeId, collections::BTreeMap};

#[derive(Default)]
pub(in crate::vector) struct Replay {
    // Graph.entryPoint can retain new connections after the node cache
    // has been cleared. Such links are visible only to this Composer.
    entries: BTreeMap<i32, (usize, Vec<u8>)>,
    // An attached entry becomes private if a query flushes the draft
    // and Rollback then removes the new nodes from the table.
    attached: BTreeMap<i32, (usize, Vec<u8>)>,
    buckets: BTreeMap<i32, Vec<u8>>,
    nodes: BTreeMap<(i32, usize), Vec<u8>>,
    points: BTreeMap<i64, Vec<u8>>,
    // Storage.AddItem runs before a distance is computed. A later
    // successful AddItems flushes addresses left by interrupted calls,
    // even if the new node has reused the failed node's position.
    unflushed: BTreeMap<i64, (i32, usize)>,
    // A rollback keeps the cache private until the next graph write,
    // graph flush, or commit. Raw table reads see the restored database.
    pending: bool,
    missing_entry: Option<(i32, usize)>,
}

impl Replay {
    pub(super) fn committed(&mut self) {
        self.attached.clear();
        self.buckets.clear();
        self.pending = false;
    }

    pub(in crate::vector) fn entry(&self, bucket: i32, index: usize) -> Option<&[u8]> {
        self.entries
            .get(&bucket)
            .filter(|(id, _)| *id == index)
            .map(|(_, bytes)| bytes.as_slice())
    }

    pub(super) fn flush_nodes(&mut self) {
        self.nodes.clear();
        self.points.clear();
    }

    pub(super) fn suspend(&mut self) {
        for (number, (id, bytes)) in std::mem::take(&mut self.attached) {
            if !self.nodes.contains_key(&(number, id)) {
                self.entries.insert(number, (id, bytes));
            }
        }
        self.pending = !self.buckets.is_empty();
    }

    pub(in crate::vector) fn missing_entry(&self) -> Option<(i32, usize)> {
        self.missing_entry
    }

    pub(in crate::vector) fn remember_interruption<T: Component>(
        &mut self,
        out: &build::Output,
        stop: &build::Interruption,
        values: &[(i64, Vec<T>)],
    ) {
        // The CLR assigns graph.entryPoint only when AddItems finishes.
        // A new graph cannot flush without it. For an existing graph the
        // node cache can be flushed even though FlushAddItems never ran.
        self.pending = true;
        let b = &out.job.meta;
        if stop.original == 0
            || self
                .missing_entry
                .is_some_and(|(number, _)| number == b.number)
        {
            self.missing_entry = Some((b.number, b.count));
        }
        self.buckets.insert(b.number, b.pack());
        for (index, data) in &out.updates {
            self.nodes.insert((b.number, *index), data.clone());
        }
        let attempted = b.count - stop.original
            + usize::from(stop.error != crate::utils::FieldError::NullReference);
        for (index, &input) in (stop.original..).zip(out.job.inputs.iter().take(attempted)) {
            let (id, point) = &values[input];
            self.points.insert(*id, T::pack(point));
            self.unflushed.insert(*id, (b.number, index));
        }
    }

    pub(in crate::vector) fn take_unflushed(&mut self) -> BTreeMap<i64, (i32, usize)> {
        std::mem::take(&mut self.unflushed)
    }

    pub(super) fn remember_buckets(&mut self, changed: &removal::Batch) {
        for b in changed.buckets() {
            self.buckets.insert(b.number, b.pack());
        }
    }

    pub(super) fn remember_replacements(
        &mut self,
        table: &Table,
        replaced: &removal::Batch,
    ) -> Result<()> {
        self.remember_buckets(replaced);
        for (bucket, index) in replaced.marked() {
            let data = table
                .get(&key2(bucket, index)?)?
                .ok_or_else(|| invalid("missing replacement node"))?;
            self.nodes.insert((bucket, index), data);
        }
        Ok(())
    }

    pub(in crate::vector) fn remember_insert<T: Component>(
        &mut self,
        table: &Table,
        outputs: &[build::Output],
        replaced: &removal::Batch,
        values: &[(i64, Vec<T>)],
        mse: &[(Vec<u8>, Vec<T>)],
        external: bool,
    ) -> Result<()> {
        for out in outputs {
            let b = &out.job.meta;
            if self
                .missing_entry
                .is_some_and(|(number, _)| number == b.number)
            {
                self.missing_entry = None;
                self.pending = false;
            }
            if let Some(entry) = &out.detached_entry {
                self.attached.remove(&b.number);
                self.entries.insert(b.number, entry.clone());
            } else if b.entry >= b.count - out.job.inputs.len() {
                self.entries.remove(&b.number);
            }
            self.buckets.insert(b.number, b.pack());
            for (index, bytes) in &out.updates {
                self.nodes.insert((b.number, *index), bytes.clone());
            }
        }
        // A replaced ID can belong to a different bucket than its new node.
        // Use the final marked record even if it was also rewired above.
        self.remember_replacements(table, replaced)?;
        for out in outputs {
            let b = &out.job.meta;
            if !self.entries.contains_key(&b.number)
                && let Some(data) = self.nodes.get(&(b.number, b.entry))
            {
                self.attached.insert(b.number, (b.entry, data.clone()));
            }
        }
        if !external {
            for (i, (id, point)) in values.iter().enumerate() {
                let point = mse.get(i).map_or(point, |(_, restored)| restored);
                self.points.insert(*id, T::pack(point));
            }
        }
        Ok(())
    }

    pub(in crate::vector) fn node(&self, bucket: i32, index: usize) -> Option<&[u8]> {
        self.nodes.get(&(bucket, index)).map(Vec::as_slice)
    }

    pub(in crate::vector) fn coordinates(&self, id: i64) -> Option<&[u8]> {
        self.points.get(&id).map(Vec::as_slice)
    }

    pub(in crate::vector) fn has_points(&self) -> bool {
        !self.points.is_empty()
    }

    fn stage(&self, table: &mut Table, insert: bool) -> Result<()> {
        if self.missing_entry.is_some() && !insert {
            return Err(crate::utils::FieldError::NullReference.into());
        }
        for (&(bucket, index), bytes) in &self.nodes {
            table.put(key2(bucket, index)?, Some(bytes))?;
        }
        for (&number, bytes) in &self.buckets {
            table.put(to_index(3, &[&number])?, Some(bytes))?;
        }
        Ok(())
    }
}

impl Bindings {
    pub(in crate::vector) fn detached<T: Component>(&self, table: &str, bucket: i32) -> bool {
        let entries = &self.binding::<T>(table).entries;
        entries.flushed && !entries.new.contains(&bucket)
    }

    pub(in crate::vector) fn replay<T: Component>(&self, table: &str) -> Option<&Replay> {
        if !self.has_replay {
            return None;
        }
        let index = usize::from(TypeId::of::<T>() != TypeId::of::<f32>());
        self.tables.get(table)?[index].as_ref()?.replay.as_deref()
    }

    pub(in crate::vector) fn replay_mut<T: Component>(&mut self, table: &str) -> &mut Replay {
        self.binding_mut::<T>(table)
            .replay
            .as_deref_mut()
            .expect("replay enabled")
    }
}

impl Transaction<'_> {
    /// Opt in before editing a dedicated vector table to reproduce the
    /// DBreeze.Net8 1.143.2026.1203 graph cache defects for this precision.
    ///
    /// **Use a disposable database.** After rollback_net8, another commit in
    /// this transaction can write cancelled nodes and inconsistent counters
    /// without their external IDs or coordinates. After a flush, new nodes
    /// can also be unreachable in a fresh search. After a short or null
    /// inline point interrupts a single-worker batch, Commit can publish
    /// nodes without their coordinates or fail on a missing entry point.
    /// External IDs are marked before each group of 1,000 inputs. A
    /// later error can expose deletions for unvisited inputs and leave
    /// earlier groups in the draft until rollback or commit.
    /// Ordinary rollback and Drop always discard retained changes.
    /// The default is off.
    pub fn enable_vector_cache_replay_net8<T: Component>(
        &mut self,
        table: &str,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        self.bind_vector_graph(table, p, Access::Metadata)?;
        if self.net8_vectors.binding::<T>(table).replay.is_none() {
            self.flush_graph_draft(table)?;
            let snapshot = self.read(table)?;
            self.net8_vectors.has_replay = true;
            let binding = self.net8_vectors.binding_mut::<T>(table);
            binding.entry_snapshot = Some(snapshot);
            binding.replay = Some(Box::default());
        }
        Ok(())
    }

    pub(in crate::vector) fn stage_retained_graph<T: Component>(
        &mut self,
        table: &str,
    ) -> Result<()> {
        self.stage_cached_graph::<T>(table, false)
    }

    pub(super) fn stage_cached_graph<T: Component>(
        &mut self,
        table: &str,
        insert: bool,
    ) -> Result<()> {
        if self
            .net8_vectors
            .replay::<T>(table)
            .is_none_or(|r| !r.pending)
        {
            return Ok(());
        }
        let mut replay = self
            .net8_vectors
            .binding_mut::<T>(table)
            .replay
            .take()
            .unwrap();
        let result = self
            .write(table)
            .and_then(|mut draft| replay.stage(&mut draft, insert));
        // A provisional bucket is useful to AddItems but cannot be
        // committed until the retry assigns an actual entry point.
        replay.pending = result.is_err() || replay.missing_entry.is_some();
        self.net8_vectors.binding_mut::<T>(table).replay = Some(replay);
        result
    }

    pub(crate) fn flush_retained_graphs(&mut self) -> Result<()> {
        if !self.net8_vectors.has_replay {
            return Ok(());
        }
        let mut pending = Vec::new();
        for (name, pair) in &self.net8_vectors.tables {
            for (precision, binding) in pair.iter().enumerate() {
                if binding
                    .as_ref()
                    .and_then(|b| b.replay.as_ref())
                    .is_some_and(|r| r.pending)
                {
                    pending.push((name.clone(), precision));
                }
            }
        }
        for (name, precision) in pending {
            if precision == 0 {
                self.stage_retained_graph::<f32>(&name)?;
            } else {
                self.stage_retained_graph::<f64>(&name)?;
            }
        }
        Ok(())
    }
}
