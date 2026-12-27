//! Block boundaries for all three channels in the buffered meta-block.
use super::{Encoder, Meta, dist, remap};
use brotli::{
    Allocator, SliceWrapper, SliceWrapperMut,
    enc::{
        StandardAlloc,
        backward_references::BrotliEncoderParams,
        block_split::BlockSplit,
        command::{BrotliDistanceParams, Command, PrefixEncodeCopyDistance},
        histogram::{HistogramAddItem, HistogramCommand, HistogramDistance, HistogramLiteral},
        metablock::BrotliInitDistanceParams,
        util::FastLog2,
    },
};

struct Tuning {
    stride: usize,
    limit: usize,
    per_group: usize,
    penalty: f64,
}
const LITERALS: Tuning = Tuning {
    stride: 70,
    limit: 100,
    per_group: 544,
    penalty: 28.1,
};
const COMMANDS: Tuning = Tuning {
    stride: 40,
    limit: 50,
    per_group: 530,
    penalty: 13.5,
};
const DISTANCES: Tuning = Tuning {
    stride: 40,
    limit: 50,
    per_group: 544,
    penalty: 14.6,
};
const LIMIT: usize = 100;

pub(super) fn log(count: u32) -> f64 {
    // The small table is rounded to binary32 before the lookup result
    // is widened. The library's larger values use log2f, so bypass those.
    if count < 256 {
        f64::from(FastLog2(u64::from(count)))
    } else {
        f64::from(count).log2()
    }
}

fn sample<S: Copy + Into<usize>>(
    data: &[S],
    k: usize,
    window: usize,
    alphabet: usize,
) -> Vec<Vec<u32>> {
    let len = data.len();
    let mut hist = vec![vec![0; alphabet]; k];
    let mut add = |i: usize, start: usize| {
        for &x in &data[start..start + window] {
            hist[i][x.into()] += 1;
        }
    };
    let mut seed = 7u32;
    for i in 0..k {
        let mut start = i * len / k;
        if i > 0 {
            seed = seed.wrapping_mul(16807);
            start += seed as usize % (len / k);
        }
        add(i, start.min(len - window - 1));
    }
    seed = 7;
    for _ in 0..(2 * len / window + 100).div_ceil(k) {
        for i in 0..k {
            seed = seed.wrapping_mul(16807);
            add(i, seed as usize % (len + 1 - window));
        }
    }
    hist
}

fn boundaries<S: Copy + Into<usize>>(data: &[S], config: &Tuning, alphabet: usize) -> Vec<usize> {
    let initial = (1 + data.len() / config.per_group).min(config.limit);
    if initial == 1 {
        return vec![data.len()];
    }
    let mut hist = sample(data, initial, config.stride, alphabet);
    let mut price = vec![0.; initial * alphabet];
    let mut ids = vec![0; data.len()];
    let mut switches = vec![0u8; data.len() * initial.div_ceil(8)];
    for _ in 0..10 {
        let k = hist.len();
        if k == 1 {
            return vec![data.len()];
        }
        for (i, row) in hist.iter().enumerate() {
            let base = log(row.iter().sum());
            for (dst, &count) in price.chunks_exact_mut(k).zip(row) {
                dst[i] = if count == 0 {
                    base + 2.
                } else {
                    base - log(count)
                };
            }
        }
        let mut paths = [0.; LIMIT];
        let stride = k.div_ceil(8);
        let flags = &mut switches[..stride * data.len()];
        flags.fill(0);
        // Keep only the cheapest prefix and the bit for each path
        // whose future cost is capped by a block switch.
        for (pos, (&v, mask)) in data.iter().zip(flags.chunks_exact_mut(stride)).enumerate() {
            let costs = &price[v.into() * k..][..k];
            let mut best = f64::INFINITY;
            for (i, (path, &cost)) in paths.iter_mut().zip(costs).enumerate() {
                *path += cost;
                if *path < best {
                    best = *path;
                    ids[pos] = i as u8;
                }
            }
            let penalty = if pos < 2000 {
                config.penalty * (0.77 + 0.07 * pos as f64 / 2000.)
            } else {
                config.penalty
            };
            for (i, path) in paths[..k].iter_mut().enumerate() {
                *path -= best;
                if *path >= penalty {
                    *path = penalty;
                    mask[i / 8] |= 1 << (i % 8);
                }
            }
        }
        let mut path = ids[data.len() - 1];
        for (id, mask) in ids.iter_mut().zip(flags.chunks_exact(stride)).rev().skip(1) {
            if mask[path as usize / 8] & (1 << (path % 8)) != 0 {
                path = *id;
            }
            *id = path;
        }
        // Number surviving paths by first occurrence, including ties.
        let mut index = [usize::MAX; LIMIT];
        let mut used = 0;
        for (&id, &v) in ids.iter().zip(data) {
            let i = &mut index[id as usize];
            if *i == usize::MAX {
                *i = used;
                hist[used].fill(0);
                used += 1;
            }
            hist[*i][v.into()] += 1;
        }
        hist.truncate(used);
    }
    ids.chunk_by(|a, b| a == b).map(<[u8]>::len).collect()
}

