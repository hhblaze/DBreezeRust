//! Incremental primary LianaTrie. Unchanged edges keep their on-disk address.
//! Draft nodes use an arena so a 65,535-byte common prefix never recurses,
//! including during rollback or drop.
mod arena;
mod resource;
use crate::{
    Result, check, invalid,
    liana_trie::{Payload, Record, Table},
    storage::pointer,
};
use arena::{Arena, Entry};
pub(crate) use resource::ResourcePath;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Bound,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// A storage-only replacement can leave the final edge pointing at a
/// donor record with a different suffix, or leave fewer rows than the count.
/// Never relax validation of parents, terminal records or file offsets.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ReadPolicy {
    #[default]
    Strict,
    ReplacedNet8,
}
impl ReadPolicy {
    fn check_leaf(self, key: &[u8], path: &[u8]) -> Result<()> {
        if self == Self::ReplacedNet8
            && key.len() >= path.len()
            && let Some((_, parent)) = path.split_last()
        {
            return check(key.starts_with(parent), "leaf with wrong parent");
        }
        check(key.starts_with(path), "leaf with wrong prefix")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Link {
    Node(u64),
    Leaf(u64),
    Draft(usize),
}

// A disk link carries a 40-bit address. Draft links carry a process-local
// arena index. Keep 54 bits for either, two for the tag and eight for the
// label. This in-memory representation never enters the file.
#[derive(Clone, Copy)]
struct Edge(u64);
impl Edge {
    const MASK: u64 = (1 << 54) - 1;
    fn new(label: u8, link: Link) -> Self {
        let (tag, value) = match link {
            Link::Node(p) => (0, p),
            Link::Leaf(p) => (1, p),
            Link::Draft(i) => (2, i as u64),
        };
        assert!(value <= Self::MASK);
        Self((label as u64) << 56 | tag << 54 | value)
    }
    fn label(&self) -> u8 {
        (self.0 >> 56) as u8
    }
    fn link(self) -> Link {
        let p = self.0 & Self::MASK;
        match (self.0 >> 54) & 3 {
            0 => Link::Node(p),
            1 => Link::Leaf(p),
            _ => Link::Draft(p as usize),
        }
    }
}

#[derive(Clone, Default)]
struct Line {
    terminal: u64,
    edges: Vec<Edge>,
    // Address and payload size of a previous version, if this node came from disk.
    original: Option<(u64, usize)>,
}
impl Line {
    fn load(t: &Table, ptr: u64) -> Result<Self> {
        Self::read(t, ptr, t.base)
    }
    fn read(t: &Table, ptr: u64, end: u64) -> Result<Self> {
        check(ptr >= 64, "invalid node address")?;
        let len = pointer(&t.read(ptr, 2)?) as usize;
        check(
            (5..=1797).contains(&len) && (len - 5).is_multiple_of(7),
            "invalid node size",
        )?;
        let bytes = t.read(ptr + 2, len)?;
        let terminal = pointer(&bytes[..5]);
        check(
            terminal == 0 || (64..end).contains(&terminal),
            "invalid terminal address",
        )?;
        let mut edges = Vec::with_capacity((len - 5) / 7);
        for edge in bytes[5..].as_chunks::<7>().0 {
            let address = pointer(&edge[2..]);
            if address == 0 {
                continue;
            }
            check((64..end).contains(&address), "invalid child address")?;
            let link = match edge[1] {
                0 => Link::Node(address),
                1 => Link::Leaf(address),
                _ => return Err(invalid("invalid child flag")),
            };
            edges.push(Edge::new(edge[0], link));
        }
        edges.sort_unstable_by_key(Edge::label);
        check(
            !edges.windows(2).any(|p| p[0].label() == p[1].label()),
            "duplicate edge",
        )?;
        Ok(Self {
            terminal,
            edges,
            original: Some((ptr, len)),
        })
    }
    fn position(&self, label: u8) -> std::result::Result<usize, usize> {
        // A full line has every possible label exactly once in sorted order.
        if self.edges.len() == 256 {
            return Ok(label as usize);
        }
        self.edges.binary_search_by_key(&label, Edge::label)
    }
    fn set(&mut self, label: u8, link: Link) {
        match self.position(label) {
            Ok(pos) => self.edges[pos] = Edge::new(label, link),
            Err(pos) => self.edges.insert(pos, Edge::new(label, link)),
        }
    }
    fn attach(&mut self, key: &[u8], depth: usize, ptr: u64) {
        if let Some(&label) = key.get(depth) {
            self.set(label, Link::Leaf(ptr));
        } else {
            self.terminal = ptr;
        }
    }
}

type Address = (u64, u64);
#[derive(Default)]
struct LineCache {
    lines: HashMap<Address, Arc<Line>>,
    fifo: VecDeque<Address>,
}
// The last point path is private to the view. Reading the same node
// through another path can admit it to a bounded cache for this slot.
// An epoch change invalidates that cache but not the private paths.
/// Point cache of one nested root. Counters start over when a new table
/// version opens this cache. Private path hits do not enter these totals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NestedCacheUsage {
    /// Successful node loads, including reads served by the page cache.
    pub decodes: u64,
    /// Reused nodes after admission to the reference FIFO.
    pub hits: u64,
    /// Reused nodes that still needed the version and tag checks.
    pub provisional_hits: u64,
    /// Admission tags displaced by another node.
    pub collisions: u64,
    /// Admitted nodes evicted after filling the FIFO.
    pub evictions: u64,
    /// Current nodes retained across reads.
    pub nodes: usize,
    /// Of these, the nodes admitted to the FIFO.
    pub admitted: usize,
    /// Heap capacity of edge vectors only.
    pub edge_bytes: usize,
}
#[derive(Default)]
pub(crate) struct PointCache(std::sync::Mutex<Admitted>);
#[derive(Default)]
struct Admitted {
    version: std::sync::Weak<Table>,
    epoch: u64,
    usage: NestedCacheUsage,
    tags: HashMap<u16, u64>,
    nodes: HashMap<u64, PointEntry>,
    pending: Vec<u64>,
    fifo: VecDeque<u64>,
}
struct PointEntry {
    line: Arc<Line>,
    // Index in pending for O(1) removal. None means admitted.
    pending: Option<usize>,
}
impl Admitted {
    const LIMIT: usize = 4096;

