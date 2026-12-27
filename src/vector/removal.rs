//! A vector removal edits nodes in bucket order and writes each counter once.
//! Each record offset belongs to the locked draft or a pinned entry snapshot.
use super::{Bucket, Node, Table, draft::GraphDraft, key2};
use crate::{
    Decode, Result, check,
    data_types::to_index,
    invalid,
    liana_trie::Record,
    utils::{FieldError, LockError},
};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::sync::Arc;

struct Mark {
    external: i64,
    node_external: i64,
    record: Option<Record>,
    source: Option<Arc<Table>>,
    flag: u32,
    legacy: bool,
}

#[derive(Default)]
pub(super) struct Batch {
    clr: bool,
    aliases: bool,
    groups: BTreeMap<i32, Bucket>,
    // One ordered map for all changed nodes. Sparse batches no longer
    // allocate a separate tree for every touched bucket.
    nodes: BTreeMap<(i32, u32), Mark>,
    pub(super) count: usize,
    // Only insertion tracks existing IDs, including already deleted nodes.
    pub(super) replaced: Option<Vec<i64>>,
}

// Recheck identities across a failed CLR call. A cached entry also keeps
// its original snapshot, never a draft record offset from a previous call.
pub(super) struct Target {
    external: i64,
    node_external: i64,
    bucket: i32,
    index: usize,
    deleted: usize,
    source: Option<Arc<Table>>,
}

#[derive(Default)]
pub(super) struct State {
    pub pending: Vec<Target>,
    // The DLL leaves its reader lock entered when bucket indexing fails.
    // Report the subsequent exception without keeping a lock in Rust.
    pub recursion: bool,
}
impl State {
    pub fn check_reader(&self) -> Result<()> {
        if self.recursion {
            return Err(LockError::Recursion.into());
        }
        Ok(())
    }

    // Batch::pending emits targets in (bucket, index) order. A physical
    // node can be shared by two CLR addresses after a failed insertion.
    pub fn marked(&self, bucket: i32, index: usize, external: i64) -> bool {
        self.pending
            .binary_search_by_key(&(bucket, index), |t| (t.bucket, t.index))
            .is_ok_and(|pos| self.pending[pos].node_external == external)
    }
}

impl Batch {
    pub(super) fn new(clr: bool) -> Self {
        Self {
            clr,
            ..Self::default()
        }
    }

    // A retry can leave several external IDs pointing to the same node.
    // Only the explicit CLR cache replay mode can delete through an alias.
    pub(super) fn replay() -> Self {
        Self {
            aliases: true,
            ..Self::new(true)
        }
    }

