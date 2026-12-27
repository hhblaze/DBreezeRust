//! Composer keeps the changed nodes and bucket directory private until
//! Graph.Flush. The address and coordinate records already belong to LTrie.
//! Keep just the latest packed edit per node, never a copy of the whole graph.
use super::{Bucket, Node, Table, Transaction, key2};
use crate::{Result, check, data_types::to_index};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct GraphDraft {
    pub buckets: BTreeMap<i32, Bucket>,
    pub nodes: BTreeMap<(i32, usize), Vec<u8>>,
}

impl GraphDraft {
    pub fn node(&self, bucket: i32, index: usize) -> Option<&[u8]> {
        self.nodes.get(&(bucket, index)).map(Vec::as_slice)
    }

    fn write(self, table: &mut Table) -> Result<()> {
        let mut nodes = self.nodes.into_iter().peekable();
        for (number, bucket) in self.buckets {
            while let Some(((_, index), bytes)) = nodes.next_if(|((b, _), _)| *b == number) {
                table.replace_value(key2(number, index)?, Some(&bytes))?;
            }
            table.replace_value(to_index(3, &[&number])?, Some(&bucket.pack()))?;
        }
        check(nodes.next().is_none(), "HNSW node outside draft directory")
    }
}

impl super::Source<'_> {
    pub(super) fn node(self, table: &Table, bucket: i32, index: usize) -> Result<Node> {
        match self.draft.and_then(|d| d.node(bucket, index)) {
            Some(bytes) => Ok(Node::unpack(bytes, index)?.0),
            None => super::vector_node(table, bucket, index),
        }
    }
}

impl Transaction<'_> {
    pub(super) fn graph_buckets(
        &self,
        name: &str,
        table: &Arc<Table>,
        clr: bool,
    ) -> Result<Vec<Bucket>> {
        let mut buckets =
            Self::decode_bucket_rows(table, Bucket::decoder(clr))?.collect::<Result<Vec<_>>>()?;
        if let Some(graph) = self.net8_vectors.drafts.get(name) {
            for (&number, bucket) in &graph.buckets {
                check(
                    clr || bucket.deleted <= bucket.count,
                    "invalid vector bucket",
                )?;
                match buckets.binary_search_by_key(&number, |b| b.number) {
                    Ok(i) => buckets[i] = *bucket,
                    Err(i) => buckets.insert(i, *bucket),
                }
            }
        }
        Ok(buckets)
    }

    // RemoveAllKeys and a successful file transfer end the CLR parameter
    // lifetime even when a search has already persisted the graph draft.
    pub(crate) fn discard_cleared_graph(&mut self, name: &str) {
        self.vector_rng.remove(name);
        if self.net8_vectors.forget_table(name) {
            self.vector_loaders.remove(name);
            self.vector_settings.remove(name);
            self.quantization.remove(name);
        }
    }

    pub(super) fn flush_graph_draft(&mut self, name: &str) -> Result<()> {
        if let Some(draft) = self.net8_vectors.drafts.remove(name) {
            // A partial write must force rollback even when the error comes
            // from the cleanup of a failed search.
            let previous = std::mem::replace(&mut self.net8_vectors.incomplete, true);
            draft.write(&mut *self.write(name)?)?;
            self.net8_vectors.incomplete = previous;
        }
        Ok(())
    }
}
