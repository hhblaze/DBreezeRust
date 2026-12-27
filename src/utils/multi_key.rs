//! Tuple dictionaries from DBreeze.Utils. One lookup per key component,
//! with level-local insertion order or lexicographic sorted traversal.
mod codec;
pub use codec::{
    Net8DecodedRows, Net8MultiKeyCodec, Net8MultiKeyRows, Net8RowDeserializer, Net8RowSerializer,
};
mod net8;
pub use net8::{DictionaryError, KeyPart};

use crate::{Result, check, invalid};
use std::{
    any::Any,
    cmp::Ordering,
    collections::{BTreeMap, HashMap, btree_map},
    hash::{Hash, Hasher},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering as MemoryOrder},
    },
};

// Only the component type at each level is erased. Traversing an existing
// path borrows the caller's tuple and performs no component allocations.
#[doc(hidden)]
pub trait Component: Send + Sync + 'static {
    fn any(&self) -> &dyn Any;
    fn copy_key(&self) -> Arc<dyn Component>;
    fn compare(&self, other: &dyn Component) -> Ordering;
    fn feed(&self, h: &mut dyn Hasher);
}
impl<T: Ord + Hash + Clone + Send + Sync + 'static> Component for T {
    fn any(&self) -> &dyn Any {
        self
    }
    fn copy_key(&self) -> Arc<dyn Component> {
        Arc::new(self.clone())
    }
    fn compare(&self, other: &dyn Component) -> Ordering {
        if let Some(t) = other.any().downcast_ref::<T>() {
            self.cmp(t)
        } else {
            self.type_id().cmp(&other.any().type_id())
        }
    }
    fn feed(&self, mut h: &mut dyn Hasher) {
        self.hash(&mut h)
    }
}
impl PartialEq for dyn Component {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for dyn Component {}
impl Hash for dyn Component {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.feed(h)
    }
}
impl PartialOrd for dyn Component {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for dyn Component {
    fn cmp(&self, other: &Self) -> Ordering {
        self.compare(other)
    }
}

mod sealed {
    pub trait Tuple {}
}
/// A tuple prefix. The empty tuple enumerates all entries.
pub trait KeyPrefix: sealed::Tuple {
    const WIDTH: usize;
    #[doc(hidden)]
    fn part(&self, i: usize) -> &dyn Component;
}
pub trait MultiKey: KeyPrefix {
    /// One Option per CLR tuple component. The typed Rust tuple contains
    /// only non-null fields once insertion succeeds.
    type Nullable;
    #[doc(hidden)]
    fn nullable_part(key: &Self::Nullable, index: usize) -> KeyPart<'_>;
    #[doc(hidden)]
    fn into_key(key: Self::Nullable) -> Option<Self>
    where
        Self: Sized;
}
/// Tuple keys whose individual dimensions can be copied in a graph.
#[doc(hidden)]
pub trait CopyKey: MultiKey + super::DeepCopy {
    fn copy_part(
        index: usize,
        part: &dyn Component,
        c: &mut super::DeepCopyByExpressionTrees,
    ) -> Result<Arc<dyn Component>>;
}
impl sealed::Tuple for () {}
impl KeyPrefix for () {
    const WIDTH: usize = 0;
    fn part(&self, _: usize) -> &dyn Component {
        unreachable!()
    }
}
macro_rules! tuples {
    ($(($i:tt $t:ident))*)=>{
        impl<$($t:Component),*> sealed::Tuple for ($($t,)*){}
        impl<$($t:Component),*> KeyPrefix for ($($t,)*){
            const WIDTH:usize=[$($i),*].len();
            fn part(&self,i:usize)->&dyn Component{
                match i{$($i=>&self.$i,)*_=>panic!("tuple index out of bounds")}
            }
        }
        impl<$($t:Component+super::DeepCopy),*> CopyKey for ($($t,)*){
            fn copy_part(index:usize,part:&dyn Component,c:&mut super::DeepCopyByExpressionTrees)->Result<Arc<dyn Component>>{
                match index{
                    $($i=>{
                        let key=part.any().downcast_ref::<$t>().ok_or_else(||invalid("invalid key dimension"))?;
                        Ok(Arc::new(key.copy_with(c)?))
                    },)*
                    _=>Err(invalid("invalid tuple index")),
                }
            }
        }
        impl<$($t:Component),*> MultiKey for ($($t,)*){
            type Nullable=($(Option<$t>,)*);
            fn nullable_part(key:&Self::Nullable,index:usize)->KeyPart<'_>{
                match index { $($i=>key.$i.as_ref().map(|v|v as &dyn Component),)* _=>None }
            }
            fn into_key(key:Self::Nullable)->Option<Self>{
                Some(($(key.$i?,)*))
            }
        }
    }
}
tuples!((0 A));
tuples!((0 A)(1 B));
tuples!((0 A)(1 B)(2 C));
tuples!((0 A)(1 B)(2 C)(3 D));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J)(10 K));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J)(10 K)(11 L));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J)(10 K)(11 L)(12 M));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J)(10 K)(11 L)(12 M)(13 N));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J)(10 K)(11 L)(12 M)(13 N)(14 O));
tuples!((0 A)(1 B)(2 C)(3 D)(4 E)(5 F)(6 G)(7 H)(8 I)(9 J)(10 K)(11 L)(12 M)(13 N)(14 O)(15 P));

