//! DBreeze HNSW buckets with native floating point storage.
use crate::liana_trie::Table;
pub use crate::turbo_quant::{TurboQuantMode, TurboQuantParams};
use crate::{
    Decode, Encode, Result, Scan, Transaction, check,
    data_types::to_index,
    invalid,
    utils::{
        biser::{collection, decode_zig_zag, encode_zig_zag, unpack_collection},
        compression::gzip_fastest,
        gunzip, read_varint, varint,
    },
};
use std::collections::HashSet;
use std::sync::{Arc, Weak};
mod build;
mod draft;
#[cfg(test)]
mod neighbors_tests;
mod net8;
mod removal;
mod traversal;
pub(crate) use net8::Bindings;
pub use net8::{Net8TurboQuantParams, Net8VectorLoader, Net8VectorTableParameters};
use std::rc::Rc;
mod verify;
pub use verify::VectorTableStats;
pub(crate) type BucketStates = std::collections::BTreeMap<i32, (FastRandom, NeighbourSelection)>;
use crate::utils::FastRandom;
use traversal::{Candidate, Traversal};

/// How to select and order neighbours in an HNSW level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NeighbourSelection {
    #[default]
    Simple,
    Heuristic,
}

/// Transaction-local settings for one dedicated vector table. Configure an
/// external source separately with Transaction::set_vector_loader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VectorTableParameters {
    /// Zero selects 70% of available logical processors, rounded up.
    pub quantity_of_logical_processors_to_compute: usize,
    /// Checked before assigning each partition of a 1000-item batch.
    pub bucket_size: usize,
    pub neighbour_selection: NeighbourSelection,
    pub turbo_quant: TurboQuantParams,
}
impl Default for VectorTableParameters {
    fn default() -> Self {
        Self {
            quantity_of_logical_processors_to_compute: 0,
            bucket_size: 100_000,
            neighbour_selection: NeighbourSelection::Simple,
            turbo_quant: TurboQuantParams::default(),
        }
    }
}
impl VectorTableParameters {
    fn workers(self) -> usize {
        let available = std::thread::available_parallelism().map_or(1, usize::from);
        match self.quantity_of_logical_processors_to_compute {
            0 => (available * 7).div_ceil(10),
            n => available.min(n),
        }
    }
}

#[derive(Clone, Copy)]
struct Source<'a> {
    loader: Option<&'a Loader>,
    draft: Option<&'a draft::GraphDraft>,
    removals: Option<&'a removal::State>,
    replay: Option<&'a net8::Replay>,
    pending: Option<&'a std::collections::BTreeMap<i64, Vec<f32>>>,
    clr_quant: bool,
    width: usize,
    quant: Option<TurboQuantParams>,
    cache: &'a crate::turbo_quant::Cache,
}
impl Source<'_> {
    fn components<T: Component>(self, table: &Table, id: i64) -> Result<Option<Vec<T>>> {
        if let Some(loader) = self.loader {
            return loader.typed::<T>()?(id);
        }
        self.inline_optional(table, id)?
            .as_deref()
            .map(T::unpack)
            .transpose()
    }
    fn get<T: Component>(self, table: &Table, id: i64) -> Result<Vec<T>> {
        self.components(table, id)?.ok_or_else(missing)
    }
    fn inline_optional(self, table: &Table, id: i64) -> Result<Option<Vec<u8>>> {
        if let Some(bytes) = self.replay.and_then(|cache| cache.coordinates(id)) {
            return Ok(Some(bytes.to_vec()));
        }
        if let Some(v) = self.pending.and_then(|rows| rows.get(&id)) {
            return Ok(Some(f32::pack(v)));
        }
        let read_quant = |params: TurboQuantParams| -> Result<Option<Vec<u8>>> {
            let Some(data) = table.get(&to_index(params.prefix(), &[&id])?)? else {
                return Ok(None);
            };
            Ok(Some(f32::pack(&self.cache.decode(
                params,
                &data,
                self.clr_quant,
            )?)))
        };
        let preferred = self.quant.filter(|p| p.is_enabled());
        if let Some(p) = preferred
            && let Some(data) = read_quant(p)?
        {
            return Ok(Some(data));
        }
        if let Some(data) = table.get(&to_index(5, &[&id])?)? {
            return gunzip(&data, 256 * 1024 * 1024).map(Some);
        }
        if let Some(p) = self.quant
            && self.replay.is_none()
        {
            for mode in [TurboQuantMode::Mse, TurboQuantMode::InnerProduct] {
                if preferred.is_none_or(|selected| selected.mode != mode)
                    && let Some(data) = read_quant(TurboQuantParams { mode, ..p })?
                {
                    return Ok(Some(data));
                }
            }
        }
        Ok(None)
    }
    fn resolve<T: Component>(
        self,
        table: &Table,
        id: i64,
        addr: &[u8],
        ignore_deleted: bool,
        last_bucket: &mut Option<Bucket>,
    ) -> Result<Option<VectorEntry<T>>> {
        check(addr.len() == 8, "vector address")?;
        if let Some(state) = self.removals {
            state.check_reader()?;
        }
        let bucket = i32::decode(&addr[..4])?;
        let index = i32::decode(&addr[4..])? as usize;
        if self.replay.is_none() {
            if last_bucket.as_ref().is_none_or(|b| b.number != bucket) {
                *last_bucket = Some(
                    if let Some(meta) = self.draft.and_then(|d| d.buckets.get(&bucket)) {
                        *meta
                    } else {
                        let key = to_index(3, &[&bucket])?;
                        let record = table
                            .lookup(&key)?
                            .ok_or_else(|| invalid("missing bucket"))?;
                        let bytes = table
                            .payload(record)?
                            .ok_or_else(|| invalid("null bucket"))?;
                        let meta = Bucket::unpack_net8_counts(&bytes)?;
                        check(meta.number == bucket, "bucket id mismatch")?;
                        meta
                    },
                );
            }
            check(
                index < last_bucket.as_ref().unwrap().count,
                "invalid vector address",
            )?;
        }
        let n = match self.replay.and_then(|cache| cache.node(bucket, index)) {
            Some(bytes) => Node::unpack(bytes, index)?.0,
            None => self.node(table, bucket, index)?,
        };
        check(self.replay.is_some() || n.id == id, "vector id mismatch")?;
        if ignore_deleted
            && (n.deleted || self.removals.is_some_and(|s| s.marked(bucket, index, n.id)))
        {
            return Ok(None);
        }
        let data = self.components(table, n.id)?;
        Ok(Some((id, data)))
    }
}
/// A present external ID can have no coordinates. Absent IDs are skipped.
pub type VectorEntry<T> = (i64, Option<Vec<T>>);
// Only explicit historical modes write through the caller's buffers.
enum InsertInput<'a, T> {
    Native,
    Net8,
    Replay(&'a mut dyn FnMut(usize, &[T])),
}
const MISSING_VECTOR: &str = "missing vector, check loader and quantization mode";
fn missing() -> std::io::Error {
    invalid(MISSING_VECTOR)
}

