//! Late-bound, nullable MultiKeyDictionary delegates. Pass the same typed
//! pair to any number of dictionaries. Each operation selects the current
//! delegate once, just before the callback.
use super::{Level, MultiKey, MultiKeyConcurrentSortedDictionary, MultiKeyDictionary, Node, Rows};
use crate::{Result, utils::LockError};
use std::{cell::RefCell, sync::Arc};

/// The serializer can enumerate the dictionary repeatedly or stop early.
pub struct Net8MultiKeyRows<'a, K, V>(Source<'a, K, V>);
enum Source<'a, K, V> {
    Tree(&'a Node<K, V>),
    Snapshot(&'a [(K, V)]),
}

impl<K: MultiKey, V> Net8MultiKeyRows<'_, K, V> {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&K, &V)> {
        let (level, left) = match self.0 {
            Source::Tree(root) => (Level::One(Some(root).into_iter()), root.len()),
            Source::Snapshot(rows) => (Level::Snapshot(rows.iter()), rows.len()),
        };
        Rows {
            stack: vec![level],
            left,
        }
    }
    pub fn try_iter(&self) -> impl Iterator<Item = Result<(&K, &V)>> {
        self.iter().map(Ok)
    }
}

pub type Net8RowSerializer<K, V> =
    dyn for<'a> Fn(Net8MultiKeyRows<'a, K, V>) -> Result<Option<Vec<u8>>> + Send + Sync;
pub type Net8DecodedRows<K, V> = Box<dyn Iterator<Item = Result<(K, V)>>>;
pub type Net8RowDeserializer<K, V> =
    dyn Fn(Option<&[u8]>) -> Result<Option<Net8DecodedRows<K, V>>> + Send + Sync;

/// Each delegate may be missing, return null, or report a failure. The
/// tuple and value types identify the CLR IEnumerable<(TKey,TValue)>.
pub struct Net8MultiKeyCodec<K, V> {
    pub byte_array_serializator: Option<Arc<Net8RowSerializer<K, V>>>,
    pub byte_array_de_serializator: Option<Arc<Net8RowDeserializer<K, V>>>,
}
impl<K, V> Default for Net8MultiKeyCodec<K, V> {
    fn default() -> Self {
        Self {
            byte_array_serializator: None,
            byte_array_de_serializator: None,
        }
    }
}
impl<K: MultiKey, V, const SORTED: bool> MultiKeyDictionary<K, V, SORTED> {
    pub fn serialize_net8(&self, codec: &Net8MultiKeyCodec<K, V>) -> Result<Option<Vec<u8>>> {
        match &codec.byte_array_serializator {
            Some(encode) => encode(Net8MultiKeyRows(Source::Tree(&self.root))),
            None => Ok(None),
        }
    }
    /// With no decoder installed the existing rows are left untouched.
    pub fn deserialize_using_net8(
        &mut self,
        bytes: Option<&[u8]>,
        codec: &Net8MultiKeyCodec<K, V>,
    ) -> Result<()> {
        let Some(decode) = &codec.byte_array_de_serializator else {
            return Ok(());
        };
        self.replace_rows(decode(bytes)?)
    }
}

// ReaderWriterLockSlim rejects recursion on the same thread. Check before
// touching std::sync::RwLock, which can otherwise block on a queued writer.
// The address only identifies a live shared borrow. It is never dereferenced.
thread_local! {
    static ACTIVE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}
struct ActiveCall(usize);
impl Drop for ActiveCall {
    fn drop(&mut self) {
        ACTIVE.with_borrow_mut(|stack| {
            let last = stack.pop();
            debug_assert_eq!(last, Some(self.0));
        });
    }
}
impl<K: MultiKey, V> MultiKeyConcurrentSortedDictionary<K, V> {
    pub(super) fn check_recursion(&self) -> Result<()> {
        let id = std::ptr::from_ref(self).addr();
        if ACTIVE.with_borrow(|stack| stack.contains(&id)) {
            return Err(LockError::Recursion.into());
        }
        Ok(())
    }
    fn enter_callback(&self) -> ActiveCall {
        let id = std::ptr::from_ref(self).addr();
        ACTIVE.with_borrow_mut(|stack| stack.push(id));
        ActiveCall(id)
    }
    /// Serialize borrowed, possibly non-Clone values under a read lock.
    /// For reentrant .NET 1.144 callbacks use `serialize_snapshot_net8`.
    pub fn serialize_net8(&self, codec: &Net8MultiKeyCodec<K, V>) -> Result<Option<Vec<u8>>> {
        let Some(encode) = &codec.byte_array_serializator else {
            return Ok(None);
        };
        let data = self.read()?;
        let _active = self.enter_callback();
        encode(Net8MultiKeyRows(Source::Tree(&data.root)))
    }

    /// DBreeze.Net8 1.144 Serialize. Take one stable snapshot, then release the
    /// lock before invoking the application. Use Arc values for shared payloads.
    pub fn serialize_snapshot_net8(
        &self,
        codec: &Net8MultiKeyCodec<K, V>,
    ) -> Result<Option<Vec<u8>>>
    where
        K: Clone,
        V: Clone,
    {
        let Some(encode) = &codec.byte_array_serializator else {
            return Ok(None);
        };
        let rows = self.get_all()?;
        encode(Net8MultiKeyRows(Source::Snapshot(&rows)))
    }

    /// Decode and enumerate privately, then publish the complete replacement.
    pub fn deserialize_using_net8(
        &self,
        bytes: Option<&[u8]>,
        codec: &Net8MultiKeyCodec<K, V>,
    ) -> Result<()> {
        let Some(decode) = &codec.byte_array_de_serializator else {
            return Ok(());
        };
        self.replace_rows(decode(bytes)?)
    }
}
