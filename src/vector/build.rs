//! A writer loads existing nodes on demand. New independent buckets can be
//! built in parallel without sending a transaction or user loader to a worker.
use super::BucketStates;
use super::{
    Bucket, Candidate, Component, FastRandom, NeighbourSelection, Node, Result, Traversal,
    VectorTableParameters, check, distance, invalid, traversal::select,
};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
pub(super) struct Mode<'a> {
    pub clr: bool,
    pub historical: bool,
    pub repeated: bool,
    pub replay_failure: bool,
    pub restart_bucket: Option<i32>,
    pub trailing_null: bool,
    // Independent bucket workers visit disjoint subsets of the caller's
    // arrays. The owner reads these flags only after all workers join.
    pub visited: &'a [AtomicBool],
}

const M: usize = 15;
pub(super) const BATCH: usize = 1000;
const PRUNING: usize = 200;

// During the first build, a full list pruned by Simple is already ordered
// by distance. Retain the last scores for a bounded set of these nodes.
// The general heap decides every tie, including equal signed zeroes.
#[derive(Clone)]
struct Ranking {
    id: usize,
    costs: [f64; 2 * M],
}

impl Ranking {
    const EMPTY: Self = Self {
        id: usize::MAX,
        costs: [0.0; 2 * M],
    };

    fn for_build<T: Component>(count: usize, stable: bool) -> Vec<Self> {
        use std::any::TypeId;
        if !stable
            || count <= 2 * M
            || (TypeId::of::<T>() != TypeId::of::<f32>()
                && TypeId::of::<T>() != TypeId::of::<f64>())
        {
            return Vec::new();
        }
        // At most one MiB per active worker, independent of graph size.
        vec![Self::EMPTY; count.min(4096)]
    }

    fn position(
        &mut self,
        id: usize,
        links: &[usize],
        new: usize,
        mut cost: impl FnMut(usize) -> Result<f64>,
    ) -> Result<Option<usize>> {
        if self.id != id {
            self.id = usize::MAX;
            let mut last = f64::NEG_INFINITY;
            for (slot, &peer) in self.costs.iter_mut().zip(links) {
                let d = cost(peer)?;
                if d <= last {
                    return Ok(None);
                }
                *slot = d;
                last = d;
            }
            self.id = id;
        }
        let d = cost(new)?;
        let pos = self.costs.partition_point(|&c| c < d);
        if pos < self.costs.len() {
            if self.costs[pos] == d {
                self.id = usize::MAX;
                return Ok(None);
            }
            self.costs.copy_within(pos..2 * M - 1, pos + 1);
            self.costs[pos] = d;
        }
        Ok(Some(pos))
    }
}
fn capacity(level: usize) -> usize {
    if level == 0 { 2 * M } else { M }
}

pub(super) struct Job {
    pub meta: Bucket,
    pub inputs: Vec<usize>,
    pub random: FastRandom,
    pub selection: NeighbourSelection,
}
impl Job {
    fn new(meta: Bucket, states: Option<&BucketStates>) -> Self {
        let (random, selection) = states
            .and_then(|s| s.get(&meta.number))
            .cloned()
            .unwrap_or_else(|| (FastRandom::new(42), NeighbourSelection::Simple));
        Self {
            meta,
            inputs: Vec::new(),
            random,
            selection,
        }
    }
}
pub(super) fn schedule(
    buckets: Vec<Bucket>,
    count: usize,
    settings: VectorTableParameters,
    states: Option<&BucketStates>,
    historical: bool,
) -> Result<Vec<Job>> {
    let workers = settings.workers().min(count);
    // Early releases applied the setting only after the initial buckets.
    let initial = if !historical {
        0
    } else if buckets.is_empty() {
        settings.workers()
    } else {
        buckets.len()
    };
    let mut jobs: Vec<_> = buckets.into_iter().map(|b| Job::new(b, states)).collect();
    let mut active = vec![None; workers];
    let mut cursor = 0;
    for start in (0..count).step_by(BATCH) {
        let size = (count - start).min(BATCH);
        let width = size.div_ceil(workers);
        for (worker, offset) in (0..size).step_by(width).enumerate() {
            let slot: &mut Option<usize> = &mut active[worker];
            if slot
                .is_none_or(|i| jobs[i].meta.count + jobs[i].inputs.len() >= settings.bucket_size)
            {
                while cursor < jobs.len() && jobs[cursor].meta.count >= settings.bucket_size {
                    cursor += 1;
                }
                if cursor == jobs.len() {
                    let number = jobs.last().map_or(Ok(0), |job| {
                        job.meta
                            .number
                            .checked_add(1)
                            .ok_or_else(|| invalid("vector bucket overflow"))
                    })?;
                    let mut job = Job::new(
                        Bucket {
                            number,
                            entry: 0,
                            count: 0,
                            deleted: 0,
                        },
                        None,
                    );
                    if cursor >= initial {
                        job.selection = settings.neighbour_selection;
                    }
                    jobs.push(job);
                }
                *slot = Some(cursor);
                cursor += 1;
            }
            jobs[slot.unwrap()]
                .inputs
                .extend(start + offset..start + size.min(offset + width));
        }
    }
    jobs.retain_mut(|job| {
        if !historical {
            job.selection = settings.neighbour_selection;
        }
        !job.inputs.is_empty()
    });
    Ok(jobs)
}

