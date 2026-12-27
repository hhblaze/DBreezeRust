//! CLR vector table options and first-use binding for a transaction.
use super::{
    Component, Loader, NeighbourSelection, ReadCache, Transaction, TurboQuantMode,
    TurboQuantParams, VectorEntry, VectorTableParameters,
};
use crate::{Result, check, invalid, liana_trie::Table};
use std::sync::Arc;
use std::{any::TypeId, cell::Cell, collections::BTreeMap, rc::Rc};

mod replay;
pub(super) use replay::Replay;

/// Signed CLR fields, including values outside the named enum range.
/// IsEnabled in DBreeze checks neither the enum range nor the codebook width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net8TurboQuantParams {
    pub mode: i32,
    pub bit_width: i32,
    pub random_seed: i32,
}
impl Default for Net8TurboQuantParams {
    fn default() -> Self {
        TurboQuantParams::default().into()
    }
}
impl From<TurboQuantParams> for Net8TurboQuantParams {
    fn from(p: TurboQuantParams) -> Self {
        Self {
            mode: p.mode as i32,
            bit_width: p.bit_width.into(),
            random_seed: p.random_seed,
        }
    }
}
impl Net8TurboQuantParams {
    pub fn is_enabled(&self) -> bool {
        self.mode != 0 && self.bit_width > 0
    }
    fn checked(self) -> Result<TurboQuantParams> {
        if !self.is_enabled() {
            return Ok(TurboQuantParams {
                random_seed: self.random_seed,
                ..Default::default()
            });
        }
        let mode = match self.mode {
            1 => TurboQuantMode::Mse,
            2 => TurboQuantMode::InnerProduct,
            _ => return Err(crate::utils::FieldError::ArgumentOutOfRange.into()),
        };
        if self.bit_width > 8 && !(mode == TurboQuantMode::InnerProduct && self.bit_width == 9) {
            return Err(crate::utils::FieldError::ArgumentOutOfRange.into());
        }
        let bit_width = self.bit_width as u8;
        Ok(TurboQuantParams {
            mode,
            bit_width,
            random_seed: self.random_seed,
        })
    }
}
/// Reference to a transaction-local external coordinate source.
pub type Net8VectorLoader<T> = Rc<dyn Fn(i64) -> Result<Option<Vec<T>>>>;