    fn group(&mut self, t: &Table, bucket: i32) -> Result<&mut Bucket> {
        Ok(match self.groups.entry(bucket) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let key = to_index(3, &[&bucket])?;
                let bytes = t.get(&key)?.ok_or_else(|| invalid("missing bucket"))?;
                let meta = Bucket::decoder(self.clr)(&bytes)?;
                check(meta.number == bucket, "bucket id mismatch")?;
                e.insert(meta)
            }
        })
    }

    // False means that an external index exists but its node is missing.
    // Unknown external IDs and repeated deletions are successful no-ops.
    pub(super) fn stage(
        &mut self,
        t: &Table,
        id: i64,
        entries: Option<&Arc<Table>>,
        recursion: bool,
    ) -> Result<bool> {
        self.stage_node(t, id, entries, recursion, None, None)
    }

    fn stage_node(
        &mut self,
        t: &Table,
        id: i64,
        entries: Option<&Arc<Table>>,
        recursion: bool,
        restoring: Option<&Target>,
        draft: Option<&GraphDraft>,
    ) -> Result<bool> {
        // Both keys contain an eight-byte suffix. Reuse the address
        // bytes directly as the suffix of key 2.
        let mut key = [0u8; 9];
        key[0] = 4;
        key[1..].copy_from_slice(&(id ^ i64::MIN).to_be_bytes());
        let Some(index_record) = t.lookup(&key)? else {
            return Ok(true);
        };
        if let Some(ids) = &mut self.replaced {
            ids.push(id);
        }
        let Some(addr) = t.payload(index_record)? else {
            if self.aliases {
                return Err(FieldError::NullReference.into());
            }
            return Err(invalid("null vector address"));
        };
        // RemoveItemsInternal slices two four-byte parts. Exactly four
        // bytes makes the second slice null. Trailing bytes are ignored.
        if self.aliases && addr.len() < 8 {
            return Err(if addr.len() == 4 {
                FieldError::NullReference
            } else {
                FieldError::IndexOutOfRange
            }
            .into());
        }
        check(self.aliases || addr.len() == 8, "vector address")?;
        let bucket = i32::decode(&addr[..4])?;
        let i = i32::decode(&addr[4..8])?;
        if recursion {
            return Err(LockError::Recursion.into());
        }
        if self.aliases && bucket < 0 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        if self.aliases && i < 0 {
            return Ok(false);
        }
        check(bucket >= 0 && i >= 0, "negative vector address")?;
        let i = i as usize;
        if let Some(mark) = self.nodes.get(&(bucket, i as u32)) {
            check(self.aliases || mark.external == id, "vector id mismatch")?;
            return Ok(true);
        }
        key[0] = 2;
        key[1..].copy_from_slice(&addr[..8]);
        if let Some(meta) = draft.and_then(|d| d.buckets.get(&bucket)) {
            self.groups.entry(bucket).or_insert(*meta);
        }
        let stored;
        let (record, source, bytes) = if let Some(bytes) = draft.and_then(|d| d.node(bucket, i)) {
            (None, None, bytes)
        } else {
            let (record, source) = if let Some(record) = t.lookup(&key)? {
                (record, None)
            } else {
                if self.aliases && t.lookup(&to_index(3, &[&bucket])?)?.is_none() {
                    return Err(FieldError::ArgumentOutOfRange.into());
                }
                // Composer loads the entry nodes on first use. A direct key
                // removal in this draft leaves a cached entry until Graph.Flush.
                // Never reuse a snapshot superseded by another writer.
                let Some(old) = entries
                    .filter(|s| s.incarnation == t.incarnation && s.successor.get().is_none())
                else {
                    return Ok(false);
                };
                let Some(previous) = old.get(&to_index(3, &[&bucket])?)? else {
                    return Ok(false);
                };
                let meta = Bucket::decoder(self.clr)(&previous)?;
                if meta.number != bucket
                    || meta.entry != i
                    || old.get(&to_index(4, &[&id])?)?.as_deref() != Some(&addr[..])
                {
                    return Ok(false);
                }
                let Some(record) = old.lookup(&key)? else {
                    return Ok(false);
                };
                let current = self.group(t, bucket)?;
                check(
                    current.entry == i && current.count == meta.count,
                    "changed HNSW entry",
                )?;
                (record, Some(old.clone()))
            };
            let Some(bytes) = source.as_deref().unwrap_or(t).payload(record)? else {
                return Ok(false);
            };
            stored = bytes;
            (Some(record), source, &stored[..])
        };
        let (node, pos) = Node::decode::<false>(bytes, i)?;
        check(self.aliases || node.id == id, "vector id mismatch")?;
        if !self.aliases && node.deleted && restoring.is_none() {
            let group = self.group(t, bucket)?;
            check(i < group.count, "invalid vector bucket")?;
        }
        if node.deleted && restoring.is_none() {
            return Ok(true);
        }
        // A persisted CLR counter can already include the rolled-back mark.
        // Keep the address bounds strict and never write an unreadable Int32.
        let clr = self.clr;
        let replay = self.aliases;
        let group = self.group(t, bucket)?;
        check(i < group.count, "invalid vector bucket")?;
        if replay && let Some(target) = restoring {
            // Each Composer writes its own counter, even when the other
            // precision has just flushed a different node in this bucket.
            group.deleted = target.deleted;
        } else if !node.deleted {
            check(
                group.deleted < i32::MAX as usize && (clr || group.deleted < group.count),
                "invalid vector bucket",
            )?;
            group.deleted += 1;
        }
        self.nodes.insert(
            (bucket, i as u32),
            Mark {
                external: id,
                node_external: node.id,
                record,
                source,
                flag: u32::try_from(pos).map_err(|_| invalid("vector node too long"))?,
                legacy: matches!(bytes.get(pos + 1), None | Some(1)),
            },
        );
        self.count += 1;
        Ok(true)
    }

    // Resolve every address against the graph that existed before AddItems.
    // In particular, a dangling address must not gain a target in this batch.
    pub(super) fn replacements(
        t: &Table,
        ids: impl IntoIterator<Item = i64>,
        clr: bool,
        draft: Option<&GraphDraft>,
    ) -> Result<Self> {
        let mut batch = Self {
            replaced: Some(Vec::new()),
            ..Self::new(clr)
        };
        for id in ids {
            check(
                batch.stage_node(t, id, None, false, None, draft)?,
                "missing node",
            )?;
        }
        Ok(batch)
    }

    // A neighbor rewrite may move the flag and the physical record. Fold the
    // deletion into that rewrite, retaining offsets only for untouched nodes.
    pub(super) fn merge_insertions(&mut self, outputs: &mut [super::build::Output]) -> Result<()> {
        for out in outputs {
            let b = &mut out.job.meta;
            let Some(group) = self.groups.get_mut(&b.number) else {
                continue;
            };
            for (index, bytes) in &mut out.updates {
                if *index < group.count
                    && let Some(mark) = self.nodes.remove(&(b.number, *index as u32))
                {
                    let (node, flag) = Node::decode::<false>(bytes, *index)?;
                    check(
                        node.id == mark.external,
                        "rewritten HNSW node changed owner",
                    )?;
                    bytes[flag] = 1;
                }
            }
            group.count = b.count;
            group.entry = b.entry;
            b.deleted = group.deleted;
        }
        Ok(())
    }

    pub(super) fn includes_bucket(&self, number: i32) -> bool {
        self.groups.contains_key(&number)
    }

    pub(super) fn pending(&self) -> Vec<Target> {
        let mut out = Vec::with_capacity(self.count);
        for (&(bucket, index), mark) in &self.nodes {
            out.push(Target {
                external: mark.external,
                node_external: mark.node_external,
                bucket,
                index: index as usize,
                deleted: self.groups[&bucket].deleted,
                source: mark.source.clone(),
            });
        }
        out
    }

    pub(super) fn buckets(&self) -> impl Iterator<Item = &Bucket> {
        self.groups.values()
    }

    pub(super) fn marked(&self) -> impl Iterator<Item = (i32, usize)> + '_ {
        self.nodes.keys().map(|&(bucket, id)| (bucket, id as usize))
    }

    // Rebuild offsets under the current writer lock. Do not write the old
    // prefix yet. Another interrupted RemoveItems must leave it private.
    pub(super) fn restore(&mut self, t: &Table, pending: &[Target]) -> Result<()> {
        for target in pending {
            let found = self.stage_node(
                t,
                target.external,
                target.source.as_ref(),
                false,
                Some(target),
                None,
            )?;
            let mark = self.nodes.get(&(target.bucket, target.index as u32));
            check(
                found
                    && mark.is_some_and(|m| {
                        m.external == target.external && m.node_external == target.node_external
                    }),
                "pending vector deletion no longer matches its node",
            )?;
        }
        Ok(())
    }

    pub(super) fn record_changes(
        &self,
        mut entry: impl FnMut(i32, usize),
        dirty: &mut BTreeSet<i32>,
    ) {
        for (&number, group) in &self.groups {
            dirty.insert(number);
            if self.nodes.contains_key(&(number, group.entry as u32)) {
                entry(number, group.entry);
            }
        }
    }

    pub(super) fn refresh(&mut self, t: &Table, dirty: &BTreeSet<i32>) -> Result<()> {
        // Graph.Changed survives a node-cache flush. Rewriting just the
        // bucket is observable when full replacements always append.
        if t.append_only {
            for &number in dirty {
                self.group(t, number)?;
            }
        }
        Ok(())
    }

    // An untouched replacement can refer to an earlier private node or
    // a persisted one. Copy a persisted payload only on its first edit.
    pub(super) fn stage_draft(&self, t: &Table, draft: &mut GraphDraft) -> Result<()> {
        for (&(number, i), mark) in &self.nodes {
            let bytes = match draft.nodes.entry((number, i as usize)) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(
                    t.value(mark.record.ok_or_else(|| invalid("missing draft node"))?)?
                        .ok_or_else(|| invalid("missing node"))?,
                ),
            };
            mark.set_deleted(bytes);
        }
        draft
            .buckets
            .extend(self.groups.iter().map(|(&n, &b)| (n, b)));
        Ok(())
    }

    pub(super) fn stage_removals(t: &Table, draft: &mut GraphDraft, ids: &[i64]) -> Result<usize> {
        let mut batch = Self::new(true);
        for &id in ids {
            check(
                batch.stage_node(t, id, None, false, None, Some(draft))?,
                "missing node",
            )?;
        }
        batch.stage_draft(t, draft)?;
        Ok(batch.count)
    }

    pub(super) fn apply(&self, t: &mut Table) -> Result<()> {
        let mut nodes = self.nodes.iter().peekable();
        for (&number, group) in &self.groups {
            while let Some((&(_, i), mark)) = nodes.next_if(|&(&(bucket, _), _)| bucket == number) {
                let record = mark.record.ok_or_else(|| invalid("missing stored node"))?;
                if mark.source.is_none() && !t.append_only && !mark.legacy {
                    check(
                        t.patch_part(record, mark.flag, &[1])?,
                        "missing deletion flag",
                    )?;
                } else {
                    let mut bytes = mark
                        .source
                        .as_deref()
                        .unwrap_or(t)
                        .value(record)?
                        .ok_or_else(|| invalid("missing node"))?;
                    mark.set_deleted(&mut bytes);
                    t.put(key2(number, i as usize)?, Some(&bytes))?;
                }
            }
            t.put(to_index(3, &[&number])?, Some(&group.pack()))?;
        }
        Ok(())
    }
}

