//! Write-side generation path for the resources table. The CLR keeps
//! the last path across commits. FastUpdates writes exact sizes but
//! leaves those nodes' remembered reservations unchanged until reload.
use super::{Link, Table, Tree};
use crate::{Result, invalid};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Entry {
    link: Link,
    reserved: usize,
}

#[derive(Clone, Default)]
pub(crate) struct ResourcePath {
    path: Vec<Entry>,
    // Maximum size needed when a batch first leaves an edited branch.
    flushed: HashMap<usize, usize>,
}

fn capacity(children: usize) -> usize {
    5 + children.next_power_of_two() * 7
}

impl ResourcePath {
    fn leave(&mut self, tree: &Tree, depth: usize) {
        for entry in self.path.drain(depth..) {
            if let Link::Draft(id) = entry.link {
                let line = &tree.staged[id];
                let size = capacity(line.edges.len());
                if line.original.is_some() && size > entry.reserved {
                    self.flushed
                        .entry(id)
                        .and_modify(|v| *v = (*v).max(size))
                        .or_insert(size);
                }
            }
        }
    }

    pub(crate) fn visit(&mut self, table: &Table, key: &[u8]) -> Result<()> {
        let tree = table
            .tree
            .as_ref()
            .ok_or_else(|| invalid("missing resources tree"))?;
        let mut link = tree.first;
        for depth in 0..=key.len() {
            let line = tree.line(table, link)?;
            let previous = self.path.get(depth).copied();
            let same=previous.is_some_and(|entry|entry.link==link||
                matches!(entry.link,Link::Node(p) if line.original.is_some_and(|(address,_)|address==p)));
            if same {
                self.path[depth].link = link;
            } else {
                self.leave(tree, depth);
                self.path.push(Entry {
                    link,
                    reserved: line.original.map_or(5, |(_, n)| n),
                });
            }
            let Some(label) = key.get(depth) else {
                break;
            };
            let Ok(edge) = line.position(*label) else {
                break;
            };
            link = line.edges[edge].link();
            if matches!(link, Link::Leaf(_)) {
                break;
            }
        }
        Ok(())
    }

    // Build an arena-indexed lookup just once, including for a 64 KiB path.
    pub(super) fn reservations(&self, count: usize) -> Vec<Option<usize>> {
        let mut sizes = vec![None; count];
        for entry in &self.path {
            if let Link::Draft(id) = entry.link {
                sizes[id] = Some(entry.reserved);
            }
        }
        sizes
    }

    pub(super) fn size(
        &self,
        id: usize,
        old: Option<usize>,
        used: usize,
        reuse: bool,
    ) -> (usize, bool) {
        let reserved = old.unwrap_or(5);
        if !reuse {
            return (used.max(reserved), false);
        }
        let required =
            capacity((used - 5) / 7).max(self.flushed.get(&id).copied().unwrap_or_default());
        (reserved.max(required), required <= reserved)
    }

    pub(super) fn finish(&mut self, staged: &super::Arena, addresses: &[u64], reuse: bool) {
        for entry in &mut self.path {
            if let Link::Draft(id) = entry.link {
                entry.link = Link::Node(addresses[id]);
                if reuse && let Some((_, size)) = staged[id].original {
                    entry.reserved = size;
                }
            }
        }
        self.flushed = HashMap::new();
    }
}