/// GetItem is captured on first use. If quantization is initially enabled for
/// f32, the graph keeps the same configuration object across later calls.
#[derive(Clone)]
pub struct Net8VectorTableParameters<T> {
    pub get_item: Option<Net8VectorLoader<T>>,
    pub quantity_of_logical_processors_to_compute: i32,
    pub bucket_size: i32,
    pub neighbour_selection: i32,
    pub turbo_quant: Option<Rc<Cell<Net8TurboQuantParams>>>,
}
impl<T> Default for Net8VectorTableParameters<T> {
    fn default() -> Self {
        Self {
            get_item: None,
            quantity_of_logical_processors_to_compute: 0,
            bucket_size: 100_000,
            neighbour_selection: 0,
            turbo_quant: Some(Rc::default()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Bindings {
    pub(super) incomplete: bool,
    has_replay: bool,
    pub(super) drafts: BTreeMap<String, super::draft::GraphDraft>,
    tables: BTreeMap<String, [Option<Binding>; 2]>,
}
// Graph.Flush clears NodeCache, but the Composer keeps its reference
// to the entry point. A later delete can modify a different instance.
// Only the explicit CLR search uses this historical deletion flag.
#[derive(Default)]
pub(super) struct DetachedEntries {
    flushed: bool,
    new: std::collections::BTreeSet<i32>,
    stale: BTreeMap<i32, usize>,
    // The CLR gives every search destination ID -1. If Graph.KNearest
    // throws, its successful comparisons survive until a successful
    // search or insertion in that bucket. Store costs only on failure.
    failed: std::cell::RefCell<BTreeMap<i32, std::collections::HashMap<usize, f64>>>,
}
impl DetachedEntries {
    pub(super) fn previous(&self, bucket: i32, id: usize) -> Option<f64> {
        self.failed.borrow().get(&bucket)?.get(&id).copied()
    }
    pub(super) fn interrupted(&self, bucket: i32, costs: impl Iterator<Item = (usize, f64)>) {
        self.failed
            .borrow_mut()
            .entry(bucket)
            .or_default()
            .extend(costs);
    }
    pub(super) fn completed(&self, bucket: i32) {
        self.failed.borrow_mut().remove(&bucket);
    }
    pub(super) fn attached(&mut self, bucket: i32) {
        self.stale.remove(&bucket);
        if self.flushed {
            self.new.insert(bucket);
        }
    }
    fn flush(&mut self) {
        self.flushed = true;
        self.new.clear();
    }
    fn removed(&mut self, bucket: i32, id: usize) {
        if self.flushed && !self.new.contains(&bucket) {
            self.stale.insert(bucket, id);
        }
    }
    pub(super) fn active(&self, bucket: i32, id: usize) -> bool {
        self.stale.get(&bucket) == Some(&id)
    }
}
impl Bindings {
    pub(crate) fn ensure_usable(&self) -> Result<()> {
        if self.incomplete {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        Ok(())
    }
    // A prior search or Commit can flush the draft while leaving a live pair.
    // Drop both precisions and their shared directory only for this name.
    pub(super) fn forget_table(&mut self, table: &str) -> bool {
        self.drafts.remove(table);
        self.tables.remove(table).is_some()
    }

    // Plain Rust mutations have no CLR Composer. Load both precisions from
    // the table again if the caller switches back to the compatibility API.
    pub(super) fn invalidate_counts(&mut self, table: &str) {
        if let Some(pair) = self.tables.get_mut(table) {
            for binding in pair.iter_mut().flatten() {
                binding.release_buckets();
                binding.replay = None;
                binding.inserted = false;
            }
        }
    }
    pub(crate) fn flush(&mut self) {
        for binding in self.tables.values_mut().flatten().flatten() {
            binding.flush();
            if let Some(cache) = binding.replay.as_mut() {
                cache.committed();
            }
        }
    }
    pub(crate) fn rollback(&mut self, net8: bool, rng: &mut BTreeMap<String, super::BucketStates>) {
        self.incomplete = false;
        self.drafts.clear();
        // Rollback drops the whole VectorTran, including both parameter sets.
        // Only explicitly requested historical graphs may survive rollback_net8.
        if !net8 || !self.has_replay {
            self.tables.clear();
            self.has_replay = false;
            rng.clear();
            return;
        }
        self.tables.retain(|_, pair| {
            for slot in pair.iter_mut() {
                if let Some(cache) = slot.as_mut().and_then(|b| b.replay.as_mut()) {
                    cache.suspend();
                } else {
                    *slot = None;
                }
            }
            pair.iter().any(Option::is_some)
        });
        rng.retain(|name, _| self.tables.contains_key(name));
        self.has_replay = !self.tables.is_empty();
    }
    // Only the owner holds counts and the corresponding entry snapshot.
    // In historical replay each precision can hold its own copy.
    fn metadata<T: Component>(&self, table: &str) -> &Binding {
        let pair = &self.tables[table];
        let index = usize::from(TypeId::of::<T>() != TypeId::of::<f32>());
        pair[index]
            .as_ref()
            .filter(|b| b.counts.is_some())
            .or_else(|| pair[1 - index].as_ref())
            .expect("bound vector metadata")
    }
    fn binding<T: Component>(&self, table: &str) -> &Binding {
        self.tables[table][usize::from(TypeId::of::<T>() != TypeId::of::<f32>())]
            .as_ref()
            .expect("bound vector table")
    }
    fn binding_mut<T: Component>(&mut self, table: &str) -> &mut Binding {
        self.tables.get_mut(table).expect("bound table")
            [usize::from(TypeId::of::<T>() != TypeId::of::<f32>())]
        .as_mut()
        .expect("bound vector table")
    }
    pub(super) fn entries_mut<T: Component>(&mut self, table: &str) -> &mut DetachedEntries {
        &mut self.binding_mut::<T>(table).entries
    }
    pub(super) fn removals<T: Component>(&self, table: &str) -> &super::removal::State {
        &self.binding::<T>(table).removals
    }
    pub(super) fn pending_coordinates<T: Component>(
        &self,
        table: &str,
    ) -> &BTreeMap<i64, Vec<f32>> {
        &self.binding::<T>(table).pending_coordinates
    }
    pub(super) fn pending_coordinates_mut<T: Component>(
        &mut self,
        table: &str,
    ) -> &mut BTreeMap<i64, Vec<f32>> {
        &mut self.binding_mut::<T>(table).pending_coordinates
    }
}
// Both scalar types use the same signed bucket totals in DBreeze 1.145.
#[derive(Clone, Copy, Default)]
struct GraphCounts {
    total: i64,
    deleted: i64,
}
struct Binding {
    replay: Option<Box<Replay>>,
    inserted: bool,
    removals: super::removal::State,
    // Pin one graph version instead of copying each bucket's entry node.
    entry_snapshot: Option<Arc<Table>>,
    changed: std::collections::BTreeSet<i32>,
    counts: Option<GraphCounts>,
    dimension: Option<usize>,
    // InnerProduct keeps normalized inputs until Composer.Flush. MSE
    // reconstructs immediately, so its stored payload already suffices.
    pending_coordinates: BTreeMap<i64, Vec<f32>>,
    // Only historical replay needs the totals before an unflushed insert.
    before_insert: Option<GraphCounts>,
    entries: DetachedEntries,
    settings: VectorTableParameters,
    codec_configured: bool,
    loader: Option<Loader>,
    quant: Option<Rc<Cell<Net8TurboQuantParams>>>,
}
impl Binding {
    fn release_buckets(&mut self) {
        self.removals = Default::default();
        self.changed.clear();
        self.entry_snapshot = None;
        self.counts = None;
        self.dimension = None;
        self.before_insert = None;
        self.entries = Default::default();
        self.pending_coordinates.clear();
    }
    fn flush(&mut self) {
        if let Some(cache) = self.replay.as_mut() {
            cache.flush_nodes();
        }
        self.before_insert = None;
        self.entries.flush();
        self.pending_coordinates.clear();
        self.entry_snapshot = None;
    }
    fn new<T: Component>(p: Option<&Net8VectorTableParameters<T>>, single: bool) -> Result<Self> {
        let Some(p) = p else {
            return Ok(Self {
                replay: None,
                inserted: false,
                removals: Default::default(),
                changed: Default::default(),
                entry_snapshot: None,
                counts: None,
                dimension: None,
                pending_coordinates: BTreeMap::new(),
                before_insert: None,
                entries: Default::default(),
                settings: Default::default(),
                loader: None,
                quant: None,
                codec_configured: false,
            });
        };
        let codec_configured = single && p.get_item.is_none();
        let mut settings = VectorTableParameters {
            quantity_of_logical_processors_to_compute: p
                .quantity_of_logical_processors_to_compute
                .max(0) as usize,
            // Metadata access can bind a nonpositive size. Keep it unusable
            // for insertion even if a later call supplies different options.
            bucket_size: p.bucket_size.max(0) as usize,
            neighbour_selection: if p.neighbour_selection == 1 {
                NeighbourSelection::Heuristic
            } else {
                NeighbourSelection::Simple
            },
            ..Default::default()
        };
        let quant = if codec_configured {
            let q = p
                .turbo_quant
                .as_ref()
                .ok_or(crate::utils::FieldError::ArgumentNull)?;
            if q.get().is_enabled() {
                Some(q.clone())
            } else {
                // Inactive settings still carry the seed for reading old rows.
                settings.turbo_quant.random_seed = q.get().random_seed;
                None
            }
        } else {
            None
        };
        let loader = p
            .get_item
            .as_ref()
            .map(|callback| Loader(Rc::new(callback.clone())));
        Ok(Self {
            replay: None,
            inserted: false,
            removals: Default::default(),
            changed: Default::default(),
            entry_snapshot: None,
            counts: None,
            dimension: None,
            pending_coordinates: BTreeMap::new(),
            before_insert: None,
            entries: Default::default(),
            settings,
            quant,
            codec_configured,
            loader,
        })
    }
    fn parameters(&self, access: Access) -> Result<VectorTableParameters> {
        let mut settings = self.settings;
        if access == Access::Write && settings.bucket_size == 0 {
            return Err(crate::utils::FieldError::ArgumentOutOfRange.into());
        }
        if let Some(q) = &self.quant {
            settings.turbo_quant = q.get().checked()?;
        }
        Ok(settings)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Metadata,
    Read,
    Write,
}

// Node.From passes the stored point first. DBreeze.Net8 uses its length
// for DotProduct, after normalizing the entire query. Match the reference
// x64 Vector<T> width even when reading the database on another target.
pub(super) fn query_distance<T: Component>(point: &[T], query: &[T]) -> Result<f64> {
    use crate::utils::FieldError;
    let Some(prefix) = query.get(..point.len()) else {
        let width = 32 / std::mem::size_of::<T>();
        let packed = point.len() - point.len() % width;
        // A short Vector<T> constructor and a missing scalar at the end
        // of the dot product throw different CLR exceptions.
        return Err(if query.len() < packed {
            FieldError::ArgumentOutOfRange
        } else {
            FieldError::IndexOutOfRange
        }
        .into());
    };
    let d = T::from_f64(1.0 - T::dot(point, prefix)).as_f64();
    if d.is_finite() {
        return Ok(d);
    }
    // The CLR can persist NaNs after normalizing a non-finite point.
    // Preserve the stored payload even on hosts that canonicalize NaNs
    // during the dot product. Ordinary searches still check finiteness.
    if let Some(value) = point.iter().find(|x| x.as_f64().is_nan()) {
        return Ok(value.as_f64());
    }
    // An overflowing distance on finite inputs still fails the Rust read.
    if let Some(q) = prefix.iter().find(|q| q.as_f64().is_nan()) {
        check(
            point.iter().all(|x| x.as_f64().is_finite()),
            "non-finite distance",
        )?;
        return Ok(q.as_f64());
    }
    Err(super::invalid("non-finite distance"))
}

fn normalize_ieee<T: Component>(query: &mut [T]) {
    let norm = T::magnitude(query);
    if norm.is_finite() {
        super::scale_to_unit(query, norm);
    } else if norm.is_nan() {
        // The reference only skips division for magnitude < 1e-10.
        // With a NaN norm even the finite coordinates become NaNs.
        query.fill(T::from_f64(norm));
    } else {
        // Match x64 infinity / infinity on ARM too. A finite coordinate
        // divided by infinity retains its sign, including after overflow.
        for component in query {
            let x = component.as_f64();
            *component = T::from_f64(if x.is_infinite() {
                f64::from_bits(0xfff8_0000_0000_0000)
            } else {
                0.0_f64.copysign(x)
            });
        }
    }
}

impl Transaction<'_> {
    /// Activate the first settings for this (table, scalar type) until rollback or Drop.
    /// Each *_net8 operation calls this before accessing the graph. Plain
    /// methods continue using the most recently activated settings.
    pub fn bind_vector_table_net8<T: Component>(
        &mut self,
        table: &str,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        self.bind_vector_graph(table, p, Access::Write)
    }

    fn bind_vector_graph<T: Component>(
        &mut self,
        table: &str,
        p: Option<&Net8VectorTableParameters<T>>,
        access: Access,
    ) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.net8_vectors.ensure_usable()?;
        let single = TypeId::of::<T>() == TypeId::of::<f32>();
        check(
            single || TypeId::of::<T>() == TypeId::of::<f64>(),
            "unsupported vector component",
        )?;
        let index = usize::from(!single);
        let pair = self.net8_vectors.tables.get(table);
        let existing = pair.and_then(|graphs| graphs[index].as_ref());
        if access == Access::Write && existing.is_none() && p.is_some_and(|p| p.bucket_size <= 0) {
            return Err(crate::utils::FieldError::ArgumentOutOfRange.into());
        }
        if existing.is_none_or(|b| b.counts.is_none()) {
            let other = pair.and_then(|graphs| graphs[1 - index].as_ref());
            let owner = other.filter(|b| {
                b.counts.is_some()
                    && b.replay.is_none()
                    && existing.is_none_or(|current| current.replay.is_none())
            });
            let new = existing
                .is_none()
                .then(|| Binding::new(p, single))
                .transpose()?;
            if access != Access::Metadata {
                existing
                    .or(new.as_ref())
                    .expect("binding")
                    .parameters(access)?;
            }
            if let Some(owner) = owner
                && (access == Access::Metadata || owner.inserted)
            {
                if let Some(new) = new {
                    self.net8_vectors.tables.get_mut(table).unwrap()[index] = Some(new);
                }
                return if access == Access::Metadata {
                    Ok(())
                } else {
                    Err(crate::utils::FieldError::InvalidOperation.into())
                };
            }
            let counts = if let Some(previous) = other.and_then(|graph| graph.before_insert) {
                previous
            } else {
                let source = self.read(table)?;
                let (mut total, mut deleted) = (0u64, 0u64);
                for row in Self::decode_bucket_rows(&source, super::Bucket::unpack_net8_counts)? {
                    let bucket = row?;
                    // Loading the CLR composer resolves every entry point
                    // before Count can return. No coordinate data is needed.
                    let key = super::key2(bucket.number, bucket.entry)?;
                    let record = source
                        .lookup(&key)?
                        .ok_or_else(|| invalid("missing HNSW entry"))?;
                    let bytes = source
                        .payload(record)?
                        .ok_or_else(|| invalid("null HNSW entry"))?;
                    super::Node::decode::<false>(&bytes, bucket.entry)?;
                    total += bucket.count as u64;
                    deleted += bucket.deleted as u64;
                }
                // Both the bucket IDs and their individual counts fit in
                // signed 32 bits, so the sums fit in i64.
                GraphCounts {
                    total: total as i64,
                    deleted: deleted as i64,
                }
            };
            // Publish the switch only after every bucket and entry loaded.
            let pair = if let Some(new) = new {
                let pair = self
                    .net8_vectors
                    .tables
                    .entry(table.to_owned())
                    .or_default();
                pair[index] = Some(new);
                pair
            } else {
                self.net8_vectors.tables.get_mut(table).unwrap()
            };
            let current = pair[index].as_mut().expect("bound parameters");
            current.counts = Some(counts);
            if current.replay.is_none()
                && let Some(other) = pair[1 - index].as_mut()
                && other.replay.is_none()
            {
                other.release_buckets();
            }
        }
        let binding = self.net8_vectors.binding::<T>(table);
        // Count and RemoveItems use the bucket directory and node flags.
        // Neither needs a quantizer or an insertion bucket. Never install
        // unsupported settings into the native coordinate API.
        let mut params = match binding.parameters(access) {
            Ok(params) => params,
            Err(_) if access == Access::Metadata => return Ok(()),
            Err(error) => return Err(error),
        };
        if params.bucket_size == 0 {
            // Activate the reader's loader and quantizer, preserving the
            // native writer's valid size. The CLR binding keeps its own
            // original size and must still reject a subsequent insertion.
            params.bucket_size = self
                .vector_settings
                .get(table)
                .copied()
                .unwrap_or_default()
                .bucket_size;
        }
        let unchanged = match (self.vector_loaders.get(table), binding.loader.as_ref()) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a.0, &b.0),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            if let Some(loader) = binding.loader.clone() {
                self.vector_loaders.insert(table.to_owned(), loader);
            } else {
                self.vector_loaders.remove(table);
            }
        }
        let quant = binding.codec_configured.then_some(params.turbo_quant);
        if !unchanged || self.quantization.get(table) != quant.as_ref() {
            *self.vector_reads.get_mut() = ReadCache::default();
            if let Some(quant) = quant {
                self.quantization.insert(table.to_owned(), quant);
            } else {
                self.quantization.remove(table);
            }
        }
        if self.vector_settings.get(table) != Some(&params) {
            self.vector_settings.insert(table.to_owned(), params);
        }
        Ok(())
    }

    /// Count through the shared bucket owner of both precisions. Rollback
    /// releases the graph and its options unless historical replay was enabled.
    pub fn vectors_count_net8<T: Component>(
        &mut self,
        table: &str,
        p: Option<&Net8VectorTableParameters<T>>,
        only_deleted: bool,
    ) -> Result<i64> {
        self.bind_vector_graph(table, p, Access::Metadata)?;
        let owner = self.net8_vectors.metadata::<T>(table);
        owner.removals.check_reader()?;
        let counts = owner.counts.expect("bound graph");
        Ok(if only_deleted {
            counts.deleted
        } else {
            counts.total - counts.deleted
        })
    }
    pub fn vectors_get_all_net8<'s, T: Component>(
        &'s mut self,
        table: &str,
        p: Option<&Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> Result<impl Iterator<Item = Result<VectorEntry<T>>> + 's> {
        self.bind_vector_graph(table, p, Access::Read)?;
        self.vector_rows(table, ignore_deleted, true)
    }
    pub fn vectors_get_by_external_id_net8<'s, T: Component>(
        &'s mut self,
        table: &str,
        ids: &'s [i64],
        p: Option<&Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> Result<impl Iterator<Item = Result<VectorEntry<T>>> + 's> {
        self.bind_vector_graph(table, p, Access::Read)?;
        self.vector_ids(table, ids, ignore_deleted, true)
    }
    pub(crate) fn flush_net8_graphs(&mut self) -> Result<()> {
        // VectorTran.BeforeComit flushes float composers before doubles.
        for precision in 0..2 {
            let tables: Vec<_> = self
                .net8_vectors
                .tables
                .iter()
                .filter(|(name, pair)| {
                    pair[precision].as_ref().is_some_and(|b| {
                        !b.removals.pending.is_empty()
                            || (b.inserted && self.net8_vectors.drafts.contains_key(*name))
                    })
                })
                .map(|(name, _)| name.clone())
                .collect();
            for name in tables {
                self.flush_graph_draft(&name)?;
                if self.net8_vectors.tables[&name][precision]
                    .as_ref()
                    .is_none_or(|b| b.removals.pending.is_empty())
                {
                    continue;
                }
                if precision == 0 {
                    self.apply_net8_removals::<f32>(&name, &[])?;
                } else {
                    self.apply_net8_removals::<f64>(&name, &[])?;
                }
            }
        }
        Ok(())
    }

