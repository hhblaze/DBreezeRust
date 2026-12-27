//! DBreeze.Net8 1.144 overloads for object[] prefixes and atomic replacement.
use super::{
    Children, Component, Level, MemoryOrder, MultiKey, MultiKeyConcurrentSortedDictionary,
    MultiKeyDictionary, Node, Rows,
};
use crate::{Result, utils::FieldError};
use std::io;

/// A boxed component in a CLR prefix, or null. A null array is distinct
/// from an empty array in Remove.
pub type KeyPart<'a> = Option<&'a dyn Component>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictionaryError {
    Dimension(usize),
    NullKey,
    Disposed,
}
impl std::fmt::Display for DictionaryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dimension(n) => write!(f, "Key dimension is {n}"),
            Self::NullKey => f.write_str("Unsupported key type NULL"),
            Self::Disposed => f.write_str("Cannot access a disposed object."),
        }
    }
}
impl std::error::Error for DictionaryError {}
impl From<DictionaryError> for io::Error {
    fn from(error: DictionaryError) -> Self {
        let kind = if error == DictionaryError::Disposed {
            io::ErrorKind::NotConnected
        } else {
            io::ErrorKind::InvalidInput
        };
        Self::new(kind, error)
    }
}

impl<K: MultiKey, V, const SORTED: bool> MultiKeyDictionary<K, V, SORTED> {
    /// The reference ValueTuple deconstructors start at arity two.
    pub fn new_net8() -> Result<Self> {
        if !(2..=16).contains(&K::WIDTH) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "MultiKey requires 2 to 16 components",
            ));
        }
        Ok(Self::new())
    }

    /// Reject a null component before a new branch can affect slot order.
    pub fn add_net8(&mut self, keys: K::Nullable, value: V) -> Result<Option<V>> {
        self.insert_nullable(keys, value, false)
    }
    fn insert_nullable(
        &mut self,
        keys: K::Nullable,
        value: V,
        concurrent: bool,
    ) -> Result<Option<V>> {
        let Some(key) = K::into_key(keys) else {
            return if concurrent {
                Err(FieldError::ArgumentNull.into())
            } else {
                Err(DictionaryError::NullKey.into())
            };
        };
        Ok(self.add(key, value))
    }

    /// CLR Count is a writable signed field. count() always returns the
    /// actual number of rows, including after an explicit field assignment.
    pub fn count_net8(&self) -> i64 {
        (self.count() as i64).wrapping_add(self.count_offset)
    }
    pub fn set_count_net8(&mut self, value: i64) {
        self.count_offset = value.wrapping_sub(self.count() as i64);
    }

    /// .NET Get and the indexer return default(TValue) for a missing key.
    /// Use get to distinguish it from a stored default.
    pub fn get_or_default(&self, key: &K) -> V
    where
        V: Clone + Default,
    {
        self.get(key).cloned().unwrap_or_default()
    }

    fn boxed_node(&self, parts: &[KeyPart<'_>], plain_remove: bool) -> Result<Option<&Node<K, V>>> {
        let mut node = &self.root;
        for part in parts {
            let Node::Branch { children, .. } = node else {
                return Ok(None);
            };
            let Some(part) = *part else {
                if plain_remove {
                    return Err(DictionaryError::NullKey.into());
                }
                return Err(FieldError::ArgumentNull.into());
            };
            // Comparer<object> rejects incompatible numeric types when
            // comparing with an existing key. A missing ancestor stops early.
            if let Children::Sorted(rows) = children.as_ref()
                && let Some((first, _)) = rows.first_key_value()
                && part.any().type_id() != first.as_ref().any().type_id()
            {
                return Err(FieldError::Argument.into());
            }
            let Some(child) = children.get(part) else {
                return Ok(None);
            };
            node = child;
        }
        Ok(Some(node))
    }

    /// GetAll using the CLR tuple deconstructor. For lazy error delivery
    /// on the first MoveNext use iter_by_key_start_net8(None).
    pub fn get_all_net8(&self) -> Result<impl ExactSizeIterator<Item = (&K, &V)>> {
        self.get_by_key_start_net8(None)
    }

    /// A prefix longer than the tuple never matches, even on a full-key hit.
    pub fn get_by_key_start_net8<'a>(
        &'a self,
        keys: Option<&[KeyPart<'_>]>,
    ) -> Result<impl ExactSizeIterator<Item = (&'a K, &'a V)> + use<'a, K, V, SORTED>> {
        let parts = keys.unwrap_or_default();
        let node = if self.initialized && parts.len() <= K::WIDTH {
            self.boxed_node(parts, false)?
        } else {
            None
        };
        Ok(Rows {
            stack: vec![Level::One(node.into_iter())],
            left: node.map_or(0, Node::len),
        })
    }

    /// Like the CLR iterator, defer prefix validation until the first
    /// request for a row. A failed traversal returns one error, then ends.
    pub fn iter_by_key_start_net8<'a>(
        &'a self,
        keys: Option<&'a [KeyPart<'a>]>,
    ) -> impl Iterator<Item = Result<(&'a K, &'a V)>> + 'a {
        let mut pending = true;
        let mut rows = None;
        std::iter::from_fn(move || {
            if pending {
                pending = false;
                match self.get_by_key_start_net8(keys) {
                    Ok(found) => rows = Some(found),
                    Err(e) => return Some(Err(e)),
                }
            }
            rows.as_mut()?.next().map(Ok)
        })
    }

    /// CLR Remove(object[]). An empty prefix is a no-op.
    pub fn remove_prefix_net8(&mut self, keys: Option<&[KeyPart<'_>]>) -> Result<usize> {
        self.remove_parts(keys, false)
    }

    fn top_level_empty(&self) -> bool {
        match &self.root {
            Node::Branch { children, .. } => match children.as_ref() {
                Children::Sorted(rows) => rows.is_empty(),
                Children::Plain { index, .. } => index.is_empty(),
            },
            Node::Leaf(_) => false,
        }
    }

    fn remove_parts(&mut self, keys: Option<&[KeyPart<'_>]>, concurrent: bool) -> Result<usize> {
        let parts = keys.ok_or(FieldError::ArgumentNull)?;
        if parts.len() > K::WIDTH {
            return Err(FieldError::Argument.into());
        }
        if !self.initialized || (concurrent && self.top_level_empty()) {
            return Ok(0);
        }
        if parts.is_empty() || self.boxed_node(parts, !concurrent)?.is_none() {
            return Ok(0);
        }
        // boxed_node traversed every part, so all of them are present.
        Ok(self.root.cut_path(0, parts.len(), &|i| parts[i].unwrap()))
    }

    /// Replace the live rows only after the decoder finishes successfully.
    /// A missing sequence is invalid. An empty sequence clears the dictionary.
    pub fn deserialize_with_net8<I>(
        &mut self,
        bytes: &[u8],
        decode: impl FnOnce(&[u8]) -> Result<Option<I>>,
    ) -> Result<()>
    where
        I: IntoIterator<Item = Result<(K, V)>>,
    {
        self.replace_rows(decode(bytes)?)
    }
    pub fn deserialize_net8(&mut self, bytes: &[u8]) -> Result<()> {
        self.deserialize(bytes)
    }
}

impl<K: MultiKey, V> MultiKeyConcurrentSortedDictionary<K, V> {
    pub fn new_net8() -> Result<Self> {
        if !(2..=16).contains(&K::WIDTH) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "MultiKey requires 2 to 16 components",
            ));
        }
        Ok(Self::new())
    }

    pub(super) fn ensure_open(&self) -> Result<()> {
        if self.disposed.load(MemoryOrder::Acquire) {
            return Err(DictionaryError::Disposed.into());
        }
        Ok(())
    }

    pub fn add_net8(&self, keys: K::Nullable, value: V) -> Result<Option<V>> {
        self.write()?.insert_nullable(keys, value, true)
    }

    /// Close dictionary operations. Snapshots already returned stay valid.
    pub fn dispose(&self) {
        self.disposed.store(true, MemoryOrder::Release);
    }

    pub fn get_or_default(&self, key: &K) -> Result<V>
    where
        V: Clone + Default,
    {
        Ok(self.get(key)?.unwrap_or_default())
    }

    pub fn get_by_key_start_net8(&self, keys: Option<&[KeyPart<'_>]>) -> Result<Vec<(K, V)>>
    where
        K: Clone,
        V: Clone,
    {
        let data = self.read()?;
        // Unlike the two plain dictionaries, the concurrent variant
        // resets its dimension when there are no top-level branches.
        if data.top_level_empty() {
            return Ok(Vec::new());
        }
        Ok(data
            .get_by_key_start_net8(keys)?
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }

    pub fn remove_prefix_net8(&self, keys: Option<&[KeyPart<'_>]>) -> Result<usize> {
        self.write()?.remove_parts(keys, true)
    }

    /// Build and validate the replacement before acquiring the write lock.
    pub fn deserialize_with_net8<I>(
        &self,
        bytes: &[u8],
        decode: impl FnOnce(&[u8]) -> Result<Option<I>>,
    ) -> Result<()>
    where
        I: IntoIterator<Item = Result<(K, V)>>,
    {
        self.replace_rows(decode(bytes)?)
    }

    pub fn deserialize_net8(&self, bytes: &[u8]) -> Result<()> {
        let Some(codec) = &self.codec else {
            return Ok(());
        };
        self.deserialize_with_net8(bytes, |b| {
            Ok(Some(
                (codec.byte_array_de_serializator)(b)?.into_iter().map(Ok),
            ))
        })
    }
}
