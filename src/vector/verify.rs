//! Read-only consistency checks for the graph, independently of any
//! application-provided coordinate loader.
use super::{Node, Table, Transaction};
use crate::{Decode, Result, Rows, Scan, check, invalid};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VectorTableStats {
    pub buckets: u64,
    /// Includes superseded nodes which are still part of the graph.
    pub nodes: u64,
    pub deleted: u64,
    /// Number of index rows, including IDs currently marked deleted.
    pub ids: u64,
    /// Expected for external storage. Does not imply a corrupt graph.
    pub ids_without_payload: u64,
    /// Multiple keys among prefixes 5, 6, 7. Their relative age is unknown.
    pub ids_with_multiple_payloads: u64,
}
struct Slot {
    id: i64,
    levels: usize,
    deleted: bool,
}

fn address(key: &[u8]) -> Result<(usize, usize)> {
    check(key.len() == 8, "wrong HNSW address length")?;
    let bucket = i32::decode(&key[..4])?;
    let node = i32::decode(&key[4..])?;
    check(bucket >= 0 && node >= 0, "negative HNSW address")?;
    Ok((bucket as usize, node as usize))
}
type Stream<'a> = Rows<'a, Vec<u8>, Vec<u8>>;
fn scan(table: &Arc<Table>, prefix: u8) -> Result<Stream<'_>> {
    Ok(Rows::new(
        table.clone(),
        Scan::default().prefix(prefix)?.pin_snapshot(),
    ))
}
fn next_payload(rows: &mut Stream<'_>) -> Result<Option<i64>> {
    let Some(row) = rows.next().transpose()? else {
        return Ok(None);
    };
    check(row.key.len() == 9, "invalid vector payload key")?;
    i64::decode(&row.key[1..]).map(Some)
}
fn visit_nodes(
    table: &Arc<Table>,
    draft: Option<&super::draft::GraphDraft>,
    mut visit: impl FnMut(usize, usize, Node) -> Result<()>,
) -> Result<()> {
    let mut changes = draft.into_iter().flat_map(|d| d.nodes.iter()).peekable();
    for row in scan(table, 2)? {
        let row = row?;
        let (bucket, index) = address(&row.key[1..])?;
        let key = (bucket as i32, index);
        while let Some((&(b, i), bytes)) = changes.next_if(|&(&k, _)| k < key) {
            visit(b as usize, i, Node::unpack(bytes, i)?.0)?;
        }
        if let Some((_, bytes)) = changes.next_if(|&(&k, _)| k == key) {
            visit(bucket, index, Node::unpack(bytes, index)?.0)?;
            continue;
        }
        let bytes = row
            .value_bytes()?
            .ok_or_else(|| invalid("null vector node"))?;
        visit(bucket, index, Node::unpack(bytes, index)?.0)?;
    }
    for (&(b, i), bytes) in changes {
        visit(b as usize, i, Node::unpack(bytes, i)?.0)?;
    }
    Ok(())
}
impl Transaction<'_> {
    /// Inspect a dedicated HNSW table without requesting or decompressing
    /// coordinates. Validates node numbering, deletion counts, adjacency
    /// targets and external ID links. Memory is proportional to actual nodes.
    /// This does not establish graph recall, connectivity or payload validity.
    pub fn verify_vector_table(&self, name: &str) -> Result<VectorTableStats> {
        let table = self.read(name)?;
        let draft = self.net8_vectors.drafts.get(name);
        let buckets = self.graph_buckets(name, &table, false)?;
        let mut stats = VectorTableStats {
            buckets: buckets.len() as u64,
            ..Default::default()
        };
        let mut nodes: Vec<Vec<Slot>> = buckets.iter().map(|_| Vec::new()).collect();
        let position = |id: usize| -> Result<usize> {
            if buckets.get(id).is_some_and(|b| b.number as usize == id) {
                return Ok(id);
            }
            buckets
                .binary_search_by_key(&id, |b| b.number as usize)
                .map_err(|_| invalid("HNSW node outside directory"))
        };
        // Allocate only for observed records. Counts in a damaged header
        // could be orders of magnitude larger than the underlying file.
        visit_nodes(&table, draft, |bucket, index, node| {
            let slots = &mut nodes[position(bucket)?];
            check(slots.len() == index, "gap in HNSW node sequence")?;
            slots.push(Slot {
                id: node.id,
                levels: node.links.len(),
                deleted: node.deleted,
            });
            stats.nodes += 1;
            stats.deleted += u64::from(node.deleted);
            Ok(())
        })?;
        for (b, slots) in buckets.iter().zip(&nodes) {
            check(
                b.count == slots.len() && b.entry < slots.len(),
                "incomplete HNSW bucket",
            )?;
            check(
                slots.iter().filter(|s| s.deleted).count() == b.deleted,
                "HNSW deleted count mismatch",
            )?;
        }
        // A second pass checks even forward references without retaining
        // adjacency lists for an entire graph.
        visit_nodes(&table, draft, |bucket, index, node| {
            let slots = &nodes[position(bucket)?];
            for (level, peers) in node
                .links
                .iter()
                .enumerate()
                .chain(node.protected.iter().map(|(level, peers)| (*level, peers)))
            {
                for &peer in peers {
                    check(
                        peer != index && slots.get(peer).is_some_and(|s| s.levels > level),
                        "invalid HNSW link",
                    )?;
                }
            }
            Ok(())
        })?;
        // Merge sorted payload keys with the external ID scan. Do not fetch
        // or interpret the coordinates, even if a loader was configured.
        let mut sources = [scan(&table, 5)?, scan(&table, 6)?, scan(&table, 7)?];
        let mut next = [None; 3];
        for (id, source) in next.iter_mut().zip(&mut sources) {
            *id = next_payload(source)?;
        }
        let mut active = 0;
        for row in scan(&table, 4)? {
            let row = row?;
            check(row.key.len() == 9, "invalid vector ID key")?;
            let id = i64::decode(&row.key[1..])?;
            let (bucket, index) = address(
                row.value_bytes()?
                    .ok_or_else(|| invalid("null vector address"))?,
            )?;
            let slot = nodes
                .get(position(bucket)?)
                .and_then(|b| b.get(index))
                .ok_or_else(|| invalid("missing HNSW node"))?;
            check(slot.id == id, "HNSW external ID mismatch")?;
            stats.ids += 1;
            active += u64::from(!slot.deleted);
            let mut matches = 0;
            for (key, source) in next.iter_mut().zip(&mut sources) {
                if let Some(value) = *key {
                    check(value >= id, "orphan vector payload")?;
                    if value == id {
                        matches += 1;
                        *key = next_payload(source)?;
                    }
                }
            }
            stats.ids_without_payload += u64::from(matches == 0);
            stats.ids_with_multiple_payloads += u64::from(matches > 1);
        }
        check(next.iter().all(Option::is_none), "trailing vector payload")?;
        check(
            active == stats.nodes - stats.deleted,
            "unindexed live HNSW node",
        )?;
        Ok(stats)
    }
}