    /// Mark nodes using the common bucket owner. If a mutation fails, roll
    /// back the transaction before another vector operation or commit.
    pub fn vectors_remove_net8<T: Component>(
        &mut self,
        table: &str,
        ids: Option<&[i64]>,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        self.bind_vector_graph(table, p, Access::Metadata)?;
        let ids = ids.unwrap_or_default();
        if self.net8_vectors.binding::<T>(table).counts.is_some() {
            self.remove_owned_net8::<T>(table, ids)
        } else if TypeId::of::<T>() == TypeId::of::<f32>() {
            self.remove_owned_net8::<f64>(table, ids)
        } else {
            self.remove_owned_net8::<f32>(table, ids)
        }
    }

    fn remove_owned_net8<T: Component>(&mut self, table: &str, ids: &[i64]) -> Result<()> {
        if self.net8_vectors.replay::<T>(table).is_some() {
            self.stage_retained_graph::<T>(table)?;
            self.apply_net8_removals::<T>(table, ids)?;
        } else if self.net8_vectors.drafts.contains_key(table)
            || (!ids.is_empty() && !self.read(table)?.is_absent())
        {
            self.net8_vectors.incomplete = true;
            let count = if self.net8_vectors.drafts.contains_key(table) {
                let view = self.read(table)?;
                let draft = self.net8_vectors.drafts.get_mut(table).unwrap();
                let count = super::removal::Batch::stage_removals(&view, draft, ids)?;
                self.flush_graph_draft(table)?;
                count
            } else {
                self.remove_vectors(table, ids.iter().copied(), super::removal::Batch::new(true))?
                    .count
            };
            let binding = self.net8_vectors.binding_mut::<T>(table);
            binding.counts.as_mut().expect("bound graph").deleted += count as i64;
            self.net8_vectors.incomplete = false;
        }
        self.net8_vectors.binding_mut::<T>(table).flush();
        Ok(())
    }