struct Point<'a, T: Component> {
    value: Cow<'a, [T]>,
    node: Node,
    changed: bool,
}
struct Points<'a, T: Component, F> {
    rows: Vec<OnceCell<Point<'a, T>>>,
    load: F,
    historical: bool,
    original: usize,
    repeated: bool,
    replacements: HashMap<i64, Option<usize>>,
    // The DLL caches ordered pairs for the duration of a batch. Only
    // distances involving a replacement can differ when recomputed.
    distances: RefCell<HashMap<(usize, usize), f64>>,
}
impl<'a, T: Component, F: Fn(usize) -> Result<(Node, Vec<T>)>> Points<'a, T, F> {
    fn get(&self, id: usize) -> Result<&Point<'a, T>> {
        let cell = self
            .rows
            .get(id)
            .ok_or_else(|| invalid("out of range HNSW link"))?;
        if let Some(point) = cell.get() {
            return Ok(point);
        }
        check(id < self.original, "invalid forward HNSW link")?;
        let (node, data) = (self.load)(id)?;
        Ok(cell.get_or_init(|| Point {
            node,
            value: Cow::Owned(data),
            changed: false,
        }))
    }
    // Nodes share coordinates by external ID, including old soft-deleted
    // nodes. Storage.AddItem replaces that mapping before the first traversal.
    fn cost(&self, id: usize, other: usize) -> Result<f64> {
        let a = self.get(id)?;
        let b = self.get(other)?;
        if self.replacements.is_empty() {
            return distance(&a.value, &b.value, self.historical);
        }
        let left = if self.repeated || id < self.original {
            self.replacements.get(&a.node.id)
        } else {
            None
        };
        let right = if self.repeated || other < self.original {
            self.replacements.get(&b.node.id)
        } else {
            None
        };
        if left.is_none() && right.is_none() {
            return distance(&a.value, &b.value, self.historical);
        }
        let mut distances = self.distances.borrow_mut();
        if let Some(&d) = distances.get(&(id, other)) {
            return Ok(d);
        }
        let from = match left {
            Some(Some(i)) => self.get(*i)?,
            _ => a,
        };
        let to = match right {
            Some(Some(i)) => self.get(*i)?,
            _ => b,
        };
        let d = distance(&from.value, &to.value, self.historical)?;
        distances.insert((id, other), d);
        Ok(d)
    }
    fn edit(&mut self, id: usize) -> &mut Node {
        let p = self.rows[id]
            .get_mut()
            .expect("point loaded before editing");
        p.changed = true;
        &mut p.node
    }
    fn connect(
        &mut self,
        id: usize,
        level: usize,
        new: usize,
        heuristic: bool,
        pool: &mut Vec<Candidate>,
        rankings: &mut [Ranking],
    ) -> Result<()> {
        let p = self.get(id)?;
        let links = p
            .node
            .links
            .get(level)
            .ok_or_else(|| invalid("invalid neighbour level"))?;
        if links.len() < capacity(level) {
            self.edit(id).links[level].push(new);
            return Ok(());
        }
        // Only single-level, unprotected nodes can stay at the same
        // capacity across every prune. After reaching capacity the only
        // other mutation is protect(), which permanently excludes a node.
        if !rankings.is_empty()
            && p.node.links.len() == 1
            && links.len() == 2 * M
            && p.node.protected.is_empty()
            && let Some(pos) =
                rankings[id % rankings.len()].position(id, links, new, |j| self.cost(id, j))?
        {
            if pos < 2 * M {
                let links = &mut self.edit(id).links[level];
                links.copy_within(pos..2 * M - 1, pos + 1);
                links[pos] = new;
            }
            return Ok(());
        }
        pool.clear();
        for other in links.iter().copied().chain([new]) {
            pool.push(Candidate(self.cost(id, other)?, other));
        }
        // Selection uses the node height, while overflow uses the layer.
        let mut selected = Vec::with_capacity(capacity(level));
        select(
            pool,
            capacity(p.node.links.len() - 1),
            heuristic,
            self.historical,
            &mut selected,
            |candidate, peer| self.cost(candidate, peer),
        )?;
        if let Some((_, keep)) = p.node.protected.iter().find(|(l, _)| *l == level) {
            if self.historical {
                // In historical replay only the residual heap survived pruning.
                for &Candidate(_, existing) in pool.iter() {
                    if keep.contains(&existing) && !selected.contains(&existing) {
                        selected.push(existing);
                    }
                }
            } else {
                // Only retain actual edges. A dangling protection record cannot
                // introduce a neighbor which wasn't in the original list.
                for &required in keep {
                    if !selected.contains(&required) && links.contains(&required) {
                        selected.push(required);
                    }
                }
            }
        }
        self.edit(id).links[level] = selected;
        Ok(())
    }
}
pub(super) struct Output {
    pub job: Job,
    pub updates: Vec<(usize, Vec<u8>)>,
    pub detached_entry: Option<(usize, Vec<u8>)>,
    pub interrupted: Option<Interruption>,
}