/// Missing inline coordinates during CLR-compatible HNSW search.
/// The CLR worker raises the inner exception inside AggregateException.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net8MissingCoordinates {
    pub external_id: i64,
    pub inner: crate::utils::FieldError,
}
impl std::fmt::Display for Net8MissingCoordinates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(MISSING_VECTOR)
    }
}
impl std::error::Error for Net8MissingCoordinates {}

/// A CLR search followed an edge to a node absent from storage. This can
/// happen after a query flushed a replacement before rollback. The DLL
/// wraps a NullReferenceException in AggregateException.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net8MissingVectorNode {
    pub bucket: i32,
    pub index: usize,
}
impl std::fmt::Display for Net8MissingVectorNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "missing vector node {} in bucket {}",
            self.index, self.bucket
        )
    }
}
impl std::error::Error for Net8MissingVectorNode {}

fn required<T>((id, value): VectorEntry<T>) -> Result<(i64, Vec<T>)> {
    Ok((id, value.ok_or_else(missing)?))
}
fn vector_node(table: &Table, bucket: i32, id: usize) -> Result<Node> {
    let bytes = table
        .get(&key2(bucket, id)?)?
        .ok_or_else(|| invalid("missing node"))?;
    Ok(Node::unpack(&bytes, id)?.0)
}
type Callback<T> = dyn Fn(i64) -> Result<Option<Vec<T>>>;
#[derive(Clone)]
pub(crate) struct Loader(Rc<dyn std::any::Any>);
impl Loader {
    fn typed<T: Component>(&self) -> Result<&Callback<T>> {
        self.0
            .downcast_ref::<Rc<Callback<T>>>()
            .map(Rc::as_ref)
            .ok_or_else(|| invalid("wrong vector loader type"))
    }
}
#[derive(Default)]
pub(crate) struct ReadCache {
    table: Weak<Table>,
    clr_quant: bool,
    values: std::collections::HashMap<(i32, usize), CachedNode>,
    bytes: usize,
}
#[derive(Clone)]
struct CachedNode {
    node: Arc<Node>,
    data: Option<Arc<[u8]>>,
}
impl ReadCache {
    fn load(
        &mut self,
        table: &Arc<Table>,
        bucket: i32,
        id: usize,
        source: Source<'_>,
        clr: bool,
    ) -> Result<CachedNode> {
        if self.clr_quant != source.clr_quant
            || !std::ptr::eq(self.table.as_ptr(), Arc::as_ptr(table))
        {
            self.clr_quant = source.clr_quant;
            self.values.clear();
            self.bytes = 0;
            self.table = Arc::downgrade(table);
        }
        // A flush expires draft InnerProduct coordinates and historical
        // replay data without necessarily changing the table snapshot.
        let transient = source.draft.is_some()
            || source.pending.is_some_and(|rows| !rows.is_empty())
            || source.replay.is_some_and(net8::Replay::has_points);
        if !transient && let Some(value) = self.values.get(&(bucket, id)) {
            return Ok(value.clone());
        }
        let stored;
        let bytes = if let Some(bytes) = source.draft.and_then(|d| d.node(bucket, id)) {
            bytes
        } else {
            stored = table.get(&key2(bucket, id)?)?.ok_or_else(|| {
                if clr {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        Net8MissingVectorNode { bucket, index: id },
                    )
                } else {
                    invalid("missing vector node")
                }
            })?;
            &stored
        };
        let node = Arc::new(Node::unpack(bytes, id)?.0);
        // A table snapshot fixes the topology. A callback may supply
        // different coordinates for the next search on that same snapshot.
        let data = if source.loader.is_some() {
            None
        } else {
            Some(source.inline_optional(table, node.id)?.ok_or_else(|| {
                if !clr {
                    return missing();
                }
                let inner = if source.width == 4 {
                    crate::utils::FieldError::NullReference
                } else {
                    crate::utils::FieldError::ArgumentNull
                };
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    Net8MissingCoordinates {
                        external_id: node.id,
                        inner,
                    },
                )
            })?)
        };
        let size = data.as_ref().map_or(0, Vec::len)
            + node
                .links
                .iter()
                .map(|l| l.capacity() * 8 + 24)
                .sum::<usize>()
            + node
                .protected
                .iter()
                .map(|(_, v)| v.capacity() * 8 + 32)
                .sum::<usize>()
            + 152;
        const LIMIT: usize = 32 * 1024 * 1024;
        if self.bytes + size > LIMIT {
            self.bytes = 0;
            self.values.clear();
        }
        let result = CachedNode {
            node,
            data: data.map(Into::into),
        };
        if !transient && size <= LIMIT {
            self.values.insert((bucket, id), result.clone());
            self.bytes += size;
        }
        Ok(result)
    }
}
/// Numeric component stored by value. Loader results are dispatched by
/// their concrete component type to avoid repacking a Vec on every call.
pub trait Component: Copy + 'static {
    fn as_f64(self) -> f64;
    fn dot(a: &[Self], b: &[Self]) -> f64 {
        a.iter().zip(b).map(|(x, y)| x.as_f64() * y.as_f64()).sum()
    }
    fn magnitude(v: &[Self]) -> f64 {
        Self::dot(v, v).sqrt()
    }
    fn from_f64(value: f64) -> Self;
    fn pack(v: &[Self]) -> Vec<u8>;
    fn unpack(data: &[u8]) -> Result<Vec<Self>>;
}
macro_rules! component {
    ($t:ty) => {
        impl Component for $t {
            fn dot(a: &[Self], b: &[Self]) -> f64 {
                // DBreeze.Net8 Vector.Dot on x64 reduces each 256-bit vector
                // separately before accumulating its scalar result.
                let mut acc = 0.0 as Self;
                let width = 32 / std::mem::size_of::<Self>();
                let mut left = a.chunks_exact(width);
                let mut right = b.chunks_exact(width);
                for (u, v) in left.by_ref().zip(right.by_ref()) {
                    let pair = |i: usize| u[i] * v[i] + u[i + 1] * v[i + 1];
                    let lo = pair(0) + pair(2);
                    acc += if width == 4 {
                        lo
                    } else {
                        lo + (pair(4) + pair(6))
                    };
                }
                for (&x, &y) in left.remainder().iter().zip(right.remainder()) {
                    acc += x * y;
                }
                acc as f64
            }
            fn magnitude(v: &[Self]) -> f64 {
                (Self::dot(v, v).sqrt() as Self) as f64
            }
            fn as_f64(self) -> f64 {
                self as f64
            }
            fn from_f64(value: f64) -> Self {
                value as Self
            }
            fn pack(v: &[Self]) -> Vec<u8> {
                v.iter().flat_map(|x| x.to_le_bytes()).collect()
            }
            fn unpack(data: &[u8]) -> Result<Vec<Self>> {
                let n = std::mem::size_of::<Self>();
                check(data.len().is_multiple_of(n), "invalid vector length")?;
                Ok(data
                    .chunks_exact(n)
                    .map(|p| Self::from_le_bytes(p.try_into().unwrap()))
                    .collect())
            }
        }
    };
}
component!(f32);
component!(f64);
fn integer(n: i64, b: &mut Vec<u8>) {
    varint(encode_zig_zag(n), b)
}
fn number(b: &mut &[u8]) -> Result<i64> {
    let v = read_varint(b)?;
    Ok(decode_zig_zag(v))
}
fn index(b: &mut &[u8]) -> Result<usize> {
    let n = number(b)?;
    check((0..=i32::MAX as i64).contains(&n), "invalid vector index")?;
    Ok(n as usize)
}
#[derive(Clone)]
struct Node {
    id: i64,
    links: Vec<Vec<usize>>,
    deleted: bool,
    protected: Vec<(usize, Vec<usize>)>,
}
impl Node {
    fn pack(&self, i: usize) -> Vec<u8> {
        fn pack_indices(values: &[usize], out: &mut Vec<u8>) {
            let mut list = Vec::with_capacity(values.len() * 2);
            for &id in values {
                integer(id as i64, &mut list);
            }
            collection(list, out);
        }
        let mut layers = Vec::new();
        for adjacent in &self.links {
            pack_indices(adjacent, &mut layers);
        }
        let mut b = Vec::new();
        collection(layers, &mut b);
        integer(self.links.len() as i64 - 1, &mut b);
        integer(i as i64, &mut b);
        integer(self.id, &mut b);
        b.push(self.deleted as u8);
        let mut protected = Vec::new();
        for (level, ids) in &self.protected {
            integer(*level as i64, &mut protected);
            pack_indices(ids, &mut protected);
        }
        collection(protected, &mut b);
        b
    }
    fn unpack(bytes: &[u8], id: usize) -> Result<(Self, usize)> {
        Self::decode::<true>(bytes, id)
    }

