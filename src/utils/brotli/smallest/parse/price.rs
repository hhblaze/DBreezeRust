//! Symbol costs for the two high-quality parsing passes.
use super::super::partition::log;
use brotli::enc::{command::Command, histogram::ContextType};

fn fast(value: u64) -> f32 {
    log(value as u32) as f32
}

pub(super) struct Prices {
    pub prefix: Vec<f32>,
    pub commands: [f32; 704],
    pub distances: Vec<f32>,
    pub minimum: f32,
}

fn prefix_sums(values: impl Iterator<Item = f32>, out: &mut [f32]) {
    // Match the compensated f32 sum used when comparing candidate paths.
    let mut total = 0.;
    let mut carry = 0.;
    for (slot, value) in out[1..].iter_mut().zip(values) {
        carry += value;
        *slot = total + carry;
        carry -= *slot - total;
        total = *slot;
    }
}

fn estimate(data: &[u8], out: &mut [f32]) {
    let n = data.len();
    let text = matches!(super::super::context_mode(data), ContextType::CONTEXT_UTF8);
    let half = if text { 495 } else { 2000 };
    // Rare multibyte sequences do not get a separate context.
    let second = text
        && data
            .iter()
            .enumerate()
            .filter(|&(i, &v)| v >= 192 || (v >= 128 && i > 0 && data[i - 1] >= 224))
            .take(25)
            .count()
            == 25;
    let context = |i: usize| {
        usize::from(
            second
                && i > 0
                && (data[i - 1] >= 192 || (data[i - 1] >= 128 && i > 1 && data[i - 2] >= 224)),
        )
    };
    let mut hist = [[0u32; 256]; 2];
    let mut counts = [0u32; 2];
    for (i, &v) in data.iter().take(half).enumerate() {
        let c = context(i);
        hist[c][v as usize] += 1;
        counts[c] += 1;
    }
    let costs = data.iter().enumerate().map(|(i, &v)| {
        if i >= half {
            let j = i - half;
            let c = context(j);
            hist[c][data[j] as usize] -= 1;
            counts[c] -= 1;
        }
        if i + half < n {
            let j = i + half;
            let c = context(j);
            hist[c][data[j] as usize] += 1;
            counts[c] += 1;
        }
        let c = context(i);
        // Rounding either logarithm to f32 here can change the best
        // path, then every histogram used for the second pass.
        let mut cost = log(counts[c]) - log(hist[c][v as usize]);
        cost += if text { 0.02905 } else { 0.029 };
        if cost < 1. {
            cost = cost * 0.5 + 0.5;
        }
        if text && i < 2000 {
            cost += 0.7 - (2000 - i) as f64 / 2000. * 0.35;
        }
        cost as f32
    });
    prefix_sums(costs, out);
}

fn frequencies(hist: &[u32], costs: &mut [f32], literal: bool) {
    let total = hist.iter().map(|&v| u64::from(v)).sum::<u64>();
    let extra = if literal {
        0
    } else {
        hist.iter().filter(|&&v| v == 0).count() as u64
    };
    let missing = fast(total + extra) + 2.;
    let norm = fast(total);
    for (cost, &v) in costs.iter_mut().zip(hist) {
        *cost = if v == 0 {
            missing
        } else {
            (norm - fast(v.into())).max(1.)
        };
    }
}

impl Prices {
    pub fn first(data: &[u8], alphabet: usize) -> Self {
        let mut prefix = vec![0.; data.len() + 1];
        estimate(data, &mut prefix);
        Self {
            prefix,
            commands: std::array::from_fn(|i| fast((11 + i) as u64)),
            distances: (0..alphabet).map(|i| fast((20 + i) as u64)).collect(),
            minimum: fast(11),
        }
    }
    pub fn refine(
        &mut self,
        data: &[u8],
        pos: usize,
        mask: usize,
        carry: usize,
        commands: &[Command],
    ) {
        let mut literals = [0; 256];
        let mut codes = [0; 704];
        let mut distances = vec![0; self.distances.len()];
        let source = &data[pos & mask..][..self.prefix.len() - 1];
        let mut pos = pos - carry;
        for cmd in commands {
            let end = pos + cmd.insert_len_ as usize;
            for j in pos..end {
                literals[data[j & mask] as usize] += 1;
            }
            pos = end + cmd.copy_len() as usize;
            codes[cmd.cmd_prefix_ as usize] += 1;
            if cmd.cmd_prefix_ >= 128 {
                distances[(cmd.dist_prefix_ & 1023) as usize] += 1;
            }
        }
        let mut bytes = [0.; 256];
        frequencies(&literals, &mut bytes, true);
        frequencies(&codes, &mut self.commands, false);
        frequencies(&distances, &mut self.distances, false);
        self.minimum = self.commands.iter().copied().fold(f32::INFINITY, f32::min);
        prefix_sums(source.iter().map(|&v| bytes[v as usize]), &mut self.prefix);
    }
}