    // Unadmitted nodes can only stand in for a reload from the same
    // immutable Table. They must still pass through observe() on every
    // access: tag collisions affect which nodes survive a later commit.
    fn known(&mut self, ptr: u64, same: bool) -> Option<Arc<Line>> {
        let entry = self.nodes.get(&ptr)?;
        if entry.pending.is_none() {
            self.usage.hits += 1;
            return Some(entry.line.clone());
        }
        if !same {
            return None;
        }
        let line = entry.line.clone();
        self.usage.provisional_hits += 1;
        if self.observe(ptr) {
            self.admit(ptr, line.clone());
        }
        Some(line)
    }
    fn admit(&mut self, ptr: u64, line: Arc<Line>) {
        if let Some(slot) = self.nodes.get(&ptr).and_then(|v| v.pending) {
            self.pending.swap_remove(slot);
            if let Some(moved) = self.pending.get(slot) {
                self.nodes.get_mut(moved).unwrap().pending = Some(slot);
            }
        } else if self.nodes.len() == Self::LIMIT {
            // The reference FIFO always has priority over provisional
            // entries. Their combined size stays within its old bound.
            let drop = if let Some(spare) = self.pending.pop() {
                spare
            } else {
                self.usage.evictions += 1;
                self.fifo.pop_front().unwrap()
            };
            self.nodes.remove(&drop);
        }
        self.fifo.push_back(ptr);
        self.nodes.insert(
            ptr,
            PointEntry {
                line,
                pending: None,
            },
        );
    }
    fn loaded(&mut self, ptr: u64, line: Arc<Line>, same: bool) -> Arc<Line> {
        self.usage.decodes += 1;
        if self.observe(ptr) {
            // Another reader could have populated the cache while we
            // decoded without the lock. Keep its admitted node.
            if let Some(entry) = self.nodes.get(&ptr)
                && entry.pending.is_none()
            {
                return entry.line.clone();
            }
            self.admit(ptr, line.clone());
        } else if same && self.nodes.len() < Self::LIMIT && !self.nodes.contains_key(&ptr) {
            let slot = self.pending.len();
            self.pending.push(ptr);
            self.nodes.insert(
                ptr,
                PointEntry {
                    line: line.clone(),
                    pending: Some(slot),
                },
            );
        }
        line
    }
    // CommittedReadNodeCacheKey.AdmissionTag in DBreeze.Net8. Only the
    // low 12 bits choose the slot. Collisions evict unconfirmed tags.
    fn tag(&self, ptr: u64) -> u64 {
        let mut tag = ptr ^ self.epoch.wrapping_mul(0x9e3779b97f4a7c15);
        tag ^= tag >> 33;
        tag = tag.wrapping_mul(0xff51afd7ed558ccd);
        (tag ^ (tag >> 33)).max(1)
    }
    fn observe(&mut self, ptr: u64) -> bool {
        let tag = self.tag(ptr);
        let prev = self.tags.insert((tag & 4095) as u16, tag);
        if prev.is_some_and(|p| p != tag) {
            self.usage.collisions += 1;
        }
        prev == Some(tag)
    }
}
impl PointCache {
    pub fn usage(&self) -> Result<NestedCacheUsage> {
        let state = self.0.lock().map_err(|_| invalid("point cache poisoned"))?;
        Ok(NestedCacheUsage {
            nodes: state.nodes.len(),
            admitted: state.fifo.len(),
            edge_bytes: state
                .nodes
                .values()
                .map(|l| l.line.edges.capacity() * size_of::<Edge>())
                .sum(),
            ..state.usage
        })
    }
    fn open(&self, t: &Arc<Table>) -> Result<std::sync::Weak<Table>> {
        let version = Arc::downgrade(t);
        let mut state = self.0.lock().map_err(|_| invalid("point cache poisoned"))?;
        if !state.version.ptr_eq(&version) && (state.epoch == 0 || t.successor.get().is_none()) {
            state.nodes.clear();
            state.fifo.clear();
            state.pending.clear();
            state.tags.clear();
            state.usage = NestedCacheUsage::default();
            // The epoch is local to this cache. It never enters the file.
            state.epoch = state.epoch.wrapping_add(1);
            state.version = version.clone();
        }
        Ok(version)
    }
    fn line(&self, version: &std::sync::Weak<Table>, t: &Table, ptr: u64) -> Result<Arc<Line>> {
        let lock = || self.0.lock().map_err(|_| invalid("point cache poisoned"));
        // The Weak keeps its allocation reserved even after the last
        // strong reference is gone. Address reuse cannot match this tag.
        let same = std::ptr::eq(version.as_ptr(), t);
        {
            let mut state = lock()?;
            if state.version.ptr_eq(version)
                && let Some(line) = state.known(ptr, same)
            {
                return Ok(line);
            }
        }
        let line = Arc::new(Line::read(t, ptr, t.end())?);
        let mut state = lock()?;
        if state.version.ptr_eq(version) {
            return Ok(state.loaded(ptr, line, same));
        }
        Ok(line)
    }
}
// Retain the common prefix and branching node only for the same
// publication. Never follow a cached edge into a newer table.
pub(crate) struct PointPath {
    first: u64,
    key: Vec<u8>,
    lines: Vec<Arc<Line>>,
    version: std::sync::Weak<Table>,
    cache: Arc<PointCache>,
    fixed: bool,
}
impl PointPath {
    pub fn belongs_to(&self, t: &Arc<Table>) -> bool {
        std::ptr::eq(self.version.as_ptr(), Arc::as_ptr(t))
    }

    pub fn new(tree: &Tree, t: &Arc<Table>, cache: Arc<PointCache>, fixed: bool) -> Result<Self> {
        let Link::Node(first) = tree.first else {
            return Err(invalid("invalid nested root"));
        };
        Ok(Self {
            first,
            key: Vec::new(),
            lines: Vec::new(),
            version: cache.open(t)?,
            cache,
            fixed,
        })
    }

    pub fn find(&mut self, t: &Table, key: &[u8]) -> Result<Option<Record>> {
        if self.first == 0 {
            return Ok(None);
        }
        let shared = self.key.iter().zip(key).take_while(|(a, b)| a == b).count();
        self.lines.truncate(shared + 1);
        self.key.clear();
        self.key.extend_from_slice(key);
        let mut path = Path::default();
        let mut ptr = self.first;
        for depth in 0..=key.len() {
            path.visit(Link::Node(ptr))?;
            if self.lines.len() == depth {
                self.lines.push(self.cache.line(&self.version, t, ptr)?);
            }
            let line = &self.lines[depth];
            let record = if let Some(&label) = key.get(depth) {
                let Ok(i) = line.position(label) else {
                    return Ok(None);
                };
                match line.edges[i].link() {
                    Link::Node(p) => {
                        ptr = p;
                        continue;
                    }
                    Link::Leaf(p) => p,
                    Link::Draft(_) => return Err(invalid("unexpected staged link")),
                }
            } else {
                line.terminal
            };
            if record == 0 {
                return Ok(None);
            }
            return t.with_record(record, |actual, r, _| {
                if self.fixed {
                    if depth == key.len() {
                        check(actual == key, "terminal key mismatch")?;
                    } else {
                        check(actual.starts_with(&key[..=depth]), "leaf with wrong prefix")?;
                    }
                }
                Ok((actual == key).then_some(r))
            });
        }
        Ok(None)
    }
}

// One bounded scratch area per transaction, shared with lazy rows. Weak
// identity prevents address reuse without extending a publication's life.
// The same immutable table must own every retained parent and edge.
#[derive(Default)]
pub(crate) struct PointReads(std::sync::Mutex<Option<Box<Point>>>);

pub(crate) struct Point {
    table: std::sync::Weak<Table>,
    path: ReadPath,
    branches: [Option<(u64, Arc<Line>)>; 16],
    pub(crate) ptr: u64,
    pub(crate) len: usize,
    pub(crate) bytes: [u8; 320],
    pub(crate) page: Option<(crate::storage::Page, usize)>,
}

// A verified run of at most eight immutable nodes, including the root.
// Only the matching prefix is restored, including its visited addresses
// so that a later corrupt link back to any ancestor still fails.
#[derive(Default)]
struct ReadPath {
    nodes: [u64; 8],
    labels: [u8; 7],
    count: usize,
}

impl ReadPath {
    fn resume(&self, key: &[u8], path: &mut Path) -> usize {
        let depth = self.labels[..self.count]
            .iter()
            .zip(key)
            .take_while(|(a, b)| a == b)
            .count();
        path.first[1..=depth].copy_from_slice(&self.nodes[1..=depth]);
        path.depth = depth + 1;
        depth
    }

