//! Hierarchical nodes stored in DBreeze's DataAsTree nested tables.
use crate::{BlockAddress, Decode, NestedRead, Result, Scan, Transaction, check, invalid};
use std::collections::{BTreeMap, BTreeSet};

mod net8;
pub use net8::Net8DataAsTree;

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub node_id: i64,
    pub parent_node_id: i64,
    pub node_name: String,
    /// Payload for insertion. Loaded nodes keep a lazy block address instead.
    pub node_content: Option<Vec<u8>>,
    content_ref: Option<BlockAddress>,
    attached: bool,
}
impl TreeNode {
    /// Protocol 1 stores a 256-byte UTF-8 name with a zero length byte.
    pub fn new(name: impl Into<String>, content: Option<Vec<u8>>) -> Result<Self> {
        let node = Self {
            node_id: 0,
            parent_node_id: 0,
            node_name: name.into(),
            node_content: content,
            content_ref: None,
            attached: false,
        };
        node.validate()?;
        Ok(node)
    }
    fn validate(&self) -> Result<()> {
        check(
            !self.node_name.is_empty() && self.node_name.len() <= 256,
            "tree node name must contain 1..256 UTF-8 bytes",
        )?;
        check(
            self.node_id == 0 || self.node_id != self.parent_node_id,
            "tree node cannot be its own parent",
        )
    }
    fn decode(key: &[u8], bytes: &[u8]) -> Result<Self> {
        check(
            key.len() == 16 && bytes.len() >= 18 && bytes[0] == 1,
            "invalid tree node",
        )?;
        let n = if bytes[17] == 0 {
            256
        } else {
            bytes[17] as usize
        };
        check(bytes.len() == 18 + n, "invalid tree node name length")?;
        let address: BlockAddress = bytes[1..17].try_into().unwrap();
        let content_ref = address[..8].iter().any(|&v| v != 0).then_some(address);
        Ok(Self {
            node_id: i64::decode(&key[8..])?,
            parent_node_id: i64::decode(&key[..8])?,
            node_name: crate::data_types::strict_string(&bytes[18..18 + n])?,
            node_content: None,
            content_ref,
            attached: true,
        })
    }
    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(18 + self.node_name.len());
        bytes.push(1);
        bytes.extend(self.content_ref.unwrap_or_default());
        bytes.push(self.node_name.len() as u8);
        bytes.extend_from_slice(self.node_name.as_bytes());
        bytes
    }
}

fn key(parent: i64, id: i64) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(16);
    bytes.extend((parent ^ i64::MIN).to_be_bytes());
    bytes.extend((id ^ i64::MIN).to_be_bytes());
    bytes
}
fn lookup(table: &NestedRead<'_>, k: &[u8]) -> Result<Option<TreeNode>> {
    table
        .select::<Vec<u8>>(k)?
        .map(|v| TreeNode::decode(k, &v))
        .transpose()
}
fn children(table: &NestedRead<'_>, parent: i64) -> Result<Vec<TreeNode>> {
    table
        .scan::<Vec<u8>, Vec<u8>>(Scan::default().prefix(parent)?)
        .map(|row| {
            let row = row?;
            TreeNode::decode(
                &row.key,
                row.value_bytes()?.ok_or_else(|| invalid("missing node"))?,
            )
        })
        .collect()
}
struct NameEdit {
    key: Vec<u8>,
    old: Option<String>,
    new: Option<String>,
}

type NameEntry = (Vec<u8>, Vec<u8>);

fn find_name(
    names: &NestedRead<'_>,
    changes: &BTreeMap<Vec<u8>, Vec<u8>>,
    expected: Vec<u8>,
    key: &[u8],
) -> Result<Option<NameEntry>> {
    let contains = |refs: &[u8]| refs.as_chunks::<16>().0.iter().any(|k| k == key);
    if let Some(refs) = changes.get(&expected) {
        if contains(refs) {
            return Ok(Some((expected, refs.clone())));
        }
    } else if let Some(refs) = names.select::<Vec<u8>>(expected.as_slice())? {
        check(refs.len().is_multiple_of(16), "truncated name index")?;
        if contains(&refs) {
            return Ok(Some((expected, refs)));
        }
    }
    // Only fall back to a scan on a miss, e.g. after changing tr-TR to en-US.
    // Earlier changes in the same batch shadow the original index entries.
    if let Some((name, refs)) = changes.iter().find(|(_, refs)| contains(refs)) {
        return Ok(Some((name.clone(), refs.clone())));
    }
    for row in names.scan::<Vec<u8>, Vec<u8>>(Scan::default()) {
        let row = row?;
        if changes.contains_key(&row.key) {
            continue;
        }
        let refs = row
            .value_bytes()?
            .ok_or_else(|| invalid("empty name index"))?;
        check(refs.len().is_multiple_of(16), "truncated name index")?;
        if contains(refs) {
            return Ok(Some((row.key.clone(), refs.to_vec())));
        }
    }
    Ok(None)
}