fn histogram<H: remap::Histogram + Default>(data: &[impl Copy + Into<usize>]) -> H {
    let mut h = H::default();
    for &byte in data {
        HistogramAddItem(&mut h, byte.into());
    }
    h
}

// Reduce local batches first. The global list contains just the surviving
// histograms, even for highly fragmented input.
fn cluster<H: remap::Histogram + Default>(
    data: &[impl Copy + Into<usize>],
    lengths: &[usize],
) -> Vec<u32> {
    let mut pool = super::merge::Pool::default();
    let mut hist = vec![H::default(); 64];
    let mut merged = Vec::new();
    let mut sizes = Vec::new();
    let mut labels = Vec::with_capacity(lengths.len());
    let mut at = 0;
    for chunk in lengths.chunks(64) {
        let mut weight = [1u32; 64];
        let mut ids = std::array::from_fn::<_, 64, _>(|i| i as u32);
        let mut candidates = ids;
        for (h, &len) in hist.iter_mut().zip(chunk) {
            *h = histogram(&data[at..at + len]);
            at += len;
        }
        let n = pool.combine(
            &mut hist,
            &mut weight,
            &mut ids[..chunk.len()],
            &mut candidates[..chunk.len()],
        );
        let mut index = [0; 64];
        for &id in &candidates[..n] {
            let i = id as usize;
            index[i] = merged.len() as u32;
            merged.push(hist[i].clone());
            sizes.push(weight[i]);
        }
        labels.extend(ids[..chunk.len()].iter().map(|&i| index[i as usize]));
    }
    let n = merged.len();
    let mut active: Vec<u32> = (0..n as u32).collect();
    let size = pool.combine(&mut merged, &mut sizes, &mut labels, &mut active);
    active.truncate(size);
    let costs: Vec<_> = merged.iter().map(remap::price).collect();
    let mut best = labels[0];
    at = 0;
    for (id, &len) in labels.iter_mut().zip(lengths) {
        let h = histogram(&data[at..at + len]);
        best = remap::closest(&h, &merged, &active, &costs, best);
        *id = best;
        at += len;
    }
    let mut index = vec![u32::MAX; n];
    let mut next = 0;
    for id in &mut labels {
        let entry = &mut index[*id as usize];
        if *entry == u32::MAX {
            *entry = next;
            next += 1;
        }
        *id = *entry;
    }
    labels
}

// The empty distance channel has one type and never advances.
fn assign<H: remap::Histogram + Default>(
    alloc: &mut StandardAlloc,
    split: &mut BlockSplit<StandardAlloc>,
    data: &[impl Copy + Into<usize>],
    config: &Tuning,
) {
    let lengths = boundaries(data, config, H::default().slice().len());
    let types = if lengths.len() == 1 {
        vec![0]
    } else {
        cluster::<H>(data, &lengths)
    };
    split.types = alloc.alloc_cell(types.len());
    split.lengths = alloc.alloc_cell(types.len());
    split.num_blocks = 0;
    split.num_types = 0;
    let mut prev = None;
    for (&id, &len) in types.iter().zip(&lengths) {
        if prev != Some(id) {
            split.types.slice_mut()[split.num_blocks] = id as u8;
            split.num_types = split.num_types.max(id as usize + 1);
            split.num_blocks += 1;
            prev = Some(id);
        }
        split.lengths.slice_mut()[split.num_blocks - 1] += len as u32;
    }
}