    fn apply_net8_removals<T: Component>(
        &mut self,
        table: &str,
        ids: &[i64],
    ) -> Result<super::removal::Batch> {
        // Looking up unknown IDs must not register an absent user table.
        // Retained node edits still need to reach their normal flush path.
        let binding = self.net8_vectors.binding::<T>(table);
        if !ids.is_empty()
            && binding.removals.pending.is_empty()
            && binding.changed.is_empty()
            && binding.counts.is_some_and(|c| c.total == 0)
            && self.read(table)?.is_absent()
        {
            return Ok(Default::default());
        }
        let mut batch = if self.net8_vectors.replay::<T>(table).is_some() {
            super::removal::Batch::replay()
        } else {
            super::removal::Batch::new(true)
        };
        use crate::utils::FieldError;
        let mut interrupted = None;
        let binding = self.net8_vectors.binding_mut::<T>(table);
        let previous = binding.removals.pending.len();
        if previous != 0 || !ids.is_empty() || !binding.changed.is_empty() {
            let pending = std::mem::take(&mut binding.removals.pending);
            let recursion = binding.removals.recursion;
            let changed = std::mem::take(&mut binding.changed);
            let snapshot = binding.entry_snapshot.clone();
            let result = (|| -> Result<()> {
                let mut t = self.write(table)?;
                batch.restore(&t, &pending)?;
                for &id in ids {
                    interrupted = Some(match batch.stage(&t, id, snapshot.as_ref(), recursion) {
                        Ok(true) => continue,
                        Ok(false) => FieldError::NullReference,
                        Err(error) => match FieldError::from_io(&error) {
                            Some(
                                field @ (FieldError::ArgumentOutOfRange
                                | FieldError::IndexOutOfRange
                                | FieldError::NullReference),
                            ) => field,
                            _ => return Err(error),
                        },
                    });
                    return Ok(());
                }
                batch.refresh(&t, &changed)?;
                batch.apply(&mut t)
            })();
            let binding = self.net8_vectors.binding_mut::<T>(table);
            binding.changed = changed;
            if let Err(error) = result {
                binding.removals.pending = pending;
                return Err(error);
            }
        }
        let binding = self.net8_vectors.binding_mut::<T>(table);
        if let Some(counts) = binding.counts.as_mut() {
            counts.deleted += (batch.count - previous) as i64;
        }
        if let Some(cache) = binding.replay.as_mut()
            && interrupted.is_none()
        {
            cache.remember_buckets(&batch);
        }
        batch.record_changes(|b, i| binding.entries.removed(b, i), &mut binding.changed);
        if let Some(error) = interrupted {
            binding.removals.recursion |= error == FieldError::ArgumentOutOfRange;
            binding.removals.pending = batch.pending();
            return Err(error.into());
        }
        Ok(batch)
    }

