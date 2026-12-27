//! A replacement keeps the key set and trie topology unchanged. Stage
//! only changed record metadata until a structural edit needs a full draft.
use super::{Arc, LTrie, Record, Storage, check, codec, pointer, read};
use crate::{Result, invalid};

impl<S: Storage> LTrie<S> {
    pub(super) fn record_at(&self, key: &[u8], committed: bool) -> Option<Record> {
        if !committed && let Some(&rec) = self.replacements.get(key) {
            return Some(rec);
        }
        self.index(committed).get(key).copied()
    }

    pub(super) fn replace_existing(
        &mut self,
        key: &[u8],
        value: Option<&[u8]>,
        old: Record,
    ) -> Result<Record> {
        let record = self.write_detached(key, value, Some(old))?;
        self.replacements.insert(key.to_vec(), record);
        Ok(record)
    }

    pub(super) fn merge_replacements(&mut self) {
        if self.replacements.is_empty() {
            return;
        }
        let draft = Arc::make_mut(&mut self.draft);
        for (key, rec) in std::mem::take(&mut self.replacements) {
            draft.insert(key, rec);
        }
    }

    // The draft stays frozen during prepare and finish. Release the old
    // reference before merging replacements to avoid cloning untouched keys.
    pub(super) fn publish_index(&mut self) {
        if !self.replacements.is_empty() {
            debug_assert!(Arc::ptr_eq(&self.committed, &self.draft));
            self.committed = Arc::default();
            self.merge_replacements();
        }
        self.committed = self.draft.clone();
    }

    pub(super) fn stage_replacements(&mut self) -> Result<()> {
        for (key, rec) in &self.replacements {
            let old = self
                .committed
                .get(key)
                .ok_or_else(|| invalid("missing replacement key"))?;
            if old.ptr == rec.ptr {
                continue;
            }
            // Read against the committed root, even if another child in the
            // same node already has a pending replacement in this transaction.
            let (node, pos) = self.record_slot(key, old.ptr)?;
            let bytes = rec.ptr.to_be_bytes();
            let link = &bytes[8 - self.width..];
            if self.width < 8 && pos >= 1u64 << (self.width * 8) {
                // The node begins below the pointer limit but its last
                // child slot can cross that limit. The undo offset must fit.
                let mut patch = read(
                    &self.storage,
                    false,
                    node,
                    (pos - node) as usize + self.width,
                )?;
                patch[(pos - node) as usize..].copy_from_slice(link);
                self.storage.table_write_by_offset(node, &patch)?;
            } else {
                self.storage.table_write_by_offset(pos, link)?;
            }
        }
        Ok(())
    }

    fn record_slot(&self, key: &[u8], expected: u64) -> Result<(u64, u64)> {
        let width = self.width;
        let slot = width + 2;
        let mut node = pointer(&self.link);
        // Each descent consumes one byte, including for a long shared prefix.
        for depth in 0..=key.len() {
            let bytes = codec::read_node(node, width, |p, n| read(&self.storage, true, p, n))?;
            let Some(&label) = key.get(depth) else {
                check(
                    pointer(&bytes[..width]) == expected,
                    "terminal link changed",
                )?;
                return Ok((node, node + 2));
            };
            let (i, child) = bytes[width..]
                .chunks_exact(slot)
                .enumerate()
                .find(|(_, c)| c[0] == label && pointer(&c[2..]) != 0)
                .ok_or_else(|| invalid("missing trie branch"))?;
            let addr = pointer(&child[2..]);
            match child[1] {
                0 => node = addr,
                1 => {
                    check(addr == expected, "leaf link changed")?;
                    return Ok((node, node + 2 + (width + i * slot + 2) as u64));
                }
                _ => return Err(invalid("invalid child flag")),
            }
        }
        Err(invalid("missing terminal record"))
    }
}