type Field = Arc<dyn Component>;

#[derive(Clone)]
enum Children<K, V> {
    Sorted(BTreeMap<Field, Node<K, V>>),
    Plain {
        index: HashMap<Field, usize>,
        slots: Vec<Option<Node<K, V>>>,
        free: Vec<usize>,
    },
}
impl<K, V> Children<K, V> {
    fn new(sorted: bool) -> Self {
        if sorted {
            Self::Sorted(BTreeMap::new())
        } else {
            Self::Plain {
                index: HashMap::new(),
                slots: vec![],
                free: vec![],
            }
        }
    }
    fn get(&self, field: &dyn Component) -> Option<&Node<K, V>> {
        match self {
            Self::Sorted(m) => m.get(field),
            Self::Plain { index, slots, .. } => slots[*index.get(field)?].as_ref(),
        }
    }
    fn get_mut(&mut self, field: &dyn Component) -> Option<&mut Node<K, V>> {
        match self {
            Self::Sorted(m) => m.get_mut(field),
            Self::Plain { index, slots, .. } => slots[*index.get(field)?].as_mut(),
        }
    }
    fn insert(&mut self, field: Field, node: Node<K, V>) {
        match self {
            Self::Sorted(m) => {
                m.insert(field, node);
            }
            Self::Plain { index, slots, free } => {
                let pos = if let Some(i) = free.pop() {
                    slots[i] = Some(node);
                    i
                } else {
                    slots.push(Some(node));
                    slots.len() - 1
                };
                index.insert(field, pos);
            }
        }
    }
    fn remove(&mut self, field: &dyn Component) -> Option<Node<K, V>> {
        match self {
            Self::Sorted(m) => m.remove(field),
            Self::Plain { index, slots, free } => {
                let i = index.remove(field)?;
                free.push(i);
                slots[i].take()
            }
        }
    }
    fn values(&self) -> Level<'_, K, V> {
        match self {
            Self::Sorted(m) => Level::Sorted(m.values()),
            Self::Plain { slots, .. } => Level::Plain(slots.iter().flatten()),
        }
    }
}

