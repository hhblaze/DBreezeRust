//! Literal and distance context assignment for SmallestSize.
//! The population cost is often much larger than the distance between two
//! candidates. Keep the two totals in f64 until after subtraction.
use super::{Encoder, Meta, partition::log};
use brotli::{
    SliceWrapper, SliceWrapperMut,
    enc::{
        cluster::BrotliHistogramReindex,
        histogram::{
            BrotliBuildHistogramsWithContext, ContextType, CostAccessors, HistogramAddHistogram,
            HistogramClear, HistogramLiteral,
        },
    },
};

pub(super) trait Histogram:
    SliceWrapper<u32> + SliceWrapperMut<u32> + CostAccessors + Clone
{
}
impl<T: SliceWrapper<u32> + SliceWrapperMut<u32> + CostAccessors + Clone> Histogram for T {}

pub(super) fn price(h: &impl Histogram) -> f64 {
    let n = h.total_count() as u32;
    let mut counts = h.slice().iter().copied().filter(|&v| v > 0);
    let mut small = [0; 4];
    for v in &mut small {
        *v = counts.next().unwrap_or_default();
    }
    if counts.next().is_none() {
        small.sort_unstable_by(|a, b| b.cmp(a));
        let [a, b, c, d] = small;
        return f64::from(if b == 0 {
            12
        } else if c == 0 {
            20 + n
        } else if d == 0 {
            28 + 2 * n - a
        } else {
            37 + 3 * (c + d) + 2 * (a + b) - a.max(c + d)
        });
    }
    let mut hist = [0u32; 18];
    let mut zeros = 0;
    let mut bits = 0.;
    let mut max_depth = 1;
    let logn = log(n);
    for &v in h.slice() {
        if v == 0 {
            zeros += 1;
            continue;
        }
        // Code-length symbol 17 repeats zero at three extra bits per digit.
        // Trailing zeros do not need an explicit code.
        if zeros < 3 {
            hist[0] += zeros;
        } else {
            zeros -= 2;
            while zeros > 0 {
                bits += 3.;
                hist[17] += 1;
                zeros >>= 3;
            }
        }
        zeros = 0;
        let ratio = logn - log(v);
        let depth = ((ratio + 0.5) as usize).min(15);
        max_depth = max_depth.max(depth);
        hist[depth] += 1;
        bits += f64::from(v) * ratio;
    }
    let size = f64::from(hist.iter().sum::<u32>());
    let entropy = size * log(size as u32)
        - hist
            .into_iter()
            .filter(|&v| v > 0)
            .map(|v| f64::from(v) * log(v))
            .sum::<f64>();
    bits + 18. + 2. * max_depth as f64 + entropy.max(size)
}

pub(super) fn refine(state: &mut Encoder, mb: &mut Meta, mode: ContextType, ncmd: usize) {
    let n = mb.literal_context_map_size;
    let mut input = vec![HistogramLiteral::default(); n];
    let ring = &state.ringbuffer_;
    let modes = vec![mode; mb.literal_split.num_types];
    let mut distances = vec![Default::default(); mb.distance_split.num_types * 4];
    BrotliBuildHistogramsWithContext(
        state.commands_.slice(),
        ncmd,
        &mb.literal_split,
        &mb.command_split,
        &mb.distance_split,
        &ring.data_mo.slice()[ring.buffer_index..],
        state.last_flush_pos_ as usize,
        ring.mask_ as usize,
        state.prev_byte_,
        state.prev_byte2_,
        &modes,
        &mut input,
        mb.command_histograms.slice_mut(),
        &mut distances,
    );
    mb.literal_histograms_size = train(
        state,
        &input,
        mb.literal_histograms.slice_mut(),
        mb.literal_context_map.slice_mut(),
    );
    mb.distance_histograms_size = train(
        state,
        &distances,
        mb.distance_histograms.slice_mut(),
        mb.distance_context_map.slice_mut(),
    );
}

fn train<H: Histogram>(state: &mut Encoder, input: &[H], out: &mut [H], map: &mut [u32]) -> usize
where
    brotli::enc::StandardAlloc: brotli::Allocator<H>,
{
    let n = input.len();
    let mut sizes = vec![1u32; n];
    let mut clusters = vec![0u32; n];
    for (i, h) in input.iter().enumerate() {
        out[i] = h.clone();
        map[i] = i as u32;
    }
    // Merge at most 64 contexts per batch before the global pass.
    let mut pool = super::merge::Pool::default();
    let mut active = 0;
    for labels in map.chunks_mut(64) {
        let local = &mut clusters[active..active + labels.len()];
        local.copy_from_slice(labels);
        active += pool.combine(out, &mut sizes, labels, local);
    }
    active = pool.combine(out, &mut sizes, map, &mut clusters[..active]);
    let candidates = &clusters[..active];
    let mut costs = vec![0.; n];
    for &j in candidates {
        costs[j as usize] = price(&out[j as usize]);
    }
    let mut best = map[0];
    for (slot, h) in map.iter_mut().zip(input) {
        if h.total_count() > 0 {
            best = closest(h, out, candidates, &costs, best);
        }
        *slot = best;
    }
    for &j in candidates {
        HistogramClear(&mut out[j as usize]);
    }
    for (&j, h) in map.iter().zip(input) {
        HistogramAddHistogram(&mut out[j as usize], h);
    }
    BrotliHistogramReindex(&mut state.m8, out, map, n)
}

pub(super) fn closest<H: Histogram>(
    h: &H,
    out: &[H],
    candidates: &[u32],
    costs: &[f64],
    mut best: u32,
) -> u32 {
    let score = |j: u32| {
        let mut both = h.clone();
        HistogramAddHistogram(&mut both, &out[j as usize]);
        price(&both) - costs[j as usize]
    };
    let mut min = score(best);
    for &j in candidates {
        if j != best {
            let cost = score(j);
            if cost < min {
                best = j;
                min = cost;
            }
        }
    }
    best
}