    fn save(&mut self, key: &[u8], path: &Path) {
        self.count = path.depth.saturating_sub(1).min(key.len());
        self.nodes = path.first;
        self.labels[..self.count].copy_from_slice(&key[..self.count]);
    }
}

impl Point {
    // Keep only parents of other nodes, at most 16 shared lines. Readers
    // changing labels on the same branch neither lock the shard nor touch
    // the shared reference count on hits. No line holds a file or table.
    fn edge(&mut self, tree: &Tree, t: &Table, parent: u64, label: u8) -> Result<Option<Edge>> {
        let hash = parent.wrapping_mul(0x9e3779b97f4a7c15) >> 60;
        let branch = &mut self.branches[hash as usize];
        let find = |line: &Line| line.position(label).ok().map(|i| line.edges[i]);
        let edge = if let Some((ptr, line)) = branch.as_ref()
            && *ptr == parent
        {
            find(line)
        } else {
            tree.with_line(t, Link::Node(parent), |line| {
                let edge = find(line);
                if matches!(edge.map(Edge::link), Some(Link::Node(_))) {
                    *branch = Some((parent, line.clone()));
                }
                edge
            })?
        };
        Ok(edge)
    }
}

impl PointReads {
    // Identity only. The caller keeps a Weak or Arc alive for the comparison.
    pub(crate) fn value(&self, table: *const Table, base: u64, r: Record) -> Option<Payload> {
        let guard = self.0.try_lock().ok()?;
        let point = guard.as_ref()?;
        if point.table.as_ptr() != table || point.ptr != r.ptr {
            return None;
        }
        let start = (r.offset - r.ptr) as usize;
        if let Some((page, offset)) = &point.page {
            let len = r.size?;
            let a = offset + start;
            let end = a + len;
            // A later snapshot may have lengthened the last cached page.
            return (end <= page.len() && r.offset + len as u64 <= base)
                .then(|| Payload::Page(page.clone(), a..end));
        }
        point.bytes[..point.len]
            .get(start..start + r.size?)
            .map(<[u8]>::to_vec)
            .map(Payload::Owned)
    }
}

pub(crate) struct Nodes {
    shards: Box<[RwLock<LineCache>]>,
    slots: usize,
}
impl Nodes {
    pub fn new(slots: usize) -> Self {
        Self {
            shards: (0..slots.min(64)).map(|_| RwLock::default()).collect(),
            slots,
        }
    }
    pub fn measure(&self, stats: &mut crate::CacheUsage) -> Result<()> {
        for shard in &self.shards {
            let guard = shard.read().map_err(|_| invalid("node cache poisoned"))?;
            stats.nodes += guard.lines.len();
            stats.edge_bytes += guard
                .lines
                .values()
                .map(|l| l.edges.capacity() * size_of::<Edge>())
                .sum::<usize>();
        }
        Ok(())
    }
    // Accessors only inspect the node or clone its Arc. Never recurse
    // into the trie or call a storage method while holding a shard lock.
    fn get<R>(&self, t: &Table, key: Address, inspect: impl FnOnce(&Arc<Line>) -> R) -> Result<R> {
        if self.slots == 0 {
            return Ok(inspect(&Arc::new(Line::load(t, key.1)?)));
        }
        let n = self.shards.len();
        let hash = key.1.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(17) ^ key.0;
        let i = hash as usize % n;
        let shard = &self.shards[i];
        {
            let cache = shard.read().map_err(|_| invalid("node cache poisoned"))?;
            if let Some(line) = cache.lines.get(&key) {
                return Ok(inspect(line));
            }
        }
        let line = Arc::new(Line::load(t, key.1)?);
        let mut cache = shard.write().map_err(|_| invalid("node cache poisoned"))?;
        if let Some(existing) = cache.lines.get(&key) {
            return Ok(inspect(existing));
        }
        let limit = self.slots / n + usize::from(i < self.slots % n);
        if cache.fifo.len() >= limit
            && let Some(old) = cache.fifo.pop_front()
        {
            cache.lines.remove(&old);
        }
        let result = inspect(&line);
        cache.fifo.push_back(key);
        cache.lines.insert(key, line);
        Ok(result)
    }
}

// Most keys need only a few nodes. Keep short paths on the stack and avoid
// quadratic cycle detection for keys with a long common prefix.
#[derive(Default)]
struct Path {
    first: [u64; 8],
    depth: usize,
    rest: Option<HashSet<u64>>,
}
impl Path {
    fn visit(&mut self, id: Link) -> Result<()> {
        if let Link::Node(ptr) = id {
            check(!self.first.contains(&ptr), "cyclic node")?;
            if self.depth < self.first.len() {
                self.first[self.depth] = ptr;
                self.depth += 1;
            } else {
                check(
                    self.rest.get_or_insert_with(HashSet::new).insert(ptr),
                    "cyclic node",
                )?;
            }
        }
        Ok(())
    }
}

// A writable nested handle publishes its root after every operation
// so dirty readers can observe each completed edit. Retain the latest
// decoded nodes and the two serialization buffers only in that handle.
#[derive(Default)]
struct Workspace {
    nodes: HashMap<u64, WrittenNode>,
    // Consecutive nested inserts often descend along the same prefix.
    // Only cache node-to-node edges. Adding a leaf cannot change these.
    trail: [Option<(u64, u8, u64)>; 8],
    slots: Vec<u64>,
    next: usize,
    // For a single edit, each ancestor has one staged edge to the next
    // node. Keep its index and old address until that edit is persisted.
    path: Vec<(usize, u64)>,
    data: Vec<u8>,
    addresses: Vec<u64>,
}

struct WrittenNode {
    slot: usize,
    line: Arc<Line>,
    // Only a freshly serialized node is known to have sorted, consecutive
    // child slots. A reused ancestor may still have the original layout.
    packed: bool,
}

#[derive(Default)]
struct Scratch(Option<Box<Workspace>>);
impl Clone for Scratch {
    // All cached nodes have already been written into the byte store.
    // A snapshot can resolve them there without copying scratch memory.
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Workspace {
    const LIMIT: usize = 4096;

    // Unlink staged nodes, including ones whose next address will change.
    // Swap the last slot into the vacancy so a busy handle never needs
    // an unbounded queue of old addresses.
    fn forget(&mut self, ptr: u64) {
        if let Some(WrittenNode { slot: index, .. }) = self.nodes.remove(&ptr) {
            self.slots.swap_remove(index);
            if let Some(moved) = self.slots.get(index) {
                self.nodes.get_mut(moved).unwrap().slot = index;
            }
        }
    }

    fn remember(&mut self, mut line: Arc<Line>, id: usize) {
        let ptr = self.addresses[id];
        if ptr == 0 {
            return;
        }
        let current = Arc::make_mut(&mut line);
        debug_assert_eq!(current.original.map(|p| p.0), Some(ptr));
        if let Some(&(index, _)) = self.path.get(id) {
            let edge = current.edges[index];
            debug_assert_eq!(edge.link(), Link::Draft(id + 1));
            let ptr = self.addresses[id + 1];
            if ptr == 0 {
                current.edges.remove(index);
            } else {
                current.edges[index] = Edge::new(edge.label(), Link::Node(ptr));
            }
        } else {
            current.edges.retain_mut(|edge| {
                if let Link::Draft(index) = edge.link() {
                    let child = self.addresses[index];
                    if child == 0 {
                        return false;
                    }
                    *edge = Edge::new(edge.label(), Link::Node(child));
                }
                true
            });
        }
        let index = if self.slots.len() == Self::LIMIT {
            let index = self.next;
            self.next = (self.next + 1) % Self::LIMIT;
            self.nodes.remove(&self.slots[index]);
            self.slots[index] = ptr;
            index
        } else {
            self.slots.push(ptr);
            self.slots.len() - 1
        };
        let old = self.nodes.insert(
            ptr,
            WrittenNode {
                slot: index,
                line,
                packed: id >= self.path.len(),
            },
        );
        debug_assert!(old.is_none());
    }
}

// A .NET file replacement changes the storage without recreating the
// write root. Only explicit replay retains decoded nodes from the old path.
// Never keep the old Table or Disk alive across the file transfer.
pub(crate) struct RestoreRoot {
    ptr: u64,
    count: u64,
    cached: HashMap<u64, Arc<Line>>,
    labels: Vec<u8>,
}

#[derive(Clone)]
enum WriteRoot {
    Cold,
    Loaded {
        labels: Vec<u8>,
        // The labels themselves belong to the draft. Only the invalidation
        // on explicit CLR rollback is shared with the last published root.
        cleared: Arc<AtomicBool>,
    },
    Replaced(Arc<RestoreRoot>),
    Replaying(Arc<RestoreRoot>),
}
impl WriteRoot {
    fn loaded(labels: Vec<u8>) -> Self {
        Self::Loaded {
            labels,
            cleared: Arc::default(),
        }
    }
}

pub(crate) struct VacantEdge {
    id: usize,
    depth: usize,
    index: usize,
}

#[derive(Clone)]
pub(crate) struct Tree {
    first: Link,
    pub count: u64,
    write_root: WriteRoot,
    // Index in this draft's arena for exactly write_root.labels. No borrowed
    // node or address survives a split, a new generation, or a cleared root.
    last_branch: Option<usize>,
    staged: Arena,
    staged_offsets: HashSet<u64>,
    scratch: Scratch,
    // Nested roots can point into an uncommitted tail. Their nodes do
    // not participate in the committed primary node cache.
    cache: Option<Arc<crate::cache::Cache>>,
    generation: u64,
}
impl Tree {
    pub fn from_root(root: &[u8], end: u64, cache: &Arc<crate::cache::Cache>) -> Result<Self> {
        Self::decode_root(root, end, Some(cache))
    }
    pub fn nested(root: &[u8], end: u64) -> Result<Self> {
        Self::decode_root(root, end, None)
    }
    fn decode_root(
        root: &[u8],
        end: u64,
        cache: Option<&Arc<crate::cache::Cache>>,
    ) -> Result<Self> {
        check(root.len() == 64, "invalid root size")?;
        if root.iter().any(|&v| v != 0) {
            check(
                root[0] <= 1 && root[1] == 1 && &root[15..33] == b"dbreeze.tiesky.com",
                "unknown root protocol",
            )?;
        }
        let count = pointer(&root[7..15]);
        let ptr = pointer(&root[2..7]);
        check(
            (ptr == 0 && count == 0) || (ptr >= 64 && ptr + 7 <= end),
            "invalid first node",
        )?;
        check(count <= end / 7, "invalid root count")?;
        Ok(Self {
            first: Link::Node(ptr),
            count,
            write_root: WriteRoot::Cold,
            last_branch: None,
            staged: Arena::default(),
            staged_offsets: HashSet::new(),
            scratch: Scratch::default(),
            cache: cache.cloned(),
            generation: cache.map_or(Ok(0), |c| c.identity())?,
        })
    }
    pub fn is_staged(&self) -> bool {
        !self.staged.is_empty()
    }