    // A native writer has no private Composer. Resolve a preceding CLR
    // removal against the old addresses before the writer can replace them.
    pub(super) fn stage_before_native_write(&mut self, table: &str) -> Result<()> {
        self.flush_graph_draft(table)?;
        let Some(pair) = self.net8_vectors.tables.get(table) else {
            return Ok(());
        };
        let [single, double] = pair.each_ref().map(|binding| {
            binding
                .as_ref()
                .is_some_and(|b| !b.removals.pending.is_empty())
        });
        if single {
            self.apply_net8_removals::<f32>(table, &[])?;
        }
        if double {
            self.apply_net8_removals::<f64>(table, &[])?;
        }
        Ok(())
    }
    /// Insert private normalized copies. The last occurrence of each ID
    /// wins across the entire request, including partition boundaries.
    pub fn vectors_insert_net8<T: Component + Sync>(
        &mut self,
        table: &str,
        items: Option<&mut [(i64, Vec<T>)]>,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        if self.net8_vectors.replay::<T>(table).is_some() {
            return self.insert_arrays_net8(table, items, p, false, |v| Some(v.as_mut_slice()));
        }
        self.insert_current_net8(
            table,
            items
                .unwrap_or_default()
                .iter()
                .map(|(id, v)| (*id, Some(v.as_slice()))),
            p,
        )
    }