    // Soft deletion needs the flag and identity, but must check the same
    // link indices and protected layers as a full graph read.
    fn decode<const KEEP_EDGES: bool>(bytes: &[u8], id: usize) -> Result<(Self, usize)> {
        fn indices<const KEEP: bool>(src: &mut &[u8]) -> Result<Vec<usize>> {
            let packed = unpack_collection(src)?;
            let mut l = &packed[..];
            let mut result = Vec::with_capacity(if KEEP { l.len() } else { 0 });
            while !l.is_empty() {
                let i = index(&mut l)?;
                if KEEP {
                    result.push(i);
                }
            }
            Ok(result)
        }
        let mut b = bytes;
        let layers = unpack_collection(&mut b)?;
        let mut src = &layers[..];
        let mut links = vec![];
        let mut layer_count = 0;
        while !src.is_empty() {
            let adjacent = indices::<KEEP_EDGES>(&mut src)?;
            if KEEP_EDGES {
                links.push(adjacent);
            }
            layer_count += 1;
        }
        check(
            index(&mut b)? + 1 == layer_count && index(&mut b)? == id,
            "HNSW node mismatch",
        )?;
        let external = number(&mut b)?;
        let pos = bytes.len() - b.len();
        check(matches!(b.first(), Some(0 | 1)), "invalid deletion flag")?;
        let deleted = b[0] != 0;
        b = &b[1..];
        let mut protected = Vec::new();
        // Older graphs predate the optional protected connection dictionary.
        if !b.is_empty() && b[0] != 1 {
            let item = unpack_collection(&mut b)?;
            let mut part = &item[..];
            while !part.is_empty() {
                let level = index(&mut part)?;
                check(level < layer_count, "invalid protected HNSW level")?;
                let list = indices::<KEEP_EDGES>(&mut part)?;
                if KEEP_EDGES {
                    protected.push((level, list));
                }
            }
        }
        Ok((
            Self {
                id: external,
                links,
                deleted,
                protected,
            },
            pos,
        ))
    }
    fn protect(&mut self, peer: usize) {
        if let Some((_, set)) = self.protected.iter_mut().find(|(level, _)| *level == 0) {
            if !set.contains(&peer) {
                set.push(peer);
            }
        } else {
            self.protected.push((0, vec![peer]));
        }
        if !self.links[0].contains(&peer) {
            self.links[0].push(peer);
        }
    }
}
#[derive(Clone, Copy)]
struct Bucket {
    number: i32,
    entry: usize,
    count: usize,
    deleted: usize,
}
impl Bucket {
    fn decoder(clr: bool) -> fn(&[u8]) -> Result<Self> {
        if clr {
            Self::unpack_net8_counts
        } else {
            Self::unpack
        }
    }
    fn unpack(b: &[u8]) -> Result<Self> {
        let s = Self::unpack_net8_counts(b)?;
        check(s.deleted <= s.count, "invalid vector bucket")?;
        Ok(s)
    }
    // A CLR rollback followed by another removal may persist deleted > count.
    // Only the signed composer counters can represent that state.
    fn unpack_net8_counts(mut b: &[u8]) -> Result<Self> {
        let s = Self {
            number: index(&mut b)? as i32,
            entry: index(&mut b)?,
            count: index(&mut b)?,
            deleted: index(&mut b)?,
        };
        check(s.entry < s.count, "invalid vector bucket")?;
        Ok(s)
    }
    fn pack(&self) -> Vec<u8> {
        let mut b = vec![];
        for v in [self.number as usize, self.entry, self.count, self.deleted] {
            integer(v as i64, &mut b)
        }
        b
    }
}
// Validate the full request, including overwritten items. Reversing the
// unique suffix preserves the order of the last occurrences across batches.
fn prepare_vectors<'a, T: Component>(
    items: impl DoubleEndedIterator<Item = (i64, Option<&'a [T]>)> + ExactSizeIterator + Clone,
) -> Result<Vec<(i64, Vec<T>)>> {
    use crate::utils::FieldError;
    let mut previous = 0;
    let (mut ascending, mut descending) = (true, true);
    let mut width = 0;
    for (i, (id, coordinates)) in items.clone().enumerate() {
        let v = coordinates.ok_or(FieldError::ArgumentNull)?;
        if i == 0 {
            width = v.len();
        } else {
            ascending &= id > previous;
            descending &= id < previous;
        }
        previous = id;
        if width == 0 || v.len() != width || v.iter().any(|x| !x.as_f64().is_finite()) {
            return Err(FieldError::Argument.into());
        }
    }
    let prepare = |(id, v): (i64, Option<&[T]>)| (id, normalized_copy(v.expect("validated")));
    if ascending || descending {
        return Ok(items.map(prepare).collect());
    }
    let mut seen = HashSet::with_capacity(items.len());
    let mut values: Vec<_> = items
        .rev()
        .filter(|(id, _)| seen.insert(*id))
        .map(prepare)
        .collect();
    values.reverse();
    Ok(values)
}