// Prefix search starts with zero direct symbols and zero postfix bits.
// Stop growing the number of direct symbols on the first cost increase.
fn prefix(code: usize, params: &BrotliDistanceParams) -> (u16, u32) {
    let mut symbol = 0;
    let mut extra = 0;
    PrefixEncodeCopyDistance(
        code,
        params.num_direct_distance_codes as usize,
        params.distance_postfix_bits.into(),
        &mut symbol,
        &mut extra,
    );
    (symbol, extra)
}

fn tune(commands: &mut [Command], params: &mut BrotliEncoderParams) {
    let original = params.dist;
    let codes: Vec<_> = commands
        .iter()
        .filter(|cmd| dist(cmd))
        .map(|cmd| cmd.restore_distance_code(&original) as usize)
        .collect();
    // The encoder uses the standard 22-bit window. Even with the
    // static dictionary every candidate can encode the largest offset.
    let mut best = f64::INFINITY;
    let mut candidate = params.clone();
    let mut direct = 0u32;
    for bits in 0..=3 {
        while direct < 16 {
            BrotliInitDistanceParams(&mut candidate, bits, direct << bits);
            let mut hist = HistogramDistance::default();
            let mut extra = 0u32;
            for &code in &codes {
                let (s, _) = prefix(code, &candidate.dist);
                HistogramAddItem(&mut hist, (s & 1023) as usize);
                extra += u32::from(s >> 10);
            }
            let cost = remap::price(&hist) + f64::from(extra);
            if cost > best {
                break;
            }
            best = cost;
            params.dist = candidate.dist;
            direct += 1;
        }
        direct = direct.saturating_sub(1) / 2;
    }
    for (cmd, code) in commands.iter_mut().filter(|cmd| dist(cmd)).zip(codes) {
        (cmd.dist_prefix_, cmd.dist_extra_) = prefix(code, &params.dist);
    }
}

pub(super) fn build(
    state: &mut Encoder,
    mb: &mut Meta,
    ncmd: usize,
    num_literals: usize,
    params: &mut BrotliEncoderParams,
) {
    let commands = &mut state.commands_.slice_mut()[..ncmd];
    tune(commands, params);
    let ring = &state.ringbuffer_;
    let data = &ring.data_mo.slice()[ring.buffer_index..];
    let mut bytes = Vec::with_capacity(num_literals);
    let mut codes = Vec::with_capacity(ncmd);
    let mut distances = Vec::with_capacity(ncmd);
    let mut pos = state.last_flush_pos_ as usize;
    for cmd in commands {
        let end = pos + cmd.insert_len_ as usize;
        bytes.extend((pos..end).map(|p| data[p & ring.mask_ as usize]));
        pos = end + cmd.copy_len() as usize;
        codes.push(cmd.cmd_prefix_);
        if dist(cmd) {
            distances.push(cmd.dist_prefix_ & 1023);
        }
    }
    let alloc = &mut state.m8;
    assign::<HistogramLiteral>(alloc, &mut mb.literal_split, &bytes, &LITERALS);
    assign::<HistogramCommand>(alloc, &mut mb.command_split, &codes, &COMMANDS);
    assign::<HistogramDistance>(alloc, &mut mb.distance_split, &distances, &DISTANCES);
    let lit = 64 * mb.literal_split.num_types;
    let dst = 4 * mb.distance_split.num_types;
    mb.literal_context_map_size = lit;
    mb.literal_context_map = alloc.alloc_cell(lit);
    mb.literal_histograms = alloc.alloc_cell(lit);
    mb.distance_context_map_size = dst;
    mb.distance_context_map = alloc.alloc_cell(dst);
    mb.distance_histograms = alloc.alloc_cell(dst);
    mb.command_histograms_size = mb.command_split.num_types;
    mb.command_histograms = alloc.alloc_cell(mb.command_histograms_size);
}