#[derive(Clone)]
enum Node<K, V> {
    Branch {
        children: Box<Children<K, V>>,
        count: usize,
    },
    Leaf(Box<(K, V)>),
}
impl<K: MultiKey, V> Node<K, V> {
    fn empty(sorted: bool) -> Self {
        Self::Branch {
            children: Box::new(Children::new(sorted)),
            count: 0,
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Branch { count, .. } => *count,
            Self::Leaf(_) => 1,
        }
    }
    fn find(&self, key: &impl KeyPrefix, n: usize) -> Option<&Self> {
        let mut node = self;
        for i in 0..n {
            let Self::Branch { children, .. } = node else {
                return None;
            };
            node = children.get(key.part(i))?;
        }
        Some(node)
    }
    fn add(&mut self, key: K, value: V, depth: usize, sorted: bool) -> Option<V> {
        let Self::Branch { children, count } = self else {
            unreachable!()
        };
        let part = key.part(depth);
        if let Some(child) = children.get_mut(part) {
            if let Self::Leaf(row) = child {
                return Some(std::mem::replace(&mut row.1, value));
            }
            let old = child.add(key, value, depth + 1, sorted);
            if old.is_none() {
                *count += 1;
            }
            return old;
        }
        let field = part.copy_key();
        let child = if depth + 1 == K::WIDTH {
            Self::Leaf(Box::new((key, value)))
        } else {
            let mut branch = Self::empty(sorted);
            branch.add(key, value, depth + 1, sorted);
            branch
        };
        children.insert(field, child);
        *count += 1;
        None
    }
    fn cut<P: KeyPrefix>(&mut self, prefix: &P) -> usize {
        self.cut_path(0, P::WIDTH, &|i| prefix.part(i))
    }
    fn cut_path<'p>(
        &mut self,
        depth: usize,
        width: usize,
        part_at: &impl Fn(usize) -> &'p dyn Component,
    ) -> usize {
        let Self::Branch { children, count } = self else {
            return 0;
        };
        let part = part_at(depth);
        let removed = if depth + 1 == width {
            children.remove(part).map_or(0, |node| node.len())
        } else {
            // The reference leaves empty ancestor dictionaries in place.
            children
                .get_mut(part)
                .map_or(0, |node| node.cut_path(depth + 1, width, part_at))
        };
        *count -= removed;
        removed
    }
}
enum Level<'a, K, V> {
    Sorted(btree_map::Values<'a, Field, Node<K, V>>),
    Plain(std::iter::Flatten<std::slice::Iter<'a, Option<Node<K, V>>>>),
    One(std::option::IntoIter<&'a Node<K, V>>),
    Snapshot(std::slice::Iter<'a, (K, V)>),
}
struct Rows<'a, K, V> {
    stack: Vec<Level<'a, K, V>>,
    left: usize,
}
impl<'a, K, V> Iterator for Rows<'a, K, V> {
    type Item = (&'a K, &'a V);
    fn next(&mut self) -> Option<Self::Item> {
        while self.left > 0 {
            let next = match self.stack.last_mut()? {
                Level::Sorted(i) => i.next(),
                Level::Plain(i) => i.next(),
                Level::One(i) => i.next(),
                Level::Snapshot(i) => {
                    let (key, value) = i.next()?;
                    self.left -= 1;
                    return Some((key, value));
                }
            };
            match next {
                None => {
                    self.stack.pop();
                }
                Some(Node::Leaf(row)) => {
                    self.left -= 1;
                    return Some((&row.0, &row.1));
                }
                Some(Node::Branch { children, .. }) => self.stack.push(children.values()),
            }
        }
        None
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}
impl<K, V> ExactSizeIterator for Rows<'_, K, V> {}

/// Serialization is application-defined, as in MultiKeyDictionary.
/// The delegates belong to one dictionary, with no mutable global state.
pub type RowSerializer<K, V> = dyn for<'a> Fn(&mut dyn ExactSizeIterator<Item = (&'a K, &'a V)>) -> Result<Vec<u8>>
    + Send
    + Sync;
pub type RowDeserializer<K, V> = dyn Fn(&[u8]) -> Result<Vec<(K, V)>> + Send + Sync;
pub struct MultiKeyCodec<K, V> {
    pub byte_array_serializator: Box<RowSerializer<K, V>>,
    pub byte_array_de_serializator: Box<RowDeserializer<K, V>>,
}
impl<K, V> MultiKeyCodec<K, V> {
    pub fn new(
        encode: impl for<'a> Fn(&mut dyn ExactSizeIterator<Item = (&'a K, &'a V)>) -> Result<Vec<u8>>
        + Send
        + Sync
        + 'static,
        decode: impl Fn(&[u8]) -> Result<Vec<(K, V)>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            byte_array_serializator: Box::new(encode),
            byte_array_de_serializator: Box::new(decode),
        }
    }
}

#[derive(Clone)]
pub struct MultiKeyDictionary<K, V, const SORTED: bool = false> {
    /// Optional caller-managed lock. As in .NET, methods do not acquire it.
    pub sync: Option<Arc<super::DbReaderWriterLock>>,
    root: Node<K, V>,
    // The non-concurrent reference keeps its dimension after the
    // last removal. Only Clear / Deserialize can reset it.
    initialized: bool,
    // Preserve CLR Count field writes without invalidating the subtree sizes.
    count_offset: i64,
    codec: Option<Arc<MultiKeyCodec<K, V>>>,
}
pub type MultiKeySortedDictionary<K, V> = MultiKeyDictionary<K, V, true>;
// Clone the branches themselves, including ancestors with no live leaves.
// .NET 1.144 rebuilds each plain Dictionary in enumeration order, so its
// free slots do not carry over to the copied tree.
impl<K: CopyKey, V: super::DeepCopy> Node<K, V> {
    fn copy_at(&self, depth: usize, c: &mut super::DeepCopyByExpressionTrees) -> Result<Self> {
        match self {
            Self::Leaf(row) => Ok(Self::Leaf(Box::new((
                row.0.copy_with(c)?,
                row.1.copy_with(c)?,
            )))),
            Self::Branch { children, count } => {
                let copied = match children.as_ref() {
                    Children::Sorted(map) => {
                        let mut out = BTreeMap::new();
                        for (part, child) in map {
                            let field = K::copy_part(depth, part.as_ref(), c)?;
                            check(
                                out.insert(field, child.copy_at(depth + 1, c)?).is_none(),
                                "duplicate copied dimension",
                            )?;
                        }
                        Children::Sorted(out)
                    }
                    Children::Plain { index, slots, free } => {
                        let mut out = HashMap::with_capacity(index.len());
                        let mut copied = Vec::with_capacity(index.len());
                        // Dense levels keep their indices without a temporary map.
                        let mut positions = (!free.is_empty()).then(|| vec![0; slots.len()]);
                        for (slot, child) in slots.iter().enumerate() {
                            if let Some(child) = child {
                                if let Some(ref mut map) = positions {
                                    map[slot] = copied.len();
                                }
                                copied.push(Some(child.copy_at(depth + 1, c)?));
                            }
                        }
                        for (part, &slot) in index {
                            let field = K::copy_part(depth, part.as_ref(), c)?;
                            let slot = positions.as_ref().map_or(slot, |map| map[slot]);
                            check(
                                out.insert(field, slot).is_none(),
                                "duplicate copied dimension",
                            )?;
                        }
                        Children::Plain {
                            index: out,
                            slots: copied,
                            free: Vec::new(),
                        }
                    }
                };
                Ok(Self::Branch {
                    children: Box::new(copied),
                    count: *count,
                })
            }
        }
    }
}

impl<K: CopyKey, V: super::DeepCopy, const SORTED: bool> super::DeepCopy
    for MultiKeyDictionary<K, V, SORTED>
{
    fn copy_with(&self, c: &mut super::DeepCopyByExpressionTrees) -> Result<Self> {
        let root = self.root.copy_at(0, c)?;
        Ok(Self {
            sync: self
                .sync
                .as_ref()
                .map(|_| Arc::new(super::DbReaderWriterLock::new())),
            root,
            initialized: self.initialized,
            count_offset: self.count_offset,
            codec: self.codec.clone(),
        })
    }
}
impl<K: CopyKey, V: super::DeepCopy, const SORTED: bool> MultiKeyDictionary<K, V, SORTED> {
    /// CloneMultiKeyDictionary and CloneMultiKeySortedDictionary. One context
    /// spans keys and values. The optional Sync lock starts unlocked, and
    /// application codec handles are shared, like the static CLR delegates.
    pub fn clone_net8(&self) -> Result<Self> {
        super::DeepCopy::deep_copy(self)
    }
}
impl<K: MultiKey, V, const SORTED: bool> Default for MultiKeyDictionary<K, V, SORTED> {
    fn default() -> Self {
        Self::new()
    }
}
impl<K: MultiKey, V, const SORTED: bool> MultiKeyDictionary<K, V, SORTED> {
    pub fn new() -> Self {
        Self {
            root: Node::empty(SORTED),
            initialized: false,
            count_offset: 0,
            sync: None,
            codec: None,
        }
    }
    pub fn with_codec(codec: Arc<MultiKeyCodec<K, V>>) -> Self {
        Self {
            codec: Some(codec),
            ..Self::new()
        }
    }
    pub fn count(&self) -> usize {
        self.root.len()
    }
    pub fn clear(&mut self) {
        self.root = Node::empty(SORTED);
        self.initialized = false;
        self.count_offset = 0;
    }
    pub fn add(&mut self, key: K, value: V) -> Option<V> {
        self.initialized = true;
        self.root.add(key, value, 0, SORTED)
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        match self.root.find(key, K::WIDTH)? {
            Node::Leaf(row) => Some(&row.1),
            Node::Branch { .. } => None,
        }
    }
    pub fn contains(&self, key: &K) -> bool {
        self.get(key).is_some()
    }
    pub fn get_all(&self) -> impl ExactSizeIterator<Item = (&K, &V)> {
        self.get_by_key_start(&())
    }
    pub fn get_by_key_start<'a, P: KeyPrefix>(
        &'a self,
        prefix: &P,
    ) -> impl ExactSizeIterator<Item = (&'a K, &'a V)> + use<'a, K, V, P, SORTED> {
        let node = self.root.find(prefix, P::WIDTH);
        Rows {
            stack: vec![Level::One(node.into_iter())],
            left: node.map_or(0, Node::len),
        }
    }
    pub fn remove(&mut self, key: &K) -> bool {
        self.root.cut(key) != 0
    }
    pub fn remove_prefix<P: KeyPrefix>(&mut self, prefix: &P) -> Result<usize> {
        check(P::WIDTH <= K::WIDTH, "prefix longer than tuple")?;
        if P::WIDTH == 0 {
            return Ok(0);
        }
        Ok(self.root.cut(prefix))
    }
    pub fn serialize(&self) -> Result<Option<Vec<u8>>> {
        self.codec
            .as_ref()
            .map(|codec| (codec.byte_array_serializator)(&mut self.get_all()))
            .transpose()
    }
    pub fn deserialize(&mut self, bytes: &[u8]) -> Result<()> {
        let Some(codec) = &self.codec else {
            return Ok(());
        };
        let rows = (codec.byte_array_de_serializator)(bytes)?;
        self.replace_rows(Some(rows.into_iter().map(Ok)))
    }

    fn decoded_root(rows: Option<impl IntoIterator<Item = Result<(K, V)>>>) -> Result<Node<K, V>> {
        let rows = rows.ok_or_else(|| invalid("MultiKey decoder returned no sequence"))?;
        let mut next = Node::empty(SORTED);
        for row in rows {
            let (k, v) = row?;
            next.add(k, v, 0, SORTED);
        }
        Ok(next)
    }

    // Only the tree and its count change. Preserve Sync and the caller's codec.
    fn install_root(&mut self, next: Node<K, V>) -> Node<K, V> {
        self.initialized = next.len() != 0;
        self.count_offset = 0;
        std::mem::replace(&mut self.root, next)
    }

    fn replace_rows(
        &mut self,
        rows: Option<impl IntoIterator<Item = Result<(K, V)>>>,
    ) -> Result<()> {
        self.install_root(Self::decoded_root(rows)?);
        Ok(())
    }
}