fn normalize<T: Component>(v: &[T]) -> Result<Vec<T>> {
    if v.is_empty() || v.iter().any(|x| !x.as_f64().is_finite()) {
        return Err(crate::utils::FieldError::Argument.into());
    }
    Ok(normalized_copy(v))
}

// All components are finite. The sum of squares may still overflow.
fn normalized_copy<T: Component>(v: &[T]) -> Vec<T> {
    let n = T::magnitude(v);
    if n.is_finite() {
        let mut result = v.to_vec();
        scale_to_unit(&mut result, n);
        return result;
    }
    let peak = v.iter().map(|x| x.as_f64().abs()).fold(0., f64::max);
    let norm = v
        .iter()
        .map(|x| {
            let scaled = x.as_f64() / peak;
            scaled * scaled
        })
        .sum::<f64>()
        .sqrt();
    v.iter()
        .map(|x| T::from_f64((x.as_f64() / peak) / norm))
        .collect()
}

fn normalize_in_place<T: Component>(v: &mut [T]) -> Result<()> {
    let n = T::magnitude(v);
    check(n.is_finite(), "non-finite magnitude")?;
    scale_to_unit(v, n);
    Ok(())
}
fn scale_to_unit<T: Component>(v: &mut [T], n: f64) {
    if n >= 1e-10 {
        for x in v {
            *x = T::from_f64(x.as_f64() / n);
        }
    }
}
fn distance<T: Component>(a: &[T], b: &[T], clr: bool) -> Result<f64> {
    // Node.From(departure) calls the distance function with departure
    // first. The dot product uses its width, even for an insertion.
    if clr {
        return net8::query_distance(b, a);
    }
    check(a.len() == b.len(), "vector dimension mismatch")?;
    let d = T::from_f64(1.0 - T::dot(a, b)).as_f64();
    check(d.is_finite(), "non-finite distance")?;
    Ok(d)
}
fn key2(bucket: i32, id: usize) -> Result<Vec<u8>> {
    to_index(2, &[&bucket, &(id as i32)])
}
// Single.CompareTo and Double.CompareTo order NaNs before numbers,
// consider all NaNs equal and treat both signed zeros as equal.
fn compare_distance(a: f64, b: f64) -> std::cmp::Ordering {
    a.partial_cmp(&b)
        .unwrap_or_else(|| b.is_nan().cmp(&a.is_nan()))
}