    // Storage replacement keeps the old CLR write root across transactions.
    // Until the first edit, the committed reader still sees the donor root.
    pub(crate) fn replaced_write_count(&self) -> Option<u64> {
        match &self.write_root {
            WriteRoot::Replaced(root) => Some(root.count),
            _ => None,
        }
    }

    // CLR file replacement discards buffered record bytes, but a pending
    // Commit still serializes its generation map. Same-address updates
    // have no Rust draft nodes, so materialize their last write path here.
    // No disk or snapshot belonging to the old file can cross the move.
    pub(crate) fn detached_write_tree(&self, table: &Table, committed: &Table) -> Result<Self> {
        let mut tree = self.clone();
        if self.first == Link::Node(0) {
            // RemoveAllKeys(false) clears the old first node in place in
            // the CLR. Normal Rust clears can drop the reference entirely.
            if let Some(old) = &committed.tree
                && let Link::Node(ptr) = old.first
                && ptr != 0
            {
                let original = old.line(committed, old.first)?.original;
                tree.first = Link::Draft(tree.staged.len());
                tree.staged_offsets.insert(ptr);
                tree.staged.push(Arc::new(Line {
                    original,
                    ..Line::default()
                }));
            }
        } else if !self.is_staged() {
            let mut id = tree.stage(table, self.first)?;
            tree.first = Link::Draft(id);
            if let WriteRoot::Loaded { labels, .. } = &self.write_root {
                for &label in labels {
                    let Ok(index) = tree.staged[id].position(label) else {
                        break;
                    };
                    let Link::Node(next) = tree.staged[id].edges[index].link() else {
                        break;
                    };
                    let child = tree.stage(table, Link::Node(next))?;
                    tree.staged.edit(id, |line| {
                        line.edges[index] = Edge::new(label, Link::Draft(child))
                    });
                    id = child;
                }
            }
        }
        tree.scratch = Scratch::default();
        tree.generation = tree.cache.as_ref().map_or(Ok(0), |c| c.identity())?;
        Ok(tree)
    }

