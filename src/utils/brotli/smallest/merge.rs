//! Combining histograms for block types and context maps.
//! Store both the candidate cost and its difference in double precision.
//! At a tie prefer the closer pair, then preserve visitation order.
use super::{
    partition::log,
    remap::{Histogram, price},
};
use brotli::enc::histogram::HistogramAddHistogram;

#[derive(Clone, Copy)]
struct Pair {
    a: u32,
    b: u32,
    price: f64,
    change: f64,
}

impl Pair {
    fn better(self, other: Self) -> bool {
        self.change < other.change
            || (self.change == other.change && self.b - self.a < other.b - other.a)
    }

    fn keep(self, items: &mut Vec<Self>, limit: usize) {
        let mut candidate = self;
        if let Some(first) = items.first_mut()
            && candidate.better(*first)
        {
            std::mem::swap(first, &mut candidate);
        }
        if items.len() < limit {
            items.push(candidate);
        }
    }
}

fn weight(n: u32) -> f64 {
    f64::from(n) * log(n)
}

#[derive(Default)]
pub(super) struct Pool {
    pairs: Vec<Pair>,
    costs: Vec<f64>,
}

impl Pool {
    fn consider(&mut self, hist: &[impl Histogram], sizes: &[u32], a: u32, b: u32, limit: usize) {
        let (a, b) = (a.min(b), a.max(b));
        let (i, j) = (a as usize, b as usize);
        let (x, y) = (sizes[i], sizes[j]);
        let base = 0.5 * (weight(x) + weight(y) - weight(x + y)) - self.costs[i] - self.costs[j];
        let value = if hist[i].total_count() == 0 {
            self.costs[j]
        } else if hist[j].total_count() == 0 {
            self.costs[i]
        } else {
            let mut merged = hist[i].clone();
            HistogramAddHistogram(&mut merged, &hist[j]);
            let cost = price(&merged);
            if let Some(first) = self.pairs.first()
                && cost >= first.change.max(0.) - base
            {
                return;
            }
            cost
        };
        Pair {
            a,
            b,
            price: value,
            change: base + value,
        }
        .keep(&mut self.pairs, limit);
    }

    // Only the first item is ordered. On compaction every new minimum
    // displaces the prior one into its own slot. Equal scores can thus
    // depend on the precise order of previously accepted merges.
    fn discard(&mut self, chosen: Pair) {
        let mut kept = 0;
        for i in 0..self.pairs.len() {
            let mut item = self.pairs[i];
            if [item.a, item.b]
                .iter()
                .any(|&v| v == chosen.a || v == chosen.b)
            {
                continue;
            }
            if kept > 0 && item.better(self.pairs[0]) {
                std::mem::swap(&mut self.pairs[0], &mut item);
            }
            self.pairs[kept] = item;
            kept += 1;
        }
        self.pairs.truncate(kept);
    }

    pub(super) fn combine(
        &mut self,
        hist: &mut [impl Histogram],
        sizes: &mut [u32],
        labels: &mut [u32],
        live: &mut [u32],
    ) -> usize {
        let mut used = live.len();
        if used < 2 {
            return used;
        }
        self.pairs.clear();
        // 64-way local merges retain all candidate pairs. Bound the
        // working set for global merges to 64 candidates per histogram.
        let limit = (used / 2).min(64) * used;
        self.costs.resize(hist.len(), 0.);
        for &idx in live.iter() {
            self.costs[idx as usize] = price(&hist[idx as usize]);
        }
        for (i, &a) in live.iter().enumerate() {
            for &b in &live[i + 1..] {
                self.consider(hist, sizes, a, b, limit);
            }
        }
        let mut target = 1;
        while used > target {
            let pair = self.pairs[0];
            if target == 1 && pair.change >= 0. {
                target = 256;
                continue;
            }
            let (i, j) = (pair.a as usize, pair.b as usize);
            let (before, after) = hist.split_at_mut(j);
            HistogramAddHistogram(&mut before[i], &after[0]);
            self.costs[i] = pair.price;
            sizes[i] += sizes[j];
            for v in labels.iter_mut() {
                if *v == pair.b {
                    *v = pair.a;
                }
            }
            let index = live[..used].iter().position(|&x| x == pair.b).unwrap();
            live.copy_within(index + 1..used, index);
            used -= 1;
            self.discard(pair);
            for &id in &live[..used] {
                if id != pair.a {
                    self.consider(hist, sizes, pair.a, id, limit);
                }
            }
        }
        used
    }
}