// Composer enqueues traversal results into a local .NET PriorityQueue,
// then drains it into the final queue. Both use a four-way min heap.
// Equal distances are common with 1-bit MSE. Picking the smallest external
// ID instead changes both ordering and membership at the limit.
fn rank_hits(hits: &mut [(i64, f64)]) {
    use compare_distance as compare;
    // Preserve insertion order while building the first queue.
    for index in 1..hits.len() {
        let mut i = index;
        while i > 0 {
            let parent = (i - 1) / 4;
            if compare(hits[i].1, hits[parent].1).is_ge() {
                break;
            }
            hits.swap(i, parent);
            i = parent;
        }
    }
    fn drain(heap: &mut [(i64, f64)]) {
        for end in (1..heap.len()).rev() {
            heap.swap(0, end);
            let mut parent = 0;
            while parent * 4 + 1 < end {
                let mut child = parent * 4 + 1;
                for i in child + 1..(child + 4).min(end) {
                    if compare(heap[i].1, heap[child].1).is_lt() {
                        child = i;
                    }
                }
                if compare(heap[parent].1, heap[child].1).is_le() {
                    break;
                }
                heap.swap(parent, child);
                parent = child;
            }
        }
        heap.reverse();
    }
    drain(hits);
    // Sorted insertion already satisfies the heap invariant. A second
    // drain can only affect the order of tied candidates.
    if hits.windows(2).any(|p| compare(p[0].1, p[1].1).is_eq()) {
        drain(hits);
    }
}
impl Transaction<'_> {
    /// Like the .NET reference, quantize only local f32 vectors. The seed and
    /// mode must be configured again before reading in another transaction.
    pub fn set_turbo_quant(&mut self, table: &str, params: TurboQuantParams) -> Result<()> {
        check(
            params.bit_width <= 8
                || (params.mode == TurboQuantMode::InnerProduct && params.bit_width == 9),
            "TurboQuant codebook width exceeds 8",
        )?;
        *self.vector_reads.get_mut() = ReadCache::default();
        self.quantization.insert(table.to_owned(), params);
        Ok(())
    }
    fn source<T: Component>(&self, table: &str, clr: bool) -> Source<'_> {
        let quant = self
            .quantization
            .get(table)
            .copied()
            .filter(|_| std::mem::size_of::<T>() == 4);
        Source {
            loader: self.vector_loaders.get(table),
            draft: self.net8_vectors.drafts.get(table),
            removals: clr.then(|| self.net8_vectors.removals::<T>(table)),
            pending: clr.then(|| self.net8_vectors.pending_coordinates::<T>(table)),
            replay: if clr {
                self.net8_vectors.replay::<T>(table)
            } else {
                None
            },
            width: std::mem::size_of::<T>(),
            clr_quant: clr && quant.is_some(),
            quant,
            cache: &self.quantizer,
        }
    }
    /// Register the normalized external vectors for a dedicated table on every transaction.
    pub fn set_vector_loader<T: Component>(
        &mut self,
        table: &str,
        load: impl Fn(i64) -> Result<Vec<T>> + 'static,
    ) {
        self.set_nullable_vector_loader(table, move |id| load(id).map(Some))
    }
    /// Supply normalized coordinates on the transaction owner thread.
    /// Returning None keeps the ID visible to nullable enumeration.
    pub fn set_nullable_vector_loader<T: Component>(
        &mut self,
        table: &str,
        load: impl Fn(i64) -> Result<Option<Vec<T>>> + 'static,
    ) {
        *self.vector_reads.get_mut() = ReadCache::default();
        let callback: Rc<Callback<T>> = Rc::new(load);
        self.vector_loaders
            .insert(table.to_owned(), Loader(Rc::new(callback)));
    }
    fn bucket_rows(table: &Arc<Table>) -> Result<impl Iterator<Item = Result<Bucket>> + '_> {
        Self::decode_bucket_rows(table, Bucket::unpack)
    }
    fn decode_bucket_rows(
        table: &Arc<Table>,
        decode: fn(&[u8]) -> Result<Bucket>,
    ) -> Result<impl Iterator<Item = Result<Bucket>> + '_> {
        Ok(crate::Rows::<Vec<u8>, Vec<u8>>::new(
            table.clone(),
            Scan::default().prefix(3u8)?.pin_snapshot(),
        )
        .map(move |row| {
            let row = row?;
            let bucket = decode(&row.value()?.ok_or_else(|| invalid("null bucket"))?)?;
            check(
                row.key == to_index(3, &[&bucket.number])?,
                "bucket id mismatch",
            )?;
            // 1.144 identifies buckets by key. Missing numbers do not
            // renumber the remaining nodes or their external addresses.
            check(bucket.number >= 0, "negative HNSW bucket id")?;
            Ok(bucket)
        }))
    }
    fn vector_totals(&self, table: &str) -> Result<(u64, u64)> {
        let mut total = 0;
        let mut deleted = 0;
        let draft = self.net8_vectors.drafts.get(table);
        for row in Self::bucket_rows(&self.read(table)?)? {
            let bucket = row?;
            if draft.is_some_and(|d| d.buckets.contains_key(&bucket.number)) {
                continue;
            }
            total += bucket.count as u64;
            deleted += bucket.deleted as u64;
        }
        if let Some(draft) = draft {
            for bucket in draft.buckets.values() {
                check(bucket.deleted <= bucket.count, "invalid vector bucket")?;
                total += bucket.count as u64;
                deleted += bucket.deleted as u64;
            }
        }
        Ok((total, deleted))
    }
    pub fn vectors_count(&self, table: &str, only_deleted: bool) -> Result<u64> {
        self.net8_vectors.ensure_usable()?;
        let (total, deleted) = self.vector_totals(table)?;
        Ok(if only_deleted {
            deleted
        } else {
            total - deleted
        })
    }
    pub fn vectors_remove(&mut self, table: &str, ids: &[i64]) -> Result<()> {
        self.net8_vectors.ensure_usable()?;
        self.require_owner()?;
        if self.read(table)?.is_absent() || ids.is_empty() {
            return Ok(());
        }
        self.stage_before_native_write(table)?;
        if self
            .remove_vectors(table, ids.iter().copied(), removal::Batch::new(false))?
            .count
            > 0
        {
            self.net8_vectors.invalidate_counts(table);
        }
        Ok(())
    }
    // Validate the entire batch before changing any node or bucket.
    fn remove_vectors(
        &mut self,
        table: &str,
        ids: impl IntoIterator<Item = i64>,
        mut batch: removal::Batch,
    ) -> Result<removal::Batch> {
        let mut t = self.write(table)?;
        for id in ids {
            check(batch.stage(&t, id, None, false)?, "missing node")?;
        }
        batch.apply(&mut t)?;
        Ok(batch)
    }
    /// Apply these settings before insertions and queries on this table.
    pub fn set_vector_table_parameters(
        &mut self,
        table: &str,
        params: VectorTableParameters,
    ) -> Result<()> {
        check(
            (1..=i32::MAX as usize).contains(&params.bucket_size),
            "invalid HNSW bucket size",
        )?;
        self.set_turbo_quant(table, params.turbo_quant)?;
        self.vector_settings.insert(table.to_owned(), params);
        Ok(())
    }
    fn build_buckets<T: Component + Sync>(
        &self,
        table: &str,
        values: &mut [(i64, Vec<T>)],
        settings: VectorTableParameters,
        mse: &[(Vec<u8>, Vec<T>)],
        mode: build::Mode<'_>,
    ) -> Result<Vec<build::Output>> {
        let clr = mode.clr;
        let view = self.read(table)?;
        let buckets = self.graph_buckets(table, &view, clr)?;
        let staged = self
            .net8_vectors
            .drafts
            .get(table)
            .map_or(0, |d| d.nodes.len() as u64);
        for b in &buckets {
            check(
                b.count as u64 <= view.count().saturating_add(staged),
                "invalid HNSW bucket directory",
            )?;
        }
        let source = self.source::<T>(table, clr);
        let dim = values[0].1.len();
        // The compatibility binding checks the first nonempty entry once.
        // Native transactions read it from the current snapshot.
        if !clr && let Some(b) = buckets.iter().find(|b| b.count > 0) {
            let first = vector_node(&view, b.number, b.entry)?;
            let width = source.get::<T>(&view, first.id)?.len();
            check(width != 0, "missing HNSW entry point coordinates")?;
            if width != dim {
                return Err(crate::utils::FieldError::Argument.into());
            }
        }
        let jobs = build::schedule(
            buckets,
            values.len(),
            settings,
            self.vector_rng.get(table),
            mode.historical,
        )?;
        if let Some(loader) = source.loader {
            loader.typed::<T>()?;
            // Node.Item resolves new and stored coordinates through GetItem.
            // Fetch each new point once on the transaction owner thread. A
            // singleton graph computes no distances and needs no coordinates.
            for job in &jobs {
                if job.meta.count == 0 && job.inputs.len() == 1 {
                    continue;
                }
                for &index in &job.inputs {
                    let id = values[index].0;
                    let data = source.get::<T>(&view, id)?;
                    check(
                        data.len() == dim && data.iter().all(|v| v.as_f64().is_finite()),
                        "invalid external vector",
                    )?;
                    values[index].1 = data;
                }
            }
        }
        let values = &*values;
        let mut output = Vec::with_capacity(jobs.len());
        let mut fresh = Vec::new();
        for job in jobs {
            if job.meta.count == 0 {
                fresh.push(job);
                continue;
            }
            let bucket = job.meta.number;
            let entry = job.meta.entry;
            let detached =
                source.replay.is_some() && self.net8_vectors.detached::<T>(table, bucket);
            output.push(build::build(job, values, mse, mode, detached, |id| {
                let node = match source.replay.and_then(|r| r.entry(bucket, id)) {
                    Some(bytes) if id == entry => Node::unpack(bytes, id)?.0,
                    _ => source.node(&view, bucket, id)?,
                };
                let vector = source.get::<T>(&view, node.id)?;
                check(
                    mode.historical || vector.len() == dim,
                    "vector dimension mismatch",
                )?;
                Ok((node, vector))
            })?);
        }
        let workers = settings.workers().min(fresh.len());
        let mut pending = fresh.into_iter();
        while !pending.as_slice().is_empty() {
            let new_bucket = |job| {
                build::build(job, values, mse, mode, false, |_| {
                    Err(invalid("unexpected existing node"))
                })
            };
            if workers == 1 || pending.len() == 1 {
                output.push(new_bucket(pending.next().unwrap())?);
                continue;
            }
            std::thread::scope(|scope| -> Result<()> {
                let mut tasks = Vec::new();
                for job in pending.by_ref().take(workers) {
                    tasks.push(
                        std::thread::Builder::new().spawn_scoped(scope, move || new_bucket(job))?,
                    );
                }
                for task in tasks {
                    output.push(task.join().map_err(|_| invalid("HNSW worker failed"))??);
                }
                Ok(())
            })?;
        }
        Ok(output)
    }
    pub fn vectors_insert<T: Component + Sync>(
        &mut self,
        table: &str,
        items: &[(i64, Vec<T>)],
    ) -> Result<()> {
        self.net8_vectors.ensure_usable()?;
        let values = prepare_vectors(items.iter().map(|(id, v)| (*id, Some(v.as_slice()))))?;
        if !items.is_empty() {
            self.stage_before_native_write(table)?;
        }
        self.insert_vectors(table, values, InsertInput::Native, false, false)?;
        if !items.is_empty() {
            self.net8_vectors.invalidate_counts(table);
        }
        Ok(())
    }

    fn insert_vectors<T: Component + Sync>(
        &mut self,
        table: &str,
        mut values: Vec<(i64, Vec<T>)>,
        input: InsertInput<'_, T>,
        allow_repeats: bool,
        trailing_null: bool,
    ) -> Result<usize> {
        let Some((_, first)) = values.first() else {
            return Ok(0);
        };
        self.write(table)?;
        let clr = !matches!(input, InsertInput::Native);
        let mut caller = match input {
            InsertInput::Replay(callback) => Some(callback),
            _ => None,
        };
        let quant = self
            .source::<T>(table, clr)
            .quant
            .filter(|p| p.is_enabled() && !self.vector_loaders.contains_key(table));
        let replay = clr && self.net8_vectors.replay::<T>(table).is_some();
        let mut unique = HashSet::new();
        if caller.is_some() {
            unique.reserve(values.len());
            for (id, v) in &values {
                if let Some(p) = quant {
                    p.validate(v.len())?;
                }
                check(unique.insert(*id) || allow_repeats, "duplicate id")?;
            }
        } else if let Some(p) = quant {
            p.validate(first.len())?;
        }
        let repeated = caller.is_some() && unique.len() != values.len();
        let mut replaced = if replay {
            removal::Batch::new(true)
        } else {
            self.net8_vectors.incomplete = true;
            let batch = removal::Batch::replacements(
                &*self.read(table)?,
                values.iter().map(|v| v.0),
                clr,
                self.net8_vectors.drafts.get(table),
            )?;
            self.net8_vectors.incomplete = clr && caller.is_none();
            batch
        };
        let settings = self.vector_settings.get(table).copied().unwrap_or_default();
        let mut mse = Vec::new();
        if let Some(p) = quant.filter(|p| {
            p.mode == TurboQuantMode::Mse && (caller.is_some() || values.len() > build::BATCH)
        }) {
            let previous = if caller.is_some() {
                values.len()
            } else {
                (values.len() - 1) / build::BATCH * build::BATCH
            };
            mse.reserve_exact(previous);
            // CLR FlushAddItems visits every occurrence, but fetches the
            // last array for that external ID each time. MSE reconstructs
            // in place, so the next visit quantizes the previous result.
            if repeated {
                let last: std::collections::HashMap<_, _> = values
                    .iter()
                    .enumerate()
                    .map(|(i, (id, _))| (*id, i))
                    .collect();
                let mut buffers: Vec<Vec<f32>> = values
                    .iter()
                    .map(|(_, v)| v.iter().map(|x| x.as_f64() as f32).collect())
                    .collect();
                for (i, (id, _)) in values.iter().enumerate() {
                    let target = last[id];
                    let plan = self.quantizer.get(p, buffers[target].len())?;
                    let (bytes, restored) = plan.encode_mse_for_build(&buffers[target], true)?;
                    buffers[target] = restored;
                    mse.push((
                        bytes,
                        buffers[i].iter().map(|&x| T::from_f64(x as f64)).collect(),
                    ));
                }
            } else {
                for (_, v) in &values[..previous] {
                    let plan = self.quantizer.get(p, v.len())?;
                    let (bytes, restored) = plan.encode_mse_for_build(
                        &v.iter().map(|x| x.as_f64() as f32).collect::<Vec<_>>(),
                        clr,
                    )?;
                    mse.push((
                        bytes,
                        restored
                            .into_iter()
                            .map(|x| T::from_f64(x as f64))
                            .collect::<Vec<T>>(),
                    ));
                }
            }
        }
        // Only historical replay exposes partially normalized inputs.
        let mut visited = Vec::new();
        if let Some(write_back) = caller.as_mut() {
            if self.vector_loaders.contains_key(table) {
                for (i, (_, v)) in values.iter().enumerate() {
                    write_back(i, v);
                }
            } else {
                visited.resize_with(values.len(), std::sync::atomic::AtomicBool::default);
            }
        }
        let premarked = replay && self.replay_inline_batches::<T>(table);
        let mode = build::Mode {
            clr,
            historical: caller.is_some(),
            repeated,
            replay_failure: premarked,
            restart_bucket: self
                .net8_vectors
                .replay::<T>(table)
                .and_then(net8::Replay::missing_entry)
                .filter(|_| premarked)
                .map(|(number, _)| number),
            trailing_null,
            visited: &visited,
        };
        let outputs = self.build_buckets(table, &mut values, settings, &mse, mode);
        let interruption = outputs.as_ref().ok().and_then(|jobs| {
            jobs.iter()
                .find_map(|out| out.interrupted.as_ref().map(|stop| (out, stop)))
        });
        if let Some(write_back) = caller.as_mut()
            && (mse.is_empty() || outputs.is_err() || interruption.is_some())
        {
            for (i, seen) in visited.iter_mut().enumerate() {
                if *seen.get_mut() {
                    write_back(i, &values[i].1);
                }
            }
        }
        if let Some((output, stop)) = interruption {
            self.net8_vectors
                .replay_mut::<T>(table)
                .remember_interruption(output, stop, &values);
            self.vector_rng.entry(table.to_owned()).or_default().insert(
                output.job.meta.number,
                (output.job.random.clone(), output.job.selection),
            );
            self.note_insert_net8::<T>(table, output.job.meta.count - stop.original, 0);
            return Err(stop.error.into());
        }
        let mut outputs = outputs?;
        self.net8_vectors.incomplete = !replay;
        let deferred = clr && caller.is_none() && !replay;
        if !replay && replaced.count > 0 {
            replaced.merge_insertions(&mut outputs)?;
            if !deferred {
                replaced.apply(&mut *self.write(table)?)?;
            }
        }
        if deferred {
            let view = self.read(table)?;
            let draft = self
                .net8_vectors
                .drafts
                .entry(table.to_owned())
                .or_default();
            replaced.stage_draft(&view, draft)?;
            for output in &mut outputs {
                let b = output.job.meta;
                draft.buckets.insert(b.number, b);
                for (id, packed) in std::mem::take(&mut output.updates) {
                    draft.nodes.insert((b.number, id), packed);
                }
            }
        } else {
            for output in &outputs {
                let b = &output.job.meta;
                for (id, packed) in &output.updates {
                    self.insert(table, key2(b.number, *id)?, packed.as_slice())?;
                }
                if replaced.count == 0 || !replaced.includes_bucket(b.number) {
                    self.insert(table, to_index(3, &[&b.number])?, b.pack())?;
                }
            }
        }
        if replay && !premarked {
            replaced = self.remove_vectors(table, unique, removal::Batch::new(true))?;
        }
        if replay {
            self.flush_interrupted_items::<T>(table, quant)?;
            let view = self.read(table)?;
            self.net8_vectors.replay_mut::<T>(table).remember_insert(
                &view,
                &outputs,
                &replaced,
                &values,
                &mse,
                self.vector_loaders.contains_key(table),
            )?;
        }
        let replacement_count = replaced.count;
        let previous_ids = replaced.replaced.take().unwrap_or_default();
        drop(replaced);
        for output in outputs {
            let build::Job {
                meta,
                inputs,
                random,
                selection,
            } = output.job;
            let number = meta.number;
            let first = meta.count - inputs.len();
            if clr {
                let entries = self.net8_vectors.entries_mut::<T>(table);
                entries.completed(number);
                if meta.entry >= first {
                    entries.attached(number);
                }
            }
            for (row, input) in (first..).zip(inputs) {
                let (id, vector) = &values[input];
                let address = || -> Result<Vec<u8>> {
                    let mut addr = number.encode()?;
                    addr.extend((row as i32).encode()?);
                    Ok(addr)
                };
                if !deferred {
                    self.insert(table, to_index(4, &[id])?, address()?)?;
                }
                if let Some(p) = quant {
                    let data = if let Some((bytes, _)) = mse.get_mut(input) {
                        std::mem::take(bytes)
                    } else {
                        let input: Vec<f32> = vector.iter().map(|x| x.as_f64() as f32).collect();
                        let bytes = self.quantizer.get(p, input.len())?.encode(&input, clr)?;
                        if clr && caller.is_none() && p.mode == TurboQuantMode::InnerProduct {
                            self.net8_vectors
                                .pending_coordinates_mut::<T>(table)
                                .insert(*id, input);
                        }
                        bytes
                    };
                    self.insert(table, to_index(p.prefix(), &[id])?, data)?;
                } else if !self.vector_loaders.contains_key(table) {
                    self.insert(table, to_index(5, &[id])?, gzip_fastest(&T::pack(vector)))?;
                }
                if deferred {
                    self.insert(table, to_index(4, &[id])?, address()?)?;
                }
            }
            self.vector_rng
                .entry(table.to_owned())
                .or_default()
                .insert(number, (random, selection));
        }
        // Keep old coordinates available while building the graph. Only a
        // replacement owns the other payload keys and can retire them.
        if !previous_ids.is_empty() {
            let keep = if self.vector_loaders.contains_key(table) {
                0
            } else {
                quant.map_or(5, TurboQuantParams::prefix)
            };
            let last = if std::mem::size_of::<T>() == 4 { 7 } else { 5 };
            for id in previous_ids {
                for prefix in 5..=last {
                    if prefix != keep {
                        self.remove_key(table, to_index(prefix, &[&id])?)?;
                    }
                }
            }
        }
        // In historical replay MSE reconstructs into the input array itself.
        if let Some(write_back) = caller {
            for (index, (_, restored)) in mse.into_iter().enumerate() {
                write_back(index, &restored);
            }
        }
        self.net8_vectors.incomplete = false;
        Ok(replacement_count)
    }
    fn flush_interrupted_items<T: Component>(
        &mut self,
        table: &str,
        quant: Option<TurboQuantParams>,
    ) -> Result<()> {
        let pending = self.net8_vectors.replay_mut::<T>(table).take_unflushed();
        for (id, (bucket, index)) in pending {
            let mut addr = bucket.encode()?;
            addr.extend((index as i32).encode()?);
            let bytes = self
                .net8_vectors
                .replay::<T>(table)
                .and_then(|r| r.coordinates(id))
                .ok_or_else(missing)?;
            let (prefix, payload) = if let Some(p) = quant {
                let point = f32::unpack(bytes)?;
                (
                    p.prefix(),
                    self.quantizer.get(p, point.len())?.encode(&point, true)?,
                )
            } else {
                (5, gzip_fastest(bytes))
            };
            self.insert(table, to_index(prefix, &[&id])?, payload)?;
            self.insert(table, to_index(4, &[&id])?, addr)?;
        }
        Ok(())
    }

    pub fn vectors_get_by_external_id<T: Component>(
        &self,
        table: &str,
        ids: &[i64],
        ignore_deleted: bool,
    ) -> Result<Vec<(i64, Vec<T>)>> {
        self.vectors_get_by_external_id_nullable(table, ids, ignore_deleted)?
            .map(|r| r.and_then(required))
            .collect()
    }
    /// Iterate in request order, retaining duplicates. The graph and address
    /// index use one snapshot. The external loader runs on demand.
    pub fn vectors_get_by_external_id_nullable<'s, T: Component + 's>(
        &'s self,
        table: &str,
        ids: &'s [i64],
        ignore_deleted: bool,
    ) -> Result<impl Iterator<Item = Result<VectorEntry<T>>> + 's> {
        self.vector_ids(table, ids, ignore_deleted, false)
    }
    fn vector_ids<'s, T: Component + 's>(
        &'s self,
        table: &str,
        ids: &'s [i64],
        ignore_deleted: bool,
        clr: bool,
    ) -> Result<impl Iterator<Item = Result<VectorEntry<T>>> + 's> {
        self.net8_vectors.ensure_usable()?;
        let mut last_bucket = None;
        let view = self.read(table)?;
        let source = self.source::<T>(table, clr);
        Ok(ids.iter().filter_map(move |&id| {
            let mut run = || {
                let Some(record) = view.lookup(&to_index(4, &[&id])?)? else {
                    return Ok(None);
                };
                let addr = view
                    .payload(record)?
                    .ok_or_else(|| invalid("null vector address"))?;
                source.resolve(&view, id, &addr, ignore_deleted, &mut last_bucket)
            };
            run().transpose()
        }))
    }
    pub fn vectors_get_all<'s, T: Component + 's>(
        &'s self,
        table: &'s str,
        ignore_deleted: bool,
    ) -> Result<impl Iterator<Item = Result<(i64, Vec<T>)>> + 's> {
        Ok(self
            .vectors_get_all_nullable(table, ignore_deleted)?
            .map(|r| r.and_then(required)))
    }
    /// Enumerate external IDs in signed order. Return None for a missing
    /// f32 payload or a loader returning None. Invalid links remain errors.
    pub fn vectors_get_all_nullable<'s, T: Component + 's>(
        &'s self,
        table: &str,
        ignore_deleted: bool,
    ) -> Result<impl Iterator<Item = Result<VectorEntry<T>>> + 's> {
        self.vector_rows(table, ignore_deleted, false)
    }
    fn vector_rows<'s, T: Component + 's>(
        &'s self,
        table: &str,
        ignore_deleted: bool,
        clr: bool,
    ) -> Result<impl Iterator<Item = Result<VectorEntry<T>>> + 's> {
        self.net8_vectors.ensure_usable()?;
        let mut last_bucket = None;
        let view = self.read(table)?;
        let source = self.source::<T>(table, clr);
        let rows = crate::Rows::<Vec<u8>, Vec<u8>>::new(
            view.clone(),
            Scan::default().prefix(4u8)?.pin_snapshot(),
        );
        Ok(rows.filter_map(move |row| {
            let run = || {
                let row = row?;
                check(row.key.len() == 9, "invalid vector key")?;
                let id = i64::decode(&row.key[1..])?;
                let addr = row
                    .value_bytes()?
                    .ok_or_else(|| invalid("null vector address"))?;
                source.resolve(&view, id, addr, ignore_deleted, &mut last_bucket)
            };
            run().transpose()
        }))
    }
    pub fn vectors_search_similar<T: Component>(
        &self,
        table: &str,
        query: &[T],
        k: usize,
        ignore_deleted: bool,
    ) -> Result<Vec<(i64, T)>> {
        self.search_normalized(table, &normalize(query)?, k, ignore_deleted, None)
    }
    fn search_normalized<T: Component>(
        &self,
        table: &str,
        query: &[T],
        k: usize,
        ignore_deleted: bool,
        clr_entries: Option<&net8::DetachedEntries>,
    ) -> Result<Vec<(i64, T)>> {
        self.net8_vectors.ensure_usable()?;
        let k = k.max(1);
        let view = self.read(table)?;
        let mut reads = self.vector_reads.borrow_mut();
        let mut result = Vec::new();
        let mut traversal = Traversal::default();
        let clr = clr_entries.is_some();
        let clr_entries = clr_entries.filter(|_| self.net8_vectors.replay::<T>(table).is_some());
        let buckets = self.graph_buckets(table, &view, clr)?;
        for b in buckets {
            let mut start = b.entry;
            let mut original_entry = true;
            let mut cache = std::collections::HashMap::new();
            let external = self.source::<T>(table, clr);
            let levels = reads
                .load(&view, b.number, start, external, clr)?
                .node
                .links
                .len();
            for level in (0..levels).rev() {
                let filter = (level == 0 && b.deleted != 0 && clr_entries.is_none()).then_some(
                    |i: usize, node: &Node| -> Result<bool> {
                        if !node.deleted {
                            return Ok(true);
                        }
                        if ignore_deleted {
                            return Ok(false);
                        }
                        // A replaced ID can have many tombstones. Only its
                        // current physical node may appear in the results.
                        let Some(addr) = view.get(&to_index(4, &[&node.id])?)? else {
                            return Ok(false);
                        };
                        Ok(addr.len() == 8
                            && i32::decode(&addr[..4])? == b.number
                            && i32::decode(&addr[4..])? == i as i32)
                    },
                );
                let visit = traversal.layer_filtered(
                    start,
                    level,
                    if level == 0 { k } else { 1 },
                    |id| {
                        check(id < b.count, "invalid adjacency")?;
                        let pair = match cache.entry(id) {
                            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                            std::collections::hash_map::Entry::Vacant(e) => {
                                let CachedNode { mut node, data } =
                                    reads.load(&view, b.number, id, external, clr)?;
                                if original_entry
                                    && id == b.entry
                                    && let Some(bytes) =
                                        external.replay.and_then(|r| r.entry(b.number, id))
                                {
                                    node = Arc::new(Node::unpack(bytes, id)?.0);
                                }
                                let cost = if let Some(d) =
                                    clr_entries.and_then(|c| c.previous(b.number, id))
                                {
                                    d
                                } else {
                                    let values = match data {
                                        Some(bytes) => T::unpack(&bytes)?,
                                        None => external.get::<T>(&view, node.id)?,
                                    };
                                    if clr_entries.is_some() {
                                        net8::query_distance(&values, query)?
                                    } else {
                                        if values.len() != query.len() {
                                            return Err(crate::utils::FieldError::Argument.into());
                                        }
                                        distance(query, &values, false)?
                                    }
                                };
                                e.insert((cost, node))
                            }
                        };
                        Ok((pair.0, pair.1.clone()))
                    },
                    filter,
                );
                if let Err(error) = visit {
                    if let Some(entries) = clr_entries
                        && !cache.is_empty()
                    {
                        entries.interrupted(b.number, cache.iter().map(|(&id, (d, _))| (id, *d)));
                    }
                    return Err(error);
                }
                if level == 0 {
                    break;
                }
                start = traversal.nearest();
                if start != b.entry {
                    original_entry = false;
                }
            }
            if let Some(entries) = clr_entries {
                entries.completed(b.number);
            }
            for &Candidate(d, i) in traversal.results() {
                let node = &cache[&i].1;
                if !ignore_deleted
                    || !(node.deleted
                        || external
                            .removals
                            .is_some_and(|s| s.marked(b.number, i, node.id)))
                    || (i == b.entry
                        && original_entry
                        && clr_entries.is_some_and(|d| d.active(b.number, i)))
                {
                    result.push((node.id, d));
                }
            }
        }
        rank_hits(&mut result);
        result.truncate(k);
        Ok(result
            .into_iter()
            .map(|(id, d)| (id, T::from_f64(d)))
            .collect())
    }
}