/// A lock-protected sorted dictionary. Enumeration takes a snapshot before
/// releasing the read lock, so the caller may modify the map during iteration.
pub struct MultiKeyConcurrentSortedDictionary<K, V> {
    inner: RwLock<MultiKeySortedDictionary<K, V>>,
    disposed: AtomicBool,
    codec: Option<Arc<MultiKeyCodec<K, V>>>,
}
impl<K: MultiKey, V> Default for MultiKeyConcurrentSortedDictionary<K, V> {
    fn default() -> Self {
        Self::new()
    }
}
impl<K: MultiKey, V> MultiKeyConcurrentSortedDictionary<K, V> {
    pub fn new() -> Self {
        Self {
            inner: RwLock::default(),
            disposed: AtomicBool::new(false),
            codec: None,
        }
    }
    pub fn with_codec(codec: Arc<MultiKeyCodec<K, V>>) -> Self {
        Self {
            codec: Some(codec),
            ..Self::new()
        }
    }
    fn read(&self) -> Result<std::sync::RwLockReadGuard<'_, MultiKeySortedDictionary<K, V>>> {
        self.check_recursion()?;
        let guard = self
            .inner
            .read()
            .map_err(|_| invalid("multi-key lock poisoned"))?;
        self.ensure_open()?;
        Ok(guard)
    }
    fn write(&self) -> Result<std::sync::RwLockWriteGuard<'_, MultiKeySortedDictionary<K, V>>> {
        self.check_recursion()?;
        let guard = self
            .inner
            .write()
            .map_err(|_| invalid("multi-key lock poisoned"))?;
        self.ensure_open()?;
        Ok(guard)
    }
    pub fn add(&self, key: K, value: V) -> Result<Option<V>> {
        Ok(self.write()?.add(key, value))
    }
    pub fn get(&self, key: &K) -> Result<Option<V>>
    where
        V: Clone,
    {
        Ok(self.read()?.get(key).cloned())
    }
    pub fn contains(&self, key: &K) -> Result<bool> {
        Ok(self.read()?.contains(key))
    }
    pub fn count(&self) -> Result<usize> {
        Ok(self.read()?.count())
    }
    pub fn clear(&self) -> Result<()> {
        self.write()?.clear();
        Ok(())
    }
    pub fn remove(&self, key: &K) -> Result<bool> {
        Ok(self.write()?.remove(key))
    }
    pub fn remove_prefix(&self, prefix: &impl KeyPrefix) -> Result<usize> {
        self.write()?.remove_prefix(prefix)
    }
    pub fn deserialize(&self, bytes: &[u8]) -> Result<()> {
        self.deserialize_net8(bytes)
    }
    fn replace_rows(&self, rows: Option<impl IntoIterator<Item = Result<(K, V)>>>) -> Result<()> {
        let next = MultiKeySortedDictionary::decoded_root(rows)?;
        let old = self.write()?.install_root(next);
        // User values may reenter the map from Drop.
        drop(old);
        Ok(())
    }
}
impl<K: MultiKey + Clone, V: Clone> MultiKeyConcurrentSortedDictionary<K, V> {
    pub fn get_by_key_start(&self, prefix: &impl KeyPrefix) -> Result<Vec<(K, V)>> {
        Ok(self
            .read()?
            .get_by_key_start(prefix)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }
    pub fn get_all(&self) -> Result<Vec<(K, V)>> {
        self.get_by_key_start(&())
    }
    pub fn serialize(&self) -> Result<Option<Vec<u8>>> {
        let Some(codec) = &self.codec else {
            return Ok(None);
        };
        let rows = self.get_all()?;
        (codec.byte_array_serializator)(&mut rows.iter().map(|(k, v)| (k, v))).map(Some)
    }
}