    pub(crate) fn crosses_replacement_end(&self, end: u64) -> Result<bool> {
        for entry in &self.staged.entries {
            if entry.inspect(|line| {
                line.original.is_some_and(|(offset, capacity)| {
                    let used = 5 + line.edges.len().next_power_of_two() * 7;
                    used <= capacity && offset < end && offset + 2 + capacity as u64 > end
                })
            })? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn capture_write_root(table: &Table) -> Result<Arc<RestoreRoot>> {
        let tree = table
            .tree
            .as_ref()
            .ok_or_else(|| invalid("disk tree required"))?;
        if let WriteRoot::Replaced(root) = &tree.write_root {
            return Ok(root.clone());
        }
        let Link::Node(ptr) = tree.first else {
            return Err(invalid("uncommitted write root"));
        };
        let mut cached = HashMap::new();
        let mut labels = Vec::new();
        if let WriteRoot::Loaded {
            labels: path,
            cleared,
        } = &tree.write_root
            && !cleared.load(Ordering::Acquire)
        {
            let mut id = ptr;
            while id != 0 {
                let line = tree.line(table, Link::Node(id))?;
                let child = path.get(labels.len()).and_then(|&label| {
                    let edge = line.edges.get(line.position(label).ok()?)?;
                    Some((label, edge.link()))
                });
                check(cached.insert(id, line).is_none(), "cyclic write path")?;
                let Some((label, Link::Node(next))) = child else {
                    break;
                };
                labels.push(label);
                id = next;
            }
        }
        Ok(Arc::new(RestoreRoot {
            ptr,
            count: tree.count,
            cached,
            labels,
        }))
    }

    pub(crate) fn retain_write_root(&mut self, root: Arc<RestoreRoot>) {
        self.last_branch = None;
        self.write_root = WriteRoot::Replaced(root);
    }

    // A skipped insert can visit a different branch without changing a row.
    // Retain only its path for explicit replacement replay. A missed delete
    // can leave staged lines in the draft, which must never become visible.
    pub(crate) fn after_skipped_write(current: &Table, draft: &Table) -> Option<Arc<Table>> {
        let next = &draft.tree.as_ref()?.write_root;
        let WriteRoot::Loaded { labels, .. } = next else {
            return None;
        };
        match &current.tree.as_ref()?.write_root {
            WriteRoot::Loaded {
                labels: old,
                cleared,
            } if old == labels && !cleared.load(Ordering::Acquire) => return None,
            WriteRoot::Replaced(_) | WriteRoot::Replaying(_) => return None,
            _ => {}
        }
        let mut table = current.clone();
        table.tree.as_mut()?.write_root = next.clone();
        Some(Arc::new(table))
    }

    pub(crate) fn rollback_path_net8(&self) {
        if let WriteRoot::Loaded { cleared, .. } = &self.write_root {
            cleared.store(true, Ordering::Release);
        }
    }

    // A write that stops at an ancestor preserves the deeper cached
    // path. Only a descent along a different edge replaces the suffix.
    // This also applies to same-address updates and skipped inserts.
    pub(crate) fn remember_write_path(&mut self, visited: &[u8]) {
        self.last_branch = None;
        if self.cache.is_none() {
            return;
        }
        if matches!(self.write_root, WriteRoot::Cold) {
            self.write_root = WriteRoot::loaded(visited.to_vec());
        } else if let WriteRoot::Loaded { labels, .. } = &mut self.write_root
            && !labels.starts_with(visited)
        {
            labels.clear();
            labels.extend_from_slice(visited);
        }
    }

    // Keep the new read root intact until a writer actually acquires its
    // own draft. A rollback must leave the next writer the same old root.
    pub(crate) fn begin_write(table: &mut Arc<Table>) -> Result<()> {
        if let Some(WriteRoot::Loaded { cleared, .. }) = table.tree.as_ref().map(|t| &t.write_root)
            && cleared.load(Ordering::Acquire)
        {
            Arc::make_mut(table)
                .tree
                .as_mut()
                .expect("disk tree")
                .write_root = WriteRoot::Cold;
            return Ok(());
        }
        let Some(WriteRoot::Replaced(root)) = table.tree.as_ref().map(|t| &t.write_root) else {
            return Ok(());
        };
        let root = root.clone();
        // A reopened table knows the address but has not loaded its first
        // write node. A zero payload length in the replacement starts a
        // fresh branch without resetting the previous record count.
        let empty = root.ptr == 0 || (root.cached.is_empty() && table.read(root.ptr, 2)? == [0, 0]);
        let tree = Arc::make_mut(table).tree.as_mut().expect("disk tree");
        tree.count = root.count;
        tree.first = Link::Node(if empty { 0 } else { root.ptr });
        tree.write_root = WriteRoot::Replaying(root);
        Ok(())
    }

    pub fn clear(&mut self) {
        self.last_branch = None;
        self.first = Link::Node(0);
        self.count = 0;
        self.write_root = WriteRoot::Cold;
        self.staged.clear();
        self.staged_offsets.clear();
        self.scratch = Scratch::default();
    }
    fn line(&self, t: &Table, id: Link) -> Result<Arc<Line>> {
        self.with_line(t, id, Arc::clone)
    }
    fn with_line<R>(
        &self,
        t: &Table,
        id: Link,
        inspect: impl FnOnce(&Arc<Line>) -> R,
    ) -> Result<R> {
        let ptr = match id {
            Link::Node(0) => return Ok(inspect(&Arc::default())),
            Link::Node(p) => p,
            Link::Draft(i) => {
                return self
                    .staged
                    .entries
                    .get(i)
                    .ok_or_else(|| invalid("missing staged node"))?
                    .inspect(inspect);
            }
            Link::Leaf(_) => return Err(invalid("expected trie node")),
        };
        check(!self.staged_offsets.contains(&ptr), "cyclic or shared node")?;
        if let WriteRoot::Replaying(root) = &self.write_root
            && let Some(line) = root.cached.get(&ptr)
        {
            return Ok(inspect(line));
        }
        if let Some(node) = self.scratch.0.as_ref().and_then(|w| w.nodes.get(&ptr)) {
            return Ok(inspect(&node.line));
        }
        match &self.cache {
            Some(cache) => cache.nodes.get(t, (self.generation, ptr), inspect),
            None => Ok(inspect(&Arc::new(Line::read(t, ptr, t.end())?))),
        }
    }
    pub fn find<R>(
        &self,
        t: &Table,
        k: &[u8],
        found: impl FnOnce(Record, Option<&[u8]>) -> R,
    ) -> Result<Option<R>> {
        self.find_with(t, k, ReadPolicy::Strict, None, |r, bytes, _| {
            found(r, bytes)
        })
    }

    pub(crate) fn select<R>(
        &self,
        t: &Arc<Table>,
        k: &[u8],
        policy: ReadPolicy,
        reads: Option<&PointReads>,
        found: impl FnOnce(Record, Option<&[u8]>) -> R,
    ) -> Result<Option<R>> {
        let mut guard = reads
            .filter(|_| {
                policy == ReadPolicy::Strict
                    && !self.is_staged()
                    && t.disk.as_ref().is_some_and(|d| !d.is_remote())
                    && self.cache.as_ref().is_some_and(|c| c.nodes.slots > 0)
            })
            .and_then(|r| r.0.try_lock().ok());
        let point = guard.as_mut().map(|slot| {
            let p = slot.get_or_insert_with(|| {
                Box::new(Point {
                    table: Arc::downgrade(t),
                    path: ReadPath::default(),
                    branches: Default::default(),
                    ptr: 0,
                    len: 0,
                    bytes: [0; 320],
                    page: None,
                })
            });
            if p.table.as_ptr() != Arc::as_ptr(t) {
                p.table = Arc::downgrade(t);
                p.path = ReadPath::default();
                p.branches = Default::default();
                p.len = 0;
                p.page = None;
            }
            p.as_mut()
        });
        self.find_with(t, k, policy, point, |r, bytes, _| found(r, bytes))
    }

    // Follow only links created in this draft. An absent edge proves the
    // entire suffix is new. Any existing leaf, terminal key or on-disk node
    // still goes through the full validation, overwrite and split logic.
    pub(crate) fn vacant_edge(
        &mut self,
        disk: &crate::storage::Disk,
        key: &[u8],
    ) -> Result<Option<VacantEdge>> {
        let (Link::Draft(root), WriteRoot::Loaded { labels, .. }, Some(cache)) =
            (self.first, &self.write_root, &self.cache)
        else {
            return Ok(None);
        };
        self.staged.trim(disk, cache)?;
        let (mut id, first) = if let Some(id) = self.last_branch
            && key.len() == labels.len() + 1
            && key.starts_with(labels)
        {
            (id, labels.len())
        } else {
            (root, 0)
        };
        for (depth, &label) in key.iter().enumerate().skip(first) {
            self.staged.touch(id)?;
            let line = &self.staged[id];
            let index = if line.edges.last().is_none_or(|edge| edge.label() < label) {
                line.edges.len()
            } else {
                match line.position(label) {
                    Ok(i) => {
                        let Link::Draft(child) = line.edges[i].link() else {
                            return Ok(None);
                        };
                        id = child;
                        continue;
                    }
                    Err(index) => index,
                }
            };
            return Ok(Some(VacantEdge { id, depth, index }));
        }
        Ok(None)
    }

    pub(crate) fn insert_edge(&mut self, slot: VacantEdge, key: &[u8], ptr: u64) {
        self.staged.edit(slot.id, |line| {
            line.edges
                .insert(slot.index, Edge::new(key[slot.depth], Link::Leaf(ptr)));
        });
        if self.last_branch != Some(slot.id) {
            self.remember_write_path(&key[..slot.depth]);
            if let WriteRoot::Loaded { labels, .. } = &self.write_root
                && labels.len() == slot.depth
            {
                self.last_branch = Some(slot.id);
            }
        }
        self.count += 1;
    }

    // Both the existence probe and replace_link walk this path. Fault each
    // draft node in once. Plain readers must never grow a writer's clock.
    pub(crate) fn warm_write(&mut self, disk: &crate::storage::Disk, key: &[u8]) -> Result<()> {
        if !self.staged.spilling() {
            return Ok(());
        }
        self.staged
            .trim(disk, self.cache.as_ref().expect("primary draft"))?;
        let mut link = self.first;
        for depth in 0..=key.len() {
            let Link::Draft(id) = link else { break };
            self.staged.touch(id)?;
            let Some(&label) = key.get(depth) else { break };
            let line = &self.staged[id];
            let Ok(i) = line.position(label) else { break };
            link = line.edges[i].link();
        }
        Ok(())
    }
    pub(crate) fn find_with<R>(
        &self,
        t: &Table,
        k: &[u8],
        policy: ReadPolicy,
        mut point: Option<&mut Point>,
        found: impl FnOnce(Record, Option<&[u8]>, usize) -> R,
    ) -> Result<Option<R>> {
        if self.first == Link::Node(0) {
            return Ok(None);
        }
        let mut id = self.first;
        let mut path = Path::default();
        path.visit(id)?;
        let start = if let Some(p) = point.as_deref()
            && id == Link::Node(p.path.nodes[0])
        {
            let depth = p.path.resume(k, &mut path);
            id = Link::Node(path.first[depth]);
            depth
        } else {
            0
        };
        for (depth, &label) in k.iter().enumerate().skip(start) {
            let edge = if let Some(p) = point.as_deref_mut()
                && let Link::Node(parent) = id
                && depth < path.first.len()
            {
                p.edge(self, t, parent, label)?
            } else {
                self.with_line(t, id, |line| {
                    line.position(label).ok().map(|i| line.edges[i])
                })?
            };
            let Some(link) = edge.map(Edge::link) else {
                return Ok(None);
            };
            match link {
                Link::Leaf(p) => {
                    // Replacement can discard the buffered record, then
                    // append this node at its former address. CLR point
                    // lookup rejects the length before reading the body.
                    // Never treat the node itself as a readable record.
                    if policy == ReadPolicy::ReplacedNet8 && id == Link::Node(p) {
                        let header = t.read(p, 3)?;
                        if pointer(&header[1..]) != k.len() as u64 {
                            return Ok(None);
                        }
                        return Err(invalid("leaf points to its own node"));
                    }
                    if let Some(probe) = point.as_deref_mut() {
                        probe.path.save(k, &path);
                    }
                    return t.with_point_record(p, point, |key, r, bytes| {
                        policy.check_leaf(key, &k[..=depth])?;
                        Ok((key == k).then(|| found(r, bytes, depth)))
                    });
                }
                child => {
                    path.visit(child)?;
                    id = child;
                }
            }
        }
        let ptr = self.with_line(t, id, |line| line.terminal)?;
        if ptr == 0 {
            return Ok(None);
        }
        t.with_point_record(ptr, point, |key, r, bytes| {
            check(key == k, "terminal key mismatch")?;
            Ok(Some(found(r, bytes, k.len())))
        })
    }
    fn stage(&mut self, t: &Table, id: Link) -> Result<usize> {
        if let Link::Draft(i) = id {
            self.staged.touch(i)?;
            return Ok(i);
        }
        let line = self.line(t, id)?;
        if let Some((ptr, _)) = line.original {
            self.staged_offsets.insert(ptr);
            if let Some(w) = &mut self.scratch.0 {
                w.forget(ptr);
            }
        }
        let i = self.staged.len();
        self.staged.push(line);
        Ok(i)
    }
    fn split(
        &mut self,
        parent: usize,
        first: usize,
        old: (&[u8], u64),
        new: (&[u8], u64),
    ) -> usize {
        let mut node = parent;
        let mut depth = first;
        loop {
            let child = self.staged.len();
            self.staged.push(Arc::default());
            self.staged
                .edit(node, |line| line.set(new.0[depth], Link::Draft(child)));
            depth += 1;
            node = child;
            if old.0.get(depth) != new.0.get(depth) {
                break;
            }
        }
        self.staged.edit(node, |line| {
            line.attach(old.0, depth, old.1);
            line.attach(new.0, depth, new.1);
        });
        depth
    }
    // A nested edit is visible after each call. If the leaf's parent has
    // space, its address and every ancestor remain unchanged. Preserve the
    // same physical order as persist_nodes, including its zero-filled gap.
    pub(crate) fn insert_nested_vacant(
        &mut self,
        t: &mut Table,
        key: &[u8],
        value: Option<&[u8]>,
    ) -> Result<Option<Record>> {
        if self.cache.is_some() || !self.staged.is_empty() {
            return Ok(None);
        }
        let Some(w) = &mut self.scratch.0 else {
            return Ok(None);
        };
        let mut current = self.first;
        let mut path = Path::default();
        for (depth, &label) in key.iter().enumerate() {
            let Link::Node(ptr) = current else {
                return Ok(None);
            };
            path.visit(current)?;
            if let Some(Some((parent, tag, next))) = w.trail.get(depth)
                && (*parent, *tag) == (ptr, label)
            {
                current = Link::Node(*next);
                continue;
            }
            let Some(node) = w.nodes.get_mut(&ptr) else {
                return Ok(None);
            };
            let line = &node.line;
            let i = match line.position(label) {
                Ok(i) => {
                    current = line.edges[i].link();
                    if let Link::Node(next) = current
                        && let Some(slot) = w.trail.get_mut(depth)
                    {
                        *slot = Some((ptr, label, next));
                    }
                    continue;
                }
                Err(i) => i,
            };
            let len = line.edges.len();
            if !node.packed || line.original.is_none_or(|(_, cap)| cap < 5 + 7 * (len + 1)) {
                return Ok(None);
            }
            let record = t.write_record(key, value)?;
            let mut edge = [label, 1, 0, 0, 0, 0, 0];
            edge[2..].copy_from_slice(&record.ptr.to_be_bytes()[3..]);
            t.insert_packed_edge(ptr, i, len, &edge, &mut w.data)?;
            Arc::make_mut(&mut node.line)
                .edges
                .insert(i, Edge::new(label, Link::Leaf(record.ptr)));
            self.count += 1;
            return Ok(Some(record));
        }
        Ok(None)
    }

    /// Return whether the key existed before this change. A missing value here
    /// means deletion. Stored nulls still have their own nonzero record address.
    pub fn change(&mut self, t: &Table, key: &[u8], new: Option<u64>) -> Result<bool> {
        Ok(self.replace_link(t, key, new)?.is_some())
    }

    // Return the decoded old record for removal history and slot invalidation.
    // The lookup already validated this record, so no second walk is needed.
    pub(crate) fn replace_link(
        &mut self,
        t: &Table,
        key: &[u8],
        new: Option<u64>,
    ) -> Result<Option<Record>> {
        self.last_branch = None;
        crate::exceptions::DBreezeErrorCode::KeyTooLong.require(key.len() <= u16::MAX as usize)?;
        if let Some(cache) = &self.cache
            && let Some(disk) = &t.disk
        {
            self.staged.trim(disk, cache)?;
        }
        // A second unflushed edit can change more than one edge. In
        // that case resolve all draft links in the general path below.
        let single = self.staged.is_empty();
        if let Some(w) = &mut self.scratch.0 {
            w.path.clear();
            w.trail.fill(None);
        }
        let mut id = self.stage(t, self.first)?;
        self.first = Link::Draft(id);
        let mut depth = 0;
        let mut inserted_parent = None;
        let previous = loop {
            let Some(&label) = key.get(depth) else {
                let ptr = self.staged[id].terminal;
                let previous = if ptr == 0 {
                    None
                } else {
                    let (old, record) = t.record(ptr)?;
                    check(old == key, "terminal key mismatch")?;
                    Some(record)
                };
                self.staged
                    .edit(id, |line| line.terminal = new.unwrap_or(0));
                break previous;
            };
            let Ok(i) = self.staged[id].position(label) else {
                if let Some(ptr) = new {
                    self.staged
                        .edit(id, |line| line.set(label, Link::Leaf(ptr)));
                    inserted_parent = Some(id);
                }
                break None;
            };
            match self.staged[id].edges[i].link() {
                Link::Leaf(ptr) => {
                    let (old, record) = t.record(ptr)?;
                    check(old.starts_with(&key[..=depth]), "leaf with wrong prefix")?;
                    if old == key {
                        self.staged.edit(id, |line| {
                            if let Some(p) = new {
                                line.edges[i] = Edge::new(label, Link::Leaf(p));
                            } else {
                                line.edges.remove(i);
                            }
                        });
                        break Some(record);
                    }
                    if let Some(p) = new {
                        depth = self.split(id, depth, (&old, ptr), (key, p));
                    }
                    break None;
                }
                child => {
                    let next = self.stage(t, child)?;
                    if single
                        && let Some(w) = &mut self.scratch.0
                        && let Link::Node(p) = child
                    {
                        debug_assert_eq!(w.path.len(), id);
                        debug_assert_eq!(next, id + 1);
                        w.path.push((i, p));
                    }
                    if child != Link::Draft(next) {
                        self.staged.edit(id, |line| {
                            line.edges[i] = Edge::new(label, Link::Draft(next))
                        });
                    }
                    id = next;
                    depth += 1;
                }
            }
        };
        self.remember_write_path(&key[..depth]);
        if let WriteRoot::Loaded { labels, .. } = &self.write_root
            && labels.len() == depth
        {
            self.last_branch = inserted_parent;
        }
        match (previous.is_some(), new.is_some()) {
            (true, false) => {
                self.count = self
                    .count
                    .checked_sub(1)
                    .ok_or_else(|| invalid("root count underflow"))?
            }
            (false, true) => self.count += 1,
            _ => (),
        }
        Ok(previous)
    }

    // Children are staged strictly after their parent. Resolve pointers in
    // reverse order. A deleted branch can keep its existing allocation,
    // as in .NET. Reusing the slot also preserves the position of a
    // terminal empty key relative to the physical end of the table.
    pub fn persist(
        &mut self,
        t: &mut Table,
        exclusive: bool,
        append_only: bool,
    ) -> Result<[u8; 64]> {
        if self.cache.is_none()
            && self.staged.is_empty()
            && let Link::Node(first) = self.first
        {
            check(first != 0 || self.count == 0, "missing root")?;
            return Ok(self.header(first));
        }
        // A pinned reader prevents in-place writes. It does not change
        // the growth policy of the writer's newly allocated nodes.
        self.persist_nodes(t, exclusive && !append_only, !append_only, None)
    }
    pub fn persist_resources(
        &mut self,
        t: &mut Table,
        reuse: bool,
        path: &mut ResourcePath,
    ) -> Result<[u8; 64]> {
        self.persist_nodes(t, reuse, reuse, Some(path))
    }
    fn persist_nodes(
        &mut self,
        t: &mut Table,
        reuse: bool,
        reserve: bool,
        resources: Option<&mut ResourcePath>,
    ) -> Result<[u8; 64]> {
        self.last_branch = None;
        let capacities = resources
            .as_deref()
            .map(|path| path.reservations(self.staged.len()));
        let nested = self.cache.is_none();
        let mut scratch = if nested && !self.staged.is_empty() {
            Some(self.scratch.0.get_or_insert_with(Box::default))
        } else {
            None
        };
        let mut saved = Vec::new();
        let mut data = Vec::new();
        if let Some(w) = &mut scratch {
            saved = std::mem::take(&mut w.addresses);
            saved.clear();
            data = std::mem::take(&mut w.data);
        }
        saved.resize(self.staged.len(), 0u64);
        let mut replaced = false;
        for (id, entry) in self.staged.entries.iter_mut().enumerate().rev() {
            // Read one spilled line at a time. Never bring the entire draft
            // back into RAM during prepare.
            let mut restored;
            let line = match entry {
                Entry::Hot(line, _) => line,
                cold @ Entry::Cold(_) => {
                    restored = cold.inspect(Arc::clone)?;
                    &mut restored
                }
            };
            // A child overwritten in place leaves the serialized bytes
            // of its parent unchanged. Never add a needless rollback
            // range or expand that node into the serialization buffer.
            if reuse
                && let Some(&(_, old)) = scratch.as_ref().and_then(|w| w.path.get(id))
                && old == saved[id + 1]
                && let Some((ptr, _)) = line.original
            {
                saved[id] = ptr;
                continue;
            }
            data.clear();
            data.reserve(7 + 7 * line.edges.len());
            data.extend([0, 0]);
            data.extend(&line.terminal.to_be_bytes()[3..]);
            for &edge in &line.edges {
                let label = edge.label();
                let child = edge.link();
                let (kind, p) = match child {
                    Link::Node(p) => (0, p),
                    Link::Leaf(p) => (1, p),
                    Link::Draft(i) => {
                        check(i > id && i < saved.len(), "staged node cycle")?;
                        (0, saved[i])
                    }
                };
                if p != 0 {
                    data.extend([label, kind]);
                    data.extend(&p.to_be_bytes()[3..]);
                }
            }
            if line.terminal == 0 && data.len() == 7 && (line.original.is_none() || !reuse) {
                continue;
            }
            let n = data.len() - 2;
            let (reserved, can_reuse) = if let Some(path) = resources.as_deref() {
                let old = capacities
                    .as_ref()
                    .and_then(|v| v[id])
                    .or_else(|| line.original.map(|(_, capacity)| capacity));
                path.size(id, old, n, reuse)
            } else if reserve && !nested {
                // LTrieGenerationNode reserves 1, 2, 4, ..., 256 slots for
                // normal disk updates. Each slot is a label, flag and u40.
                (5 + ((n - 5) / 7).next_power_of_two() * 7, reuse)
            } else {
                (n, reuse)
            };
            if can_reuse
                && let Some((ptr, capacity)) = line.original
                && reserved <= capacity
            {
                data.resize(capacity + 2, 0);
                data[..2].copy_from_slice(&(capacity as u16).to_be_bytes());
                if nested {
                    t.patch_node(ptr, &data)?;
                } else {
                    t.patch(ptr, std::mem::take(&mut data))?;
                }
                saved[id] = ptr;
                replaced = true;
            } else {
                // Growing a busy nested node by one edge on every write
                // would repeatedly move all its ancestors.
                let n = if resources.is_some() || !nested {
                    data.resize(reserved + 2, 0);
                    reserved
                } else if nested && reuse {
                    let reserved = 5 + ((n - 5) / 7).next_power_of_two() * 7;
                    data.resize(reserved + 2, 0);
                    reserved
                } else {
                    n
                };
                data[..2].copy_from_slice(&(n as u16).to_be_bytes());
                saved[id] = t.append(&data)?;
                if nested {
                    Arc::make_mut(line).original = Some((saved[id], n));
                }
            }
        }
        let first = match self.first {
            Link::Node(p) => p,
            Link::Draft(i) => saved[i],
            Link::Leaf(_) => return Err(invalid("invalid root edge")),
        };
        check(first != 0 || self.count == 0, "missing root")?;
        self.first = Link::Node(first);
        if let WriteRoot::Replaying(root) = &self.write_root {
            self.write_root = WriteRoot::loaded(root.labels.clone());
        }
        if let Some(path) = resources {
            path.finish(&self.staged, &saved, reuse);
        }
        if let Some(w) = scratch {
            w.addresses = saved;
            w.data = data;
            for (id, line) in self.staged.entries.drain(..).enumerate() {
                w.remember(line.into_resident(), id);
            }
            self.staged.clear();
            self.staged_offsets.clear();
            // A single unusually long key should not force later short
            // edits to retain a 65k-element path and hash table.
            if w.addresses.len() > Workspace::LIMIT {
                w.addresses = Vec::new();
                w.path = Vec::new();
                self.staged = Arena::default();
                self.staged_offsets = HashSet::new();
            }
        } else {
            self.staged = Arena::default();
            self.staged_offsets = HashSet::new();
        }
        if replaced && let Some(cache) = &self.cache {
            self.generation = cache.identity()?;
        }
        Ok(self.header(first))
    }

    fn header(&self, first: u64) -> [u8; 64] {
        let mut root = [0u8; 64];
        root[..2].copy_from_slice(&[1, 1]);
        root[2..7].copy_from_slice(&first.to_be_bytes()[3..]);
        root[7..15].copy_from_slice(&self.count.to_be_bytes());
        root[15..33].copy_from_slice(b"dbreeze.tiesky.com");
        root
    }
}

struct Frame {
    id: Link,
    line: Arc<Line>,
    visited: usize,
}
#[derive(Default)]
pub(crate) struct Cursor {
    policy: ReadPolicy,
    page: Option<crate::liana_trie::ScanPage>,
    path: Vec<u8>,
    stack: Vec<Frame>,
    active: HashSet<Link>,
    started: bool,
    seen: u64,
}
impl Cursor {
    pub(crate) fn payload(&self, record: Record) -> Option<crate::liana_trie::Payload> {
        self.page.as_ref()?.payload(record)
    }
    pub(crate) fn read_replaced_net8(&mut self) {
        self.policy = ReadPolicy::ReplacedNet8;
    }
    // Discard addresses from a previous root, keeping the traversal buffers.
    pub(crate) fn restart(&mut self) {
        self.page = None;
        self.path.clear();
        self.stack.clear();
        self.active.clear();
        self.started = false;
        self.seen = 0;
    }
    fn enter(&mut self, t: &Table, tree: &Tree, id: Link) -> Result<()> {
        check(
            self.path.len() <= u16::MAX as usize && self.active.insert(id),
            "cyclic or overdeep trie",
        )?;
        self.stack.push(Frame {
            id,
            line: tree.line(t, id)?,
            visited: 0,
        });
        Ok(())
    }
    pub fn next(
        &mut self,
        t: &Table,
        tree: &Tree,
        low: &Bound<Vec<u8>>,
        high: &Bound<Vec<u8>>,
        reverse: bool,
    ) -> Result<Option<(Vec<u8>, Record)>> {
        self.next_with(t, tree, low, high, reverse, |key, r, _| (key.to_vec(), r))
    }
    // Consume a key directly from its record. This avoids making a second
    // owned copy when the requested key is a number, string or byte array.
    pub fn next_with<R>(
        &mut self,
        t: &Table,
        tree: &Tree,
        low: &Bound<Vec<u8>>,
        high: &Bound<Vec<u8>>,
        reverse: bool,
        mut emit: impl FnMut(&[u8], Record, Option<&[u8]>) -> R,
    ) -> Result<Option<R>> {
        let below = |key: &[u8]| match low {
            Bound::Included(k) => key < k.as_slice(),
            Bound::Excluded(k) => key <= k.as_slice(),
            Bound::Unbounded => false,
        };
        let above = |key: &[u8]| match high {
            Bound::Included(k) => key > k.as_slice(),
            Bound::Excluded(k) => key >= k.as_slice(),
            Bound::Unbounded => false,
        };
        if !self.started {
            self.started = true;
            self.enter(t, tree, tree.first)?;
        }
        while let Some(frame) = self.stack.last_mut() {
            let len = frame.line.edges.len();
            if frame.visited > len {
                self.active.remove(&frame.id);
                self.stack.pop();
                self.path.pop();
                continue;
            }
            let pos = if reverse {
                len - frame.visited
            } else {
                frame.visited
            };
            frame.visited += 1;
            let address = if pos == 0 {
                if frame.line.terminal == 0 {
                    continue;
                }
                frame.line.terminal
            } else {
                let edge = frame.line.edges[pos - 1];
                let label = edge.label();
                let child = edge.link();
                self.path.push(label);
                if above(&self.path)
                    || (below(&self.path)
                        && !matches!(low,Bound::Included(k)|Bound::Excluded(k) if k.starts_with(&self.path)))
                {
                    self.path.pop();
                    continue;
                }
                if let Link::Leaf(p) = child {
                    p
                } else {
                    self.enter(t, tree, child)?;
                    continue;
                }
            };
            let result = t.scan_record(address, &mut self.page, |key, r, bytes| {
                if pos == 0 {
                    check(key == self.path, "terminal key mismatch")?;
                } else {
                    self.policy.check_leaf(key, &self.path)?;
                    self.path.pop();
                }
                if below(key) || above(key) {
                    return Ok(None);
                }
                self.seen += 1;
                check(self.seen <= tree.count, "too many trie records")?;
                Ok(Some(emit(key, r, bytes)))
            })?;
            if result.is_some() {
                return Ok(result);
            }
        }
        if self.policy == ReadPolicy::Strict
            && matches!(low, Bound::Unbounded)
            && matches!(high, Bound::Unbounded)
        {
            check(self.seen == tree.count, "incorrect root count")?;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_nested_edits_match_complete_serialization_and_keep_snapshots() -> Result<()> {
        fn ordinary(
            tree: &mut Tree,
            table: &mut Table,
            key: &[u8],
            value: Option<&[u8]>,
        ) -> Result<Record> {
            let record = table.write_record(key, value)?;
            assert!(!tree.change(table, key, Some(record.ptr))?);
            Ok(record)
        }
        let mut table = Table::memory();
        table.append(&[0; 4079])?;
        let mut model = table.clone();
        let mut actual = Tree::nested(&[0; 64], table.end())?;
        let mut expected = actual.clone();
        let mut hits = 0;
        let bytes = |t: &Table| t.read(64, (t.end() - 64) as usize);
        let mut old = None;
        for i in 0..4096u32 {
            let key = ((i * 7919) % 4096).to_be_bytes();
            let value = (i % 5 != 0).then_some(key.as_slice());
            let a = match actual.insert_nested_vacant(&mut table, &key, value)? {
                Some(r) => {
                    hits += 1;
                    r
                }
                None => ordinary(&mut actual, &mut table, &key, value)?,
            };
            let b = ordinary(&mut expected, &mut model, &key, value)?;
            assert_eq!(a.ptr, b.ptr);
            assert_eq!(
                actual.persist(&mut table, true, false)?,
                expected.persist(&mut model, true, false)?
            );
            assert!(
                actual
                    .insert_nested_vacant(&mut table, &key, value)?
                    .is_none()
            );
            if i == 1024 {
                old = Some((table.clone(), bytes(&model)?));
            }
            if i % 127 == 0 {
                assert_eq!(bytes(&table)?, bytes(&model)?);
            }
        }
        assert!(hits > 3800);
        assert_eq!(bytes(&table)?, bytes(&model)?);
        let (snapshot, original) = old.unwrap();
        assert_eq!(bytes(&snapshot)?, original);
        Ok(())
    }

    #[test]
    fn point_cache_allocates_lazily_and_releases_retired_nodes() -> Result<()> {
        let cache = PointCache::default();
        let capacity = || {
            let data = cache.0.lock().unwrap();
            (
                data.tags.capacity(),
                data.nodes.capacity(),
                data.pending.capacity(),
                data.fifo.capacity(),
            )
        };
        let mut retired: std::sync::Weak<Line> = Default::default();
        let mut warm = None;
        for generation in 0..=80u8 {
            let mut t = Table::default();
            let terminal = 71 + generation;
            t.append(&[0, 5, 0, 0, 0, 0, terminal])?;
            t.append(&[0; 80][..usize::from(generation)])?;
            let record = t.write_record(b"", Some(&[generation]))?;
            assert_eq!(record.ptr, u64::from(terminal));
            let table = Arc::new(t);
            let version = cache.open(&table)?;
            assert!(retired.upgrade().is_none());
            assert_eq!(cache.usage()?, NestedCacheUsage::default());
            if generation == 0 {
                assert_eq!(capacity(), (0, 0, 0, 0));
            }
            let line = cache.line(&version, &table, 64)?;
            assert_eq!(line.terminal, record.ptr);
            assert!(Arc::ptr_eq(&line, &cache.line(&version, &table, 64)?));
            retired = Arc::downgrade(&line);
            let after = capacity();
            assert_eq!(*warm.get_or_insert(after), after);
            drop(table);
            assert!(version.upgrade().is_none());
        }
        assert!(retired.upgrade().is_some());
        drop(cache);
        assert!(retired.upgrade().is_none());
        Ok(())
    }

    #[test]
    fn provisional_nodes_never_replace_a_new_versions_first_read() -> Result<()> {
        fn version(terminal: u8) -> Result<Arc<Table>> {
            let mut t = Table::default();
            t.append(&[0, 5, 0, 0, 0, 0, terminal])?;
            Ok(Arc::new(t))
        }
        let cache = PointCache::default();
        let old = version(65)?;
        let current = version(66)?;
        let v = cache.open(&old)?;
        assert_eq!(cache.line(&v, &old, 64)?.terminal, 65);
        assert_eq!(cache.usage()?.admitted, 0);
        // Same address, held path, different published table. The first
        // access after publication still has to read the new bytes.
        assert_eq!(cache.line(&v, &current, 64)?.terminal, 66);
        let s = cache.usage()?;
        assert_eq!((s.decodes, s.admitted, s.provisional_hits), (2, 1, 0));
        // A newly opened version resets all tags and entries, even if
        // the prior address and bytes happen to match.
        let v2 = cache.open(&current)?;
        assert_eq!(cache.usage()?, NestedCacheUsage::default());
        assert_eq!(cache.line(&v2, &current, 64)?.terminal, 66);
        assert_eq!(cache.line(&v, &old, 64)?.terminal, 65);
        assert_eq!(cache.line(&v2, &current, 64)?.terminal, 66);
        let s = cache.usage()?;
        assert_eq!((s.decodes, s.admitted, s.provisional_hits), (1, 1, 1));
        Ok(())
    }

    #[test]
    fn point_cache_budget_and_admission_order_match_the_uncached_model() {
        let mut state = Admitted {
            epoch: 1,
            ..Default::default()
        };
        let mut tags = [0; 4096];
        let mut fifo = VecDeque::new();
        let mut saved = HashMap::<u64, u64>::new();
        let mut access = |ptr: u64, same: bool, version: u64| {
            // A new table reached by an existing path has different
            // contents at the same offsets. Its bytes may enter the FIFO
            // only when the previous tag matches.
            let expected = if let Some(&v) = saved.get(&ptr) {
                v
            } else {
                let tag = state.tag(ptr);
                if std::mem::replace(&mut tags[tag as usize % 4096], tag) == tag {
                    if fifo.len() == 4096 {
                        saved.remove(&fifo.pop_front().unwrap());
                    }
                    fifo.push_back(ptr);
                    saved.insert(ptr, version);
                }
                version
            };
            let actual = state.known(ptr, same).unwrap_or_else(|| {
                state.loaded(
                    ptr,
                    Arc::new(Line {
                        terminal: version,
                        ..Default::default()
                    }),
                    same,
                )
            });
            assert_eq!(actual.terminal, expected);
            assert_eq!(state.nodes.len(), state.fifo.len() + state.pending.len());
            assert!(state.nodes.len() <= 4096);
            assert_eq!(state.fifo.len(), fifo.len());
            assert_eq!(state.fifo.front(), fifo.front());
        };
        // Fill with unconfirmed addresses, then exercise promotion,
        // contention for tag slots and eviction across a publication.
        for ptr in 64..4160 {
            access(ptr, true, 1);
        }
        for i in 0..17000 {
            let ptr = 64 + (i * 7907) % 5003;
            let same = i < 5200;
            let version = if same { 1 } else { 2 + i / 1000 };
            access(ptr, same, version);
            if i % 3 != 0 {
                access(ptr, same, version);
            }
        }
        assert!(state.usage.collisions > 0);
        assert!(state.usage.evictions > 0);
        assert!(state.usage.provisional_hits > 0);
        assert_eq!(state.fifo, fifo);
    }

    #[test]
    fn nested_admission_matches_observed_net8_epochs_and_addresses() {
        let path = [479, 465, 451, 416];
        for (epoch, slots, admit_last) in [
            (639328854968143690, [1385, 1623, 1594, 1693], true),
            (639328854968149528, [1356, 242, 2499, 2499], false),
            (639328854968161806, [2751, 1297, 2883, 2751], false),
            (639328854968174252, [2823, 1216, 147, 147], false),
        ] {
            let mut cache = Admitted {
                epoch,
                ..Default::default()
            };
            assert_eq!(path.map(|p| cache.tag(p) & 4095), slots);
            assert!(path.into_iter().all(|p| !cache.observe(p)));
            assert_eq!(path.map(|p| cache.observe(p))[3], admit_last);
        }
    }
}
