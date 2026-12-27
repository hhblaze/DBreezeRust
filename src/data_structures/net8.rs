//! DBreeze.Net8 1.144 DataAsTree receiver and sequence adapters.
use super::{DataAsTree, TreeNode};
use crate::{Result, Transaction, check, invalid};

impl TreeNode {
    pub fn new_net8(name: Option<&str>, content: Option<Vec<u8>>) -> Result<Self> {
        Self::new(name.unwrap_or_default(), content)
    }
}

/// A transaction-scoped tree with .NET node receivers and block reads.
/// Keep nodes within their originating tree. Roll back on storage errors.
pub struct Net8DataAsTree<'a, 'engine> {
    pub root: TreeNode,
    inner: DataAsTree<'a, 'engine>,
}
impl<'a, 'engine> Net8DataAsTree<'a, 'engine> {
    pub fn new(
        table: impl Into<String>,
        tx: Option<&'a mut Transaction<'engine>>,
        maximal_insert_speed: bool,
    ) -> Result<Self> {
        let tx = tx.ok_or_else(|| invalid("Transaction is null"))?;
        Ok(Self {
            root: TreeNode {
                node_id: 0,
                parent_node_id: 0,
                node_name: String::new(),
                node_content: None,
                content_ref: None,
                attached: true,
            },
            inner: DataAsTree::new(table, tx, maximal_insert_speed),
        })
    }

    /// Access the transaction for inspecting the counter and raw indexes.
    pub fn transaction(&self) -> &Transaction<'engine> {
        self.inner.tx
    }

    fn parent(&self, node: Option<&TreeNode>) -> Result<i64> {
        let node = node.unwrap_or(&self.root);
        check(node.attached, "RootNode or Transaction is null")?;
        Ok(node.node_id)
    }
    pub fn get_node_by_parent_id_and_node_id(
        &self,
        parent: i64,
        id: i64,
    ) -> Result<Option<TreeNode>> {
        self.inner.get_node_by_parent_id_and_node_id(parent, id)
    }
    pub fn get_children(&self, node: Option<&TreeNode>) -> Result<Vec<TreeNode>> {
        let id = self.parent(node)?;
        self.inner.get_children(id)
    }
    pub fn read_out_all_children_nodes_from_current_recursively(
        &self,
        node: Option<&TreeNode>,
    ) -> Result<Vec<TreeNode>> {
        let id = self.parent(node)?;
        self.inner
            .read_out_all_children_nodes_from_current_recursively(id)
    }
    pub fn get_nodes_by_name(&self, prefix: &str) -> Result<Vec<TreeNode>> {
        if prefix.is_empty() {
            return Ok(vec![]);
        }
        self.inner.get_nodes_by_name(prefix)
    }
    /// The first level is the ordered range of structure rows for this parent.
    pub fn get_first_level_children_nodes_by_parent_id(
        &self,
        parent: i64,
    ) -> Result<Vec<TreeNode>> {
        self.inner.get_children(parent)
    }
    /// Read the node's saved descriptor. A length change allocates a fresh block.
    pub fn get_content(&self, node: &TreeNode) -> Result<Option<Vec<u8>>> {
        self.parent(Some(node))?;
        let Some(address) = node.content_ref else {
            return Ok(None);
        };
        self.inner
            .structure()?
            .select_data_block_net8(Some(&address))
    }

    /// None selects the implicit root as receiver.
    pub fn add_node<'n>(
        &mut self,
        receiver: Option<&TreeNode>,
        node: Option<&'n mut TreeNode>,
    ) -> Result<&'n mut TreeNode> {
        let parent = self.parent(receiver)?;
        let node = node.ok_or_else(|| invalid("Nodes is not supplied"))?;
        self.inner.add_nodes(parent, std::slice::from_mut(node))?;
        Ok(node)
    }
    pub fn add_nodes<'n>(
        &mut self,
        receiver: Option<&TreeNode>,
        nodes: impl IntoIterator<Item = Option<&'n mut TreeNode>>,
    ) -> Result<()> {
        let parent = self.parent(receiver)?;
        self.add(parent, nodes.into_iter())
    }

    /// Open a single-use source once. Publish each completed node before
    /// asking for the next one so a failed producer leaves a valid prefix.
    pub fn add_nodes_enumerable<I>(
        &mut self,
        receiver: Option<&TreeNode>,
        mut source: impl FnMut() -> I,
    ) -> Result<()>
    where
        I: IntoIterator<Item = Option<TreeNode>>,
    {
        let parent = self.parent(receiver)?;
        self.add(parent, source().into_iter())
    }

    /// A fallible producer can inspect the tree or insert an explicit ID
    /// between yields. None ends the sequence. Errors retain completed nodes.
    pub fn try_add_nodes_with(
        &mut self,
        receiver: Option<&TreeNode>,
        mut next: impl FnMut(&mut Self) -> Result<Option<TreeNode>>,
    ) -> Result<()> {
        let parent = self.parent(receiver)?;
        let mut any = false;
        while let Some(mut item) = next(self)? {
            self.inner
                .add_nodes(parent, std::slice::from_mut(&mut item))?;
            any = true;
        }
        check(any, "Nodes are not supplied")
    }

    fn add<N: std::borrow::BorrowMut<TreeNode>>(
        &mut self,
        parent: i64,
        nodes: impl Iterator<Item = Option<N>>,
    ) -> Result<()> {
        let mut any = false;
        for node in nodes {
            let mut item = node.ok_or_else(|| invalid("Node can't be empty"))?;
            self.inner
                .add_nodes(parent, std::slice::from_mut(item.borrow_mut()))?;
            any = true;
        }
        check(any, "Nodes are not supplied")
    }
    pub fn remove(&mut self, node: &TreeNode) -> Result<()> {
        self.remove_node(node.parent_node_id, node.node_id)
    }
    pub fn remove_node(&mut self, parent: i64, id: i64) -> Result<()> {
        self.inner.remove_node(parent, id)?;
        Ok(())
    }
}