impl Mark {
    fn set_deleted(&self, bytes: &mut Vec<u8>) {
        let pos = self.flag as usize;
        bytes[pos] = 1;
        if self.legacy {
            // NodeDB.BiserEncode emits an empty protected dictionary
            // for both older nodes and explicitly null dictionaries.
            bytes.truncate(pos + 1);
            bytes.extend([0, 0]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::biser::{collection, unpack_collection};

    #[test]
    fn flag_scan_checks_all_layers_including_rotated_frames() -> Result<()> {
        for size in [0, 1, 63, 64, 127, 128, 255, 8192, 16384] {
            let peers = (0..size).collect::<Vec<_>>();
            let source = Node {
                id: i64::MIN,
                links: vec![peers.clone(), vec![1, 2]],
                deleted: size % 2 == 0,
                protected: vec![(0, peers), (1, vec![1])],
            };
            let bytes = source.pack(7);
            let (full, position) = Node::unpack(&bytes, 7)?;
            let (mark, flag) = Node::decode::<false>(&bytes, 7)?;
            assert_eq!(source.links, full.links);
            assert_eq!(source.protected, full.protected);
            assert_eq!(mark.id, source.id);
            assert_eq!(mark.deleted, source.deleted);
            assert_eq!(position, flag);
            assert_eq!(bytes[flag], u8::from(source.deleted));
            assert!(mark.links.is_empty() && mark.protected.is_empty());
            for end in [0, flag, flag + 2, bytes.len() - 1] {
                assert!(Node::unpack(&bytes[..end], 7).is_err());
                assert!(Node::decode::<false>(&bytes[..end], 7).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn flag_scan_rejects_bad_edges_and_invalid_protection_levels() {
        for (layers, protection) in [
            (vec![0, 1, 1], vec![]),        // negative neighbour
            (vec![0, 1, 128], vec![]),      // unfinished varint
            (vec![0, 0], vec![2, 0, 0]),    // nonexistent level
            (vec![0, 0], vec![0, 0, 1, 1]), // negative protected neighbour
        ] {
            let mut bytes = Vec::new();
            collection(layers, &mut bytes);
            bytes.extend([0, 0, 20, 0]);
            collection(protection, &mut bytes);
            let error = Node::unpack(&bytes, 0).err().unwrap();
            let flag_error = Node::decode::<false>(&bytes, 0).err().unwrap();
            assert_eq!(error.to_string(), flag_error.to_string());
        }
    }

    #[test]
    fn single_byte_collection_lengths_borrow_the_input() -> Result<()> {
        for size in [0, 1, 127, 128, 16383, 16384] {
            let data = (0..size).map(|i| i as u8).collect::<Vec<_>>();
            let mut bytes = vec![];
            collection(data.clone(), &mut bytes);
            bytes.push(42);
            let mut input = bytes.as_slice();
            let frame = unpack_collection(&mut input)?;
            assert_eq!(&*frame, data.as_slice());
            assert_eq!(matches!(frame, std::borrow::Cow::Borrowed(_)), size < 128);
            assert_eq!(input, &[42]);
        }
        Ok(())
    }
}