    /// A null list only binds metadata. A null coordinate array rejects
    /// the request before changing any ID, including an overwritten one.
    pub fn vectors_insert_nullable_net8<T: Component + Sync>(
        &mut self,
        table: &str,
        items: Option<&mut [VectorEntry<T>]>,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        if self.net8_vectors.replay::<T>(table).is_some() {
            return self.insert_arrays_net8(table, items, p, false, Option::as_deref_mut);
        }
        self.insert_current_net8(
            table,
            items
                .unwrap_or_default()
                .iter()
                .map(|(id, v)| (*id, v.as_deref())),
            p,
        )
    }

    fn insert_current_net8<'a, T: Component + Sync>(
        &mut self,
        table: &str,
        items: impl DoubleEndedIterator<Item = (i64, Option<&'a [T]>)> + ExactSizeIterator + Clone,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        if items.len() == 0 {
            return self.bind_vector_graph(table, p, Access::Metadata);
        }
        self.bind_vector_table_net8(table, p)?;
        let values = super::prepare_vectors(items)?;
        let len = values.len();
        let dim = values[0].1.len();
        let expected = if let Some(width) = self.net8_vectors.binding::<T>(table).dimension {
            width
        } else {
            let view = self.read(table)?;
            let mut width = dim;
            for row in Self::decode_bucket_rows(&view, super::Bucket::unpack_net8_counts)? {
                let b = row?;
                if b.count != 0 {
                    let entry = super::vector_node(&view, b.number, b.entry)?;
                    width = self
                        .source::<T>(table, true)
                        .get::<T>(&view, entry.id)?
                        .len();
                    check(width != 0, "missing HNSW entry point coordinates")?;
                    break;
                }
            }
            self.net8_vectors.binding_mut::<T>(table).dimension = Some(width);
            width
        };
        if dim != expected {
            return Err(crate::utils::FieldError::Argument.into());
        }
        self.net8_vectors.incomplete = true;
        let replaced =
            self.insert_vectors(table, values, super::InsertInput::Net8, false, false)?;
        self.note_insert_net8::<T>(table, len, replaced);
        Ok(())
    }

    /// Reproduce historical CLR normalization of inline coordinates with or without
    /// TurboQuant. Overflow, NaN and infinity can persist NaNs that
    /// rank ahead of finite distances and fail ordinary Rust searches.
    /// Use `vectors_insert_nullable_net8` to reject non-finite norms.
    /// External loaders retain their input checks.
    pub fn vectors_insert_ieee_net8<T: Component + Sync>(
        &mut self,
        table: &str,
        items: Option<&mut [VectorEntry<T>]>,
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        self.insert_arrays_net8(table, items, p, true, Option::as_deref_mut)
    }

    /// Alias for vectors_insert_net8. Only explicit historical cache
    /// replay can create several live nodes for one external ID.
    pub fn vectors_insert_repeated_net8<T: Component + Sync>(
        &mut self,
        table: &str,
        items: &mut [(i64, Vec<T>)],
        p: Option<&Net8VectorTableParameters<T>>,
    ) -> Result<()> {
        if self.net8_vectors.replay::<T>(table).is_none() {
            return self.vectors_insert_net8(table, Some(items), p);
        }
        if items.is_empty() {
            return self.bind_vector_graph(table, p, Access::Metadata);
        }
        self.bind_vector_table_net8(table, p)?;
        for batch in items.chunks_mut(super::build::BATCH) {
            self.insert_batch_net8(table, batch, false, true, |v| Some(v.as_mut_slice()))?;
        }
        Ok(())
    }

    fn insert_arrays_net8<T: Component + Sync, A>(
        &mut self,
        table: &str,
        items: Option<&mut [(i64, A)]>,
        p: Option<&Net8VectorTableParameters<T>>,
        ieee: bool,
        coordinates: fn(&mut A) -> Option<&mut [T]>,
    ) -> Result<()> {
        let Some(items) = items.filter(|items| !items.is_empty()) else {
            return self.bind_vector_graph(table, p, Access::Metadata);
        };
        self.bind_vector_table_net8(table, p)?;
        self.flush_graph_draft(table)?;
        // Composer flushes external addresses and coordinates at each
        // batch boundary. A subsequent error does not undo that flush.
        // Keep the all-or-nothing path for ordinary writers.
        if self.replay_inline_batches::<T>(table) {
            for batch in items.chunks_mut(super::build::BATCH) {
                self.insert_batch_net8(table, batch, ieee, false, coordinates)?;
            }
            return Ok(());
        }
        self.insert_batch_net8(table, items, ieee, false, coordinates)
    }

    pub(super) fn replay_inline_batches<T: Component>(&self, table: &str) -> bool {
        self.net8_vectors.replay::<T>(table).is_some()
            && !self.vector_loaders.contains_key(table)
            && self
                .vector_settings
                .get(table)
                .copied()
                .unwrap_or_default()
                .workers()
                == 1
    }

    fn insert_batch_net8<T: Component + Sync, A>(
        &mut self,
        table: &str,
        items: &mut [(i64, A)],
        ieee: bool,
        allow_repeats: bool,
        coordinates: fn(&mut A) -> Option<&mut [T]>,
    ) -> Result<()> {
        let ieee = ieee && !self.vector_loaders.contains_key(table);
        if items.is_empty() {
            return Ok(());
        }
        let replay = self.replay_inline_batches::<T>(table);
        // SmallWorld.Graph initially reads items[Count] if a failed
        // insertion left no entry. Subsequent reads start at items[1].
        let restart = self
            .net8_vectors
            .replay::<T>(table)
            .and_then(Replay::missing_entry)
            .filter(|&(_, count)| replay && count < self.vector_settings[table].bucket_size)
            .map(|(_, count)| count);
        if restart.is_some_and(|count| count >= items.len()) {
            return Err(crate::utils::FieldError::ArgumentOutOfRange.into());
        }
        self.stage_cached_graph::<T>(table, replay)?;
        if !self.net8_vectors.removals::<T>(table).pending.is_empty() {
            // Apply once to the old nodes before checking replacements.
            // AddItems keeps the node cache alive until a later Graph.Flush.
            let prior = self.apply_net8_removals::<T>(table, &[])?;
            if self.net8_vectors.replay::<T>(table).is_some() {
                let view = self.read(table)?;
                self.net8_vectors
                    .replay_mut::<T>(table)
                    .remember_replacements(&view, &prior)?;
            }
        }
        if replay
            && self
                .net8_vectors
                .binding::<T>(table)
                .counts
                .is_some_and(|c| c.total > 0)
        {
            // DBreeze scans *all* external IDs first, even those after
            // a null array or a point the worker will fail to compare.
            let replaced = self.remove_vectors(
                table,
                items.iter().map(|(id, _)| *id),
                super::removal::Batch::replay(),
            )?;
            if replaced.count != 0 {
                let view = self.read(table)?;
                let binding = self.net8_vectors.binding_mut::<T>(table);
                binding
                    .replay
                    .as_mut()
                    .expect("replay enabled")
                    .remember_replacements(&view, &replaced)?;
                let counts = binding.counts.as_mut().expect("bound graph");
                binding.before_insert.get_or_insert(*counts);
                counts.deleted += replaced.count as i64;
            }
        }
        let input = |i| if i == 0 { restart.unwrap_or(0) } else { i };
        let mut values: Vec<(i64, Vec<T>)> = Vec::with_capacity(items.len());
        let prepared = (0..items.len()).try_for_each(|i| -> Result<()> {
            let (id, array) = &mut items[input(i)];
            let mut v = if Some(i) == restart {
                values[0].1.clone()
            } else {
                coordinates(array)
                    .ok_or(crate::utils::FieldError::NullReference)?
                    .to_vec()
            };
            // CLR accepts a zero-dimensional point. Its uncompressed
            // coordinate row is an empty byte string inside a GZip member.
            if ieee {
                normalize_ieee(&mut v);
            } else if !v.is_empty() {
                super::normalize_in_place(&mut v)?;
            }
            values.push((*id, v));
            Ok(())
        });
        let mut write_back = |index: usize, restored: &[T]| {
            coordinates(&mut items[input(index)].1)
                .expect("checked above")
                .copy_from_slice(restored);
        };
        // A null input is examined only when its turn arrives. With one
        // inline worker an earlier width error can win, and the CLR can
        // leave part of the preceding graph in its private cache.
        let trailing_null = prepared.as_ref().is_err_and(|e| {
            crate::utils::FieldError::from_io(e) == Some(crate::utils::FieldError::NullReference)
        }) && !values.is_empty()
            && values.len() < super::build::BATCH
            && !self.vector_loaders.contains_key(table)
            && self
                .vector_settings
                .get(table)
                .copied()
                .unwrap_or_default()
                .workers()
                == 1;
        if let Err(error) = prepared
            && !trailing_null
        {
            for (i, (_, v)) in values.iter().enumerate() {
                write_back(i, v);
            }
            return Err(error);
        }
        let replaced = self.insert_vectors(
            table,
            values,
            super::InsertInput::Replay(&mut write_back),
            allow_repeats || restart.is_some(),
            trailing_null,
        )?;
        self.note_insert_net8::<T>(table, items.len(), replaced);
        Ok(())
    }

    pub(super) fn note_insert_net8<T: Component>(
        &mut self,
        table: &str,
        len: usize,
        replaced: usize,
    ) {
        let binding = self.net8_vectors.binding_mut::<T>(table);
        let counts = binding.counts.as_mut().expect("bound graph");
        if len != 0 {
            binding.inserted = true;
            if binding.replay.is_some() {
                binding.before_insert.get_or_insert(*counts);
            }
        }
        counts.total += len as i64;
        counts.deleted += replaced as i64;
    }
    /// Search using a private normalized copy of a nonempty finite query.
    /// Each point must have the query's width. Failed distances are never
    /// reused in a later search except during explicit historical replay.
    pub fn vectors_search_similar_net8<T: Component>(
        &mut self,
        table: &str,
        query: &mut [T],
        quantity: i32,
        p: Option<&Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> Result<Vec<(i64, T)>> {
        self.vectors_search_similar_nullable_net8(table, Some(query), quantity, p, ignore_deleted)
    }

    /// A null query fails before binding even when the table is empty.
    pub fn vectors_search_similar_nullable_net8<T: Component>(
        &mut self,
        table: &str,
        query: Option<&mut [T]>,
        quantity: i32,
        p: Option<&Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> Result<Vec<(i64, T)>> {
        let replay = self.net8_vectors.replay::<T>(table).is_some();
        let owned;
        let query = if replay {
            self.bind_vector_graph(table, p, Access::Read)?;
            self.stage_retained_graph::<T>(table)?;
            let Some(query) = query else {
                self.net8_vectors.binding_mut::<T>(table).flush();
                return Err(crate::utils::FieldError::NullReference.into());
            };
            normalize_ieee(query);
            &*query
        } else {
            owned = super::normalize(query.ok_or(crate::utils::FieldError::ArgumentNull)?)?;
            self.bind_vector_graph(table, p, Access::Read)?;
            owned.as_slice()
        };
        self.net8_vectors.removals::<T>(table).check_reader()?;
        let hits = self.search_normalized(
            table,
            query,
            quantity.max(1) as usize,
            ignore_deleted,
            Some(&self.net8_vectors.binding::<T>(table).entries),
        );
        if hits.is_ok() && !self.net8_vectors.removals::<T>(table).pending.is_empty() {
            self.apply_net8_removals::<T>(table, &[])?;
        }
        // The net8.0 iterator runs Graph.Flush in finally, including on
        // width errors and early disposal after the first result.
        self.flush_graph_draft(table)?;
        self.net8_vectors.binding_mut::<T>(table).flush();
        hits
    }
}

// The CLR iterator block runs on MoveNext, even for an empty graph.
// Do not bind a loader, change the query, or validate the transaction
// when a sequence is only constructed and dropped.
fn deferred<I, T>(open: impl FnOnce() -> Result<I>) -> impl Iterator<Item = Result<T>>
where
    I: Iterator<Item = Result<T>>,
{
    let mut start = Some(open);
    let mut active = None;
    std::iter::from_fn(move || {
        if let Some(open) = start.take() {
            match open() {
                Ok(it) => active = Some(it),
                Err(e) => return Some(Err(e)),
            }
        }
        let item = active.as_mut()?.next();
        if !matches!(item, Some(Ok(_))) {
            active = None;
        }
        item
    })
}

impl Transaction<'_> {
    /// Bind the graph on the first next(), matching VectorsGetAll.
    /// Dropping an unstarted iterator leaves the loader unbound.
    pub fn vectors_get_all_iter_net8<'s, T: Component>(
        &'s mut self,
        table: &'s str,
        p: Option<&'s Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> impl Iterator<Item = Result<VectorEntry<T>>> + 's {
        deferred(move || self.vectors_get_all_net8(table, p, ignore_deleted))
    }

    /// Defer binding and the first address lookup until next(). Input
    /// order, repeated IDs and a loader returning null are preserved.
    pub fn vectors_get_by_external_id_iter_net8<'s, T: Component>(
        &'s mut self,
        table: &'s str,
        ids: &'s [i64],
        p: Option<&'s Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> impl Iterator<Item = Result<VectorEntry<T>>> + 's {
        deferred(move || self.vectors_get_by_external_id_net8(table, ids, p, ignore_deleted))
    }

    /// Start the full KNN search and normalize a private copy on
    /// the first next(). The resulting hits are yielded in distance order.
    pub fn vectors_search_similar_iter_net8<'s, T: Component>(
        &'s mut self,
        table: &'s str,
        query: &'s mut [T],
        quantity: i32,
        p: Option<&'s Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> impl Iterator<Item = Result<(i64, T)>> + 's {
        self.vectors_search_similar_nullable_iter_net8(
            table,
            Some(query),
            quantity,
            p,
            ignore_deleted,
        )
    }

    /// Defer binding, null checking and normalization until the first next().
    pub fn vectors_search_similar_nullable_iter_net8<'s, T: Component>(
        &'s mut self,
        table: &'s str,
        query: Option<&'s mut [T]>,
        quantity: i32,
        p: Option<&'s Net8VectorTableParameters<T>>,
        ignore_deleted: bool,
    ) -> impl Iterator<Item = Result<(i64, T)>> + 's {
        deferred(move || {
            self.vectors_search_similar_nullable_net8(table, query, quantity, p, ignore_deleted)
                .map(|hits| hits.into_iter().map(Ok))
        })
    }
}