/// A transaction-scoped tree. The implicit root has ID zero. Each write
/// updates the structure, lowercase name index and high-water mark together.
pub struct DataAsTree<'a, 'engine> {
    tx: &'a mut Transaction<'engine>,
    table: String,
    maximal_insert_speed: bool,
}
impl<'a, 'engine> DataAsTree<'a, 'engine> {
    pub fn new(
        table: impl Into<String>,
        tx: &'a mut Transaction<'engine>,
        maximal_insert_speed: bool,
    ) -> Self {
        Self {
            tx,
            table: table.into(),
            maximal_insert_speed,
        }
    }
    fn structure(&self) -> Result<NestedRead<'_>> {
        self.tx.select_table(&self.table, 2u8, 0)
    }
    pub fn get_node_by_parent_id_and_node_id(
        &self,
        parent: i64,
        id: i64,
    ) -> Result<Option<TreeNode>> {
        lookup(&self.structure()?, &key(parent, id))
    }
    pub fn get_content(&self, node: &TreeNode) -> Result<Option<Vec<u8>>> {
        let Some(address) = node.content_ref else {
            return Ok(None);
        };
        let structure = self.structure()?;
        let stored = lookup(&structure, &key(node.parent_node_id, node.node_id))?;
        check(
            stored.is_some_and(|r| r.content_ref == Some(address)),
            "stale node address",
        )?;
        structure.select_data_block(address).map(Some)
    }
    pub fn get_children(&self, parent: i64) -> Result<Vec<TreeNode>> {
        children(&self.structure()?, parent)
    }
    /// The index uses lowercase names. The supplied search prefix is used as-is.
    pub fn get_nodes_by_name(&self, prefix: &str) -> Result<Vec<TreeNode>> {
        let names = self.tx.select_table(&self.table, 3u8, 0)?;
        let structure = self.structure()?;
        let mut result = Vec::new();
        for row in names.scan::<Vec<u8>, Vec<u8>>(Scan::default().prefix(prefix)?) {
            let row = row?;
            let refs = row
                .value_bytes()?
                .ok_or_else(|| invalid("empty name index"))?;
            check(refs.len().is_multiple_of(16), "truncated name index")?;
            for k in refs.as_chunks::<16>().0 {
                if let Some(node) = lookup(&structure, k)? {
                    result.push(node);
                }
            }
        }
        Ok(result)
    }
    pub fn read_out_all_children_nodes_from_current_recursively(
        &self,
        parent: i64,
    ) -> Result<Vec<TreeNode>> {
        let structure = self.structure()?;
        let mut visited = BTreeSet::new();
        let mut stack = children(&structure, parent)?;
        stack.reverse();
        let mut result = Vec::new();
        while let Some(node) = stack.pop() {
            check(
                visited.insert((node.parent_node_id, node.node_id)),
                "cyclic tree node reference",
            )?;
            stack.extend(children(&structure, node.node_id)?.into_iter().rev());
            result.push(node);
        }
        Ok(result)
    }

    /// Automatic IDs use parent. A nonzero ID uses the parent stored in the node.
    /// For an update, populate node_content explicitly to retain the payload.
    pub fn add_node(&mut self, parent: i64, mut node: TreeNode) -> Result<TreeNode> {
        self.add_nodes(parent, std::slice::from_mut(&mut node))?;
        Ok(node)
    }

    /// Apply a slice in one batch. An input error leaves the valid prefix
    /// available for commit. Roll back the transaction on a storage error.
    pub fn add_nodes(&mut self, parent: i64, nodes: &mut [TreeNode]) -> Result<()> {
        let first = nodes
            .first()
            .ok_or_else(|| invalid("Nodes are not supplied"))?;
        first.validate()?;
        self.tx.write(&self.table)?;
        let casing = self.tx.engine.lock()?.config.text_casing;
        let mut last = self
            .tx
            .select::<_, i64>(&self.table, 1u8)?
            .value()?
            .unwrap_or(0);
        let mut tree = self.tx.insert_table(&self.table, 2u8, 0)?;
        if self.maximal_insert_speed {
            tree.technical_set_table_overwrite_is_not_allowed();
        }
        let mut changes = BTreeMap::<Vec<u8>, Option<Vec<u8>>>::new();
        let mut edits = Vec::new();
        let mut input_error = None;
        'batch: for node in nodes {
            if let Err(e) = node.validate() {
                input_error = Some(e);
                break;
            }
            let automatic = node.node_id == 0;
            let owner = if automatic {
                parent
            } else {
                node.parent_node_id
            };
            let mut id = if automatic {
                last.max(owner)
            } else {
                node.node_id
            };
            let (k, previous) = loop {
                if automatic {
                    let Some(next) = id.checked_add(1) else {
                        input_error = Some(crate::utils::FieldError::Overflow.into());
                        break 'batch;
                    };
                    id = next;
                }
                let k = key(owner, id);
                if automatic {
                    // A stale counter may point at an occupied row. Its value
                    // is irrelevant, including a null or malformed payload.
                    if changes.contains_key(&k)
                        || tree.select_row::<_, Vec<u8>>(k.as_slice())?.exists()
                    {
                        continue;
                    }
                    break (k, None);
                }
                let previous = match changes.get(&k) {
                    Some(Some(v)) => Some(TreeNode::decode(&k, v)?),
                    _ => lookup(&tree.as_read(), &k)?,
                };
                break (k, previous);
            };
            // The on-disk index does not store the writer's culture. A
            // content-only edit must preserve the original spelling and order.
            if previous
                .as_ref()
                .is_none_or(|old| old.node_name != node.node_name)
            {
                edits.push(NameEdit {
                    key: k.clone(),
                    old: previous
                        .as_ref()
                        .map(|old| casing.lowercase(&old.node_name)),
                    new: Some(casing.lowercase(&node.node_name)),
                });
            }
            node.content_ref = match node.node_content.as_deref() {
                Some(content) => {
                    let addr = previous.and_then(|old| old.content_ref).filter(|p| {
                        node.content_ref == Some(*p)
                            && u32::from_be_bytes(p[12..].try_into().unwrap()) as usize
                                == content.len()
                    });
                    Some(tree.insert_data_block(addr, content)?)
                }
                None => None,
            };
            node.node_id = id;
            node.parent_node_id = owner;
            node.attached = true;
            last = last.max(id);
            changes.insert(k, Some(node.encode()));
        }
        let changed = !changes.is_empty();
        if changed {
            tree.apply(changes)?;
        }
        drop(tree);
        self.index(edits)?;
        if changed {
            self.tx.insert(&self.table, 1u8, last)?;
        }
        if let Some(error) = input_error {
            return Err(error);
        }
        Ok(())
    }

    fn index(&mut self, edits: Vec<NameEdit>) -> Result<()> {
        let mut names = self.tx.insert_table(&self.table, 3u8, 0)?;
        if self.maximal_insert_speed {
            names.technical_set_table_overwrite_is_not_allowed();
        }
        let mut changes = BTreeMap::<Vec<u8>, Vec<u8>>::new();
        for NameEdit { key, old, new } in edits {
            if let Some(old) = old {
                let found = find_name(&names.as_read(), &changes, old.into_bytes(), &key)?;
                if let Some((name, mut refs)) = found {
                    if new.as_deref().map(str::as_bytes) == Some(name.as_slice()) {
                        continue;
                    }
                    let mut dst = 0;
                    for i in (0..refs.len()).step_by(16) {
                        if refs[i..i + 16] != key {
                            refs.copy_within(i..i + 16, dst);
                            dst += 16;
                        }
                    }
                    refs.truncate(dst);
                    changes.insert(name, refs);
                }
            }
            if let Some(new) = new {
                let entries = match changes.entry(new.into_bytes()) {
                    std::collections::btree_map::Entry::Vacant(e) => {
                        let current = names
                            .select::<Vec<u8>>(e.key().as_slice())?
                            .unwrap_or_default();
                        check(current.len().is_multiple_of(16), "truncated name index")?;
                        e.insert(current)
                    }
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                };
                entries.extend_from_slice(&key);
            }
        }
        if !changes.is_empty() {
            names.apply(
                changes
                    .into_iter()
                    .map(|(k, v)| (k, (!v.is_empty()).then_some(v)))
                    .collect(),
            )?;
        }
        Ok(())
    }
    /// Delete by the IDs held in a node snapshot. The stored name is used
    /// for index cleanup even when the caller has changed its local copy.
    pub fn remove(&mut self, node: &TreeNode) -> Result<bool> {
        self.remove_node(node.parent_node_id, node.node_id)
    }
    /// Deletes one node and its name reference. Children keep their parent ID.
    pub fn remove_node(&mut self, parent: i64, id: i64) -> Result<bool> {
        let k = key(parent, id);
        let mut tree = self.tx.insert_table(&self.table, 2u8, 0)?;
        if self.maximal_insert_speed {
            tree.technical_set_table_overwrite_is_not_allowed();
        }
        let old = lookup(&tree.as_read(), &k)?;
        drop(tree);
        let Some(old) = old else {
            self.index(Vec::new())?;
            return Ok(false);
        };
        let casing = self.tx.engine.lock()?.config.text_casing;
        self.index(vec![NameEdit {
            key: k.clone(),
            old: Some(casing.lowercase(&old.node_name)),
            new: None,
        }])?;
        self.tx
            .insert_table(&self.table, 2u8, 0)?
            .remove_key(k.as_slice())
    }
}