pub(super) struct Interruption {
    pub error: crate::utils::FieldError,
    pub original: usize,
}
pub(super) fn build<T: Component>(
    mut job: Job,
    values: &[(i64, Vec<T>)],
    mse: &[(Vec<u8>, Vec<T>)],
    mode: Mode<'_>,
    mut detached: bool,
    load: impl Fn(usize) -> Result<(Node, Vec<T>)>,
) -> Result<Output> {
    let Mode {
        historical,
        repeated,
        visited,
        ..
    } = mode;
    let original = job.meta.count;
    let count = original + job.inputs.len();
    check(count <= i32::MAX as usize, "HNSW bucket overflow")?;
    let heuristic = job.selection == NeighbourSelection::Heuristic;
    let mut rows = Vec::new();
    rows.try_reserve_exact(count)
        .map_err(|_| invalid("vector bucket too large"))?;
    rows.resize_with(original, OnceCell::new);
    let mut points = Points {
        rows,
        load,
        historical,
        original,
        repeated,
        replacements: if original == 0 && !repeated {
            HashMap::new()
        } else {
            job.inputs.iter().map(|&i| (values[i].0, None)).collect()
        },
        distances: RefCell::default(),
    };
    let previous = job.meta.entry;
    let mut entry = previous;
    let mut traversal = Traversal::building(count);
    let mut selected = Vec::with_capacity(2 * M);
    let mut pool = Vec::with_capacity(2 * M + 1);
    // Replacements, quantization and historical replay can change the
    // coordinates used by later calls. Keep the original algorithm there.
    let mut rankings = Ranking::for_build::<T>(
        count,
        original == 0 && !historical && !heuristic && !repeated && mse.is_empty(),
    );
    let lambda = 1.0 / (M as f64).ln();
    let mut batch_start = 0;
    let attempt = job
        .inputs
        .iter()
        .enumerate()
        .try_for_each(|(offset, &source)| -> Result<()> {
            // Composer flushes storage after each global 1000-item block.
            if source / BATCH != job.inputs[batch_start] / BATCH {
                points.distances.get_mut().clear();
                if !mse.is_empty() {
                    for j in batch_start..offset {
                        let v = &mse[job.inputs[j]].1;
                        points.rows[original + j]
                            .get_mut()
                            .expect("completed batch")
                            .value = Cow::Borrowed(v);
                    }
                }
                batch_start = offset;
            }
            let (external, query) = &values[source];
            if let Some(flag) = visited.get(source) {
                flag.store(true, Ordering::Relaxed);
            }
            let id = points.rows.len();
            if original > 0 || repeated {
                points.replacements.insert(*external, Some(id));
            }
            let random = job.random.next_double();
            let height = if random == 0.0 {
                0
            } else {
                (-random.ln() * lambda) as usize
            };
            let node = Node {
                id: *external,
                deleted: false,
                links: vec![Vec::new(); height + 1],
                protected: vec![],
            };
            points.rows.push(OnceCell::from(Point {
                node,
                value: Cow::Borrowed(query),
                changed: true,
            }));
            if id == 0 || (id == original && mode.restart_bucket == Some(job.meta.number)) {
                // A failed first AddItems left Count and its node cache
                // intact, but never installed Graph.entryPoint.
                entry = id;
                return Ok(());
            }
            let levels = points.get(entry)?.node.links.len();
            let mut nearest = entry;
            for level in (0..levels).rev() {
                let ef = if level > height { 1 } else { PRUNING };
                traversal.layer(nearest, level, ef, |j| {
                    check(j < id, "invalid HNSW link")?;
                    let p = points.get(j)?;
                    let cost = if points.replacements.is_empty() {
                        distance(query, &p.value, historical)?
                    } else {
                        points.cost(id, j)?
                    };
                    Ok((cost, &p.node))
                })?;
                if level > height {
                    nearest = traversal.nearest();
                    continue;
                }
                select(
                    traversal.candidates(),
                    capacity(height),
                    heuristic,
                    historical,
                    &mut selected,
                    |candidate, peer| points.cost(candidate, peer),
                )?;
                let mut smallest = points.cost(id, nearest)?;
                for &j in &selected {
                    points.connect(j, level, id, heuristic, &mut pool, &mut rankings)?;
                    let candidate = points.cost(id, j)?;
                    if super::compare_distance(candidate, smallest).is_lt() {
                        nearest = j;
                        smallest = candidate;
                    }
                }
                points.edit(id).links[level] = selected.clone();
            }
            if height >= levels {
                // Both directions stay protected even for naturally selected links.
                if !historical || !points.get(id)?.node.links[0].contains(&entry) {
                    if entry == previous {
                        detached = false;
                    }
                    points.edit(entry).protect(id);
                    points.edit(id).protect(entry);
                }
                entry = id;
            }
            Ok(())
        });
    // Graph.AddItems installs a node before visiting its links, but
    // increments Count only once all connections have been made. A null
    // array fails even earlier, before its node can be created.
    use crate::utils::FieldError;
    let interrupted = match attempt {
        Err(e) => match FieldError::from_io(&e) {
            Some(error @ (FieldError::ArgumentOutOfRange | FieldError::IndexOutOfRange))
                if mode.replay_failure =>
            {
                job.meta.count = points.rows.len() - 1;
                Some(Interruption { error, original })
            }
            _ => return Err(e),
        },
        Ok(()) if mode.trailing_null => {
            if !mode.replay_failure {
                return Err(FieldError::NullReference.into());
            }
            job.meta.count = count;
            Some(Interruption {
                error: FieldError::NullReference,
                original,
            })
        }
        Ok(()) => {
            job.meta.entry = entry;
            job.meta.count = count;
            None
        }
    };
    let mut detached_entry = None;
    let updates = points
        .rows
        .into_iter()
        .enumerate()
        .filter_map(|(id, cell)| {
            let point = cell.into_inner()?;
            if detached && id == previous {
                if entry == previous && point.changed {
                    detached_entry = Some((id, point.node.pack(id)));
                }
                return None;
            }
            point.changed.then(|| (id, point.node.pack(id)))
        })
        .collect();
    Ok(Output {
        job,
        updates,
        detached_entry,
        interrupted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranked_pruning_matches_heap_after_ties_and_slot_eviction() -> Result<()> {
        let mut rank = Ranking::EMPTY;
        let mut links = (0..2 * M).rev().collect::<Vec<_>>();
        let mut optimized = links.clone();
        let mut scores = (0..2 * M).map(|i| i as f64).collect::<Vec<_>>();
        let mut fast = 0;
        for i in 1..=800 {
            // Leave time for both equal scores to leave the 30-element
            // list, then verify that the ordered path becomes usable again.
            let tie = i % 79 == 0;
            let score = if tie {
                scores[links[4]]
            } else {
                30.0 - i as f64 / 19.0
            };
            let next = scores.len();
            scores.push(score);
            let mut candidates = links
                .iter()
                .copied()
                .chain([next])
                .map(|j| Candidate(scores[j], j))
                .collect();
            select(
                &mut candidates,
                2 * M,
                false,
                false,
                &mut links,
                |_, _| unreachable!(),
            )?;
            if let Some(pos) = rank.position(i / 73, &optimized, next, |j| Ok(scores[j]))? {
                assert!(!tie);
                fast += 1;
                optimized.insert(pos, next);
                optimized.truncate(2 * M);
                assert_eq!(optimized, links);
            } else {
                optimized.clone_from(&links);
            }
        }
        assert!(fast > 200);
        Ok(())
    }
}
