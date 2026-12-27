//! Best-first traversal shared by insertion and search. DBreeze's heap
//! compares distances only, including when both children have equal costs.
use super::{Node, Result, compare_distance, invalid};
use std::collections::HashSet;
use std::ops::Deref;

#[derive(Clone, Copy)]
pub(super) struct Candidate(pub f64, pub usize);

#[derive(Default)]
struct Heap<const NEAREST: bool>(Vec<Candidate>);

impl<const NEAREST: bool> Heap<NEAREST> {
    fn precedes(a: Candidate, b: Candidate) -> bool {
        let order = compare_distance(a.0, b.0);
        if NEAREST {
            order.is_lt()
        } else {
            order.is_gt()
        }
    }
    fn down(&mut self, mut pos: usize) {
        let v = &mut self.0;
        let item = v[pos];
        while pos < v.len() / 2 {
            let mut child = pos * 2 + 1;
            if child + 1 < v.len() && Self::precedes(v[child + 1], v[child]) {
                child += 1;
            }
            if !Self::precedes(v[child], item) {
                break;
            }
            v[pos] = v[child];
            pos = child;
        }
        v[pos] = item;
    }
    fn push(&mut self, item: Candidate) {
        let v = &mut self.0;
        let mut pos = v.len();
        v.push(item);
        while pos > 0 {
            let parent = (pos - 1) / 2;
            if !Self::precedes(item, v[parent]) {
                break;
            }
            v[pos] = v[parent];
            pos = parent;
        }
        v[pos] = item;
    }
    fn pop(&mut self) -> Option<Candidate> {
        if self.0.is_empty() {
            return None;
        }
        let item = self.0.swap_remove(0);
        if !self.0.is_empty() {
            self.down(0);
        }
        Some(item)
    }
    fn rebuild(&mut self) {
        for i in (0..self.0.len() / 2).rev() {
            self.down(i);
        }
    }
}

#[derive(Default)]
pub(super) struct Traversal {
    queue: Heap<true>,
    best: Heap<false>,
    sparse: HashSet<usize>,
    generations: Vec<u32>,
    generation: u32,
}
impl Traversal {
    pub fn building(count: usize) -> Self {
        Self {
            generations: vec![0; count],
            ..Self::default()
        }
    }
    fn mark(&mut self, id: usize) -> Result<bool> {
        if self.generations.is_empty() {
            return Ok(self.sparse.insert(id));
        }
        let mark = self
            .generations
            .get_mut(id)
            .ok_or_else(|| invalid("invalid vector link"))?;
        Ok(std::mem::replace(mark, self.generation) != self.generation)
    }
    pub fn layer<V: Deref<Target = Node>>(
        &mut self,
        start: usize,
        level: usize,
        k: usize,
        load: impl FnMut(usize) -> Result<(f64, V)>,
    ) -> Result<()> {
        self.layer_filtered(
            start,
            level,
            k,
            load,
            None::<fn(usize, &Node) -> Result<bool>>,
        )
    }
    // A deleted node is still a route to its neighbors. Only eligible
    // nodes occupy result slots or set the cutoff in a filtered search.
    pub fn layer_filtered<V: Deref<Target = Node>>(
        &mut self,
        start: usize,
        level: usize,
        k: usize,
        mut load: impl FnMut(usize) -> Result<(f64, V)>,
        eligible: Option<impl Fn(usize, &Node) -> Result<bool>>,
    ) -> Result<()> {
        self.queue.0.clear();
        self.best.0.clear();
        self.sparse.clear();
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generations.fill(0);
            self.generation = 1;
        }
        self.mark(start)?;
        let (cost, node) = load(start)?;
        let first = Candidate(cost, start);
        self.queue.push(first);
        if eligible
            .as_ref()
            .map_or(Ok(true), |accept| accept(start, &node))?
        {
            self.best.push(first);
        }
        drop(node);
        while let Some(Candidate(cost, id)) = self.queue.pop() {
            if (eligible.is_none() || self.best.0.len() == k)
                && compare_distance(cost, self.best.0[0].0).is_gt()
            {
                break;
            }
            let node = load(id)?.1;
            for &next in node
                .links
                .get(level)
                .ok_or_else(|| invalid("invalid HNSW level"))?
            {
                if !self.mark(next)? {
                    continue;
                }
                let (dist, candidate) = load(next)?;
                if self.best.0.len() < k || compare_distance(dist, self.best.0[0].0).is_lt() {
                    let item = Candidate(dist, next);
                    self.queue.push(item);
                    if let Some(accept) = &eligible
                        && !accept(next, &candidate)?
                    {
                        continue;
                    }
                    self.best.push(item);
                    if self.best.0.len() > k {
                        self.best.pop();
                    }
                }
            }
        }
        Ok(())
    }
    pub fn results(&self) -> &[Candidate] {
        &self.best.0
    }
    pub fn nearest(&self) -> usize {
        self.best
            .0
            .iter()
            .min_by(|a, b| compare_distance(a.0, b.0))
            .unwrap()
            .1
    }
    pub fn candidates(&mut self) -> &mut Vec<Candidate> {
        &mut self.best.0
    }
}

/// Simple takes the nearest points. Heuristic preserves diversity by
/// comparing a candidate with peers already accepted, then fills unused
/// slots in the order discarded candidates were popped.
pub(super) fn select(
    pool: &mut Vec<Candidate>,
    limit: usize,
    heuristic: bool,
    historical: bool,
    out: &mut Vec<usize>,
    peer_cost: impl Fn(usize, usize) -> Result<f64>,
) -> Result<()> {
    let mut ranked = Heap::<true>(std::mem::take(pool));
    ranked.rebuild();
    out.clear();
    if heuristic && historical {
        let mut taken = Heap::<false>::default();
        let mut discarded = Heap::<true>::default();
        while let Some(c) = ranked.pop() {
            if taken.0.is_empty() || compare_distance(c.0, taken.0[0].0).is_lt() {
                taken.push(c);
            } else {
                discarded.push(c);
            }
        }
        while taken.0.len() < limit {
            let Some(c) = discarded.pop() else { break };
            taken.push(c);
        }
        out.extend(taken.0.into_iter().map(|c| c.1));
    } else if heuristic && ranked.0.len() > limit {
        let mut discarded = Vec::with_capacity(limit);
        while out.len() < limit {
            let Some(Candidate(cost, id)) = ranked.pop() else {
                break;
            };
            let mut accept = true;
            for &peer in out.iter() {
                if peer_cost(id, peer)? < cost {
                    accept = false;
                    break;
                }
            }
            if accept {
                out.push(id);
            } else if discarded.len() < limit - out.len() {
                discarded.push(id);
            }
        }
        out.extend(discarded.into_iter().take(limit - out.len()));
    } else {
        while out.len() < limit {
            let Some(c) = ranked.pop() else { break };
            out.push(c.1);
        }
    }
    *pool = ranked.0;
    Ok(())
}
