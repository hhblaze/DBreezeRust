//! Quality 11 with the .NET high-quality split and literal context map.
//! Use Brotli's public match index, dictionary, and Huffman tables.
//! Its private bit writer does not accept a precomputed context map.
mod merge;
mod parse;
mod partition;
mod remap;
use super::{
    CancellationToken, Result, check,
    codes::{Bits, Channel, Code, Span, Split, dist, extra},
    write_chunk,
};
use brotli::{
    SliceWrapper, SliceWrapperMut,
    enc::{
        StandardAlloc,
        block_split::BlockSplit,
        brotli_bit_stream::MetaBlockSplit,
        encode::BrotliEncoderStateStruct,
        histogram::{Context, ContextType},
        metablock::BrotliOptimizeHistograms,
    },
};
use std::io::{self, Read, Write};
type Encoder = BrotliEncoderStateStruct<StandardAlloc>;
type Meta = MetaBlockSplit<StandardAlloc>;
const BLOCK: usize = 1 << 18;

// RFC 7932, section 7.3. Apply move-to-front first, then replace runs
// of zeros with a prefix and up to six extra bits.
fn context_map(out: &mut Bits, map: &[u32], count: usize) {
    out.count(count);
    if count == 1 {
        return;
    }
    let mut order: Vec<u32> = (0..count as u32).collect();
    let mut indices = Vec::with_capacity(map.len());
    let mut run = 0usize;
    let mut longest = 1;
    for &id in map {
        let rank = order.iter().position(|&x| x == id).unwrap();
        indices.push(rank);
        if rank == 0 {
            run += 1;
            longest = longest.max(run);
        } else {
            order[..=rank].rotate_right(1);
            run = 0;
        }
    }
    let prefix = (longest.ilog2() as usize).min(6);
    out.add(1, usize::from(prefix > 0));
    if prefix > 0 {
        out.add(4, prefix - 1);
    }
    let mut codes = Vec::with_capacity(map.len());
    let mut hist = vec![0; count + prefix];
    for group in indices.chunk_by(|&a, &b| a == 0 && b == 0) {
        if group[0] != 0 {
            let code = group[0] + prefix;
            hist[code] += 1;
            codes.push((code, 0, 0));
        } else {
            let mut left = group.len();
            while left != 0 {
                let size = left.min((2 << prefix) - 1);
                let width = size.ilog2() as usize;
                hist[width] += 1;
                codes.push((width, width, size - (1 << width)));
                left -= size;
            }
        }
    }
    let tree = Code::build(out, &hist);
    for (symbol, width, bits) in codes {
        tree.put(out, symbol);
        out.add(width, bits);
    }
    out.add(1, 1);
}

fn channel(split: &BlockSplit<StandardAlloc>, out: &mut Bits) -> Channel {
    let spans = split
        .types
        .slice()
        .iter()
        .zip(split.lengths.slice())
        .take(split.num_blocks)
        .map(|(&kind, &len)| Span {
            kind: kind as usize,
            len: len as usize,
        })
        .collect();
    Channel::with_types(
        Split {
            spans,
            hist: Vec::new(),
        },
        split.num_types,
        out,
    )
}
fn trees<H: SliceWrapper<u32>>(dst: &mut Channel, hist: &[H], width: usize, out: &mut Bits) {
    for h in hist {
        dst.codes.push(Code::build(out, &h.slice()[..width]));
    }
}

// UTF-8 bytes must cover more than three quarters of the input.
// A zero byte is binary, and a surrogate encoded as a three-byte
// sequence counts as text in the reference context selector.
fn context_mode(data: &[u8]) -> ContextType {
    let mut i = 0;
    let mut binary = 0;
    while i < data.len() {
        let ch = data[i];
        let n = match ch {
            1..=127 => 1,
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 0,
        };
        if n > 0
            && i + n <= data.len()
            && (n == 1
                || (data[i + 1..i + n].iter().all(|v| v & 0xc0 == 0x80)
                    && !(ch == 0xe0 && data[i + 1] < 0xa0
                        || ch == 0xf0 && data[i + 1] < 0x90
                        || ch == 0xf4 && data[i + 1] >= 0x90)))
        {
            i += n;
        } else {
            binary += 1;
            i += 1;
        }
    }
    if binary * 4 < data.len() {
        ContextType::CONTEXT_UTF8
    } else {
        ContextType::CONTEXT_SIGNED
    }
}

fn payload<'a>(state: &'a Encoder, wrapped: &'a [u8]) -> &'a [u8] {
    if !wrapped.is_empty() {
        return wrapped;
    }
    let ring = &state.ringbuffer_;
    let n = (state.input_pos_ - state.last_flush_pos_) as usize;
    let start = state.last_flush_pos_ as usize & ring.mask_ as usize;
    &ring.data_mo.slice()[ring.buffer_index + start..][..n]
}

// RFC 7932, section 9.2. A non-final compressed block has a
// separate uncompressed flag after its length.
fn write_compressed(
    state: &mut Encoder,
    wrapped: &[u8],
    last: bool,
    width: usize,
    mut out: Bits,
) -> Bits {
    let data = payload(state, wrapped);
    let n = data.len();
    let mode = context_mode(data);
    let literals = state.num_literals_ + state.last_insert_len_;
    let ncmd = state.num_commands_ + usize::from(state.last_insert_len_ != 0);
    if state.last_insert_len_ != 0 {
        state.commands_.slice_mut()[state.num_commands_].init_insert(state.last_insert_len_);
    }
    let mut mb = Meta::default();
    let mut params = state.params.clone();
    partition::build(state, &mut mb, ncmd, literals, &mut params);
    remap::refine(state, &mut mb, mode, ncmd);
    let distance_width = params.dist.alphabet_size as usize;
    BrotliOptimizeHistograms(distance_width, &mut mb);

    if last {
        out.add(2, 1);
    } else {
        out.add(1, 0);
    }
    out.add(2, width / 4 - 4);
    out.add(width, n - 1);
    if !last {
        out.add(1, 0);
    }
    let data = payload(state, wrapped);
    let mut lit = channel(&mb.literal_split, &mut out);
    let mut cmd = channel(&mb.command_split, &mut out);
    let mut dst = channel(&mb.distance_split, &mut out);
    let postfix = params.dist.distance_postfix_bits;
    out.add(2, postfix as usize);
    out.add(
        4,
        (params.dist.num_direct_distance_codes >> postfix) as usize,
    );
    for _ in 0..mb.literal_split.num_types {
        out.add(2, mode as usize);
    }
    let lit_map = mb.literal_context_map.slice();
    let dst_map = mb.distance_context_map.slice();
    context_map(&mut out, lit_map, mb.literal_histograms_size);
    context_map(&mut out, dst_map, mb.distance_histograms_size);
    trees(
        &mut lit,
        &mb.literal_histograms.slice()[..mb.literal_histograms_size],
        256,
        &mut out,
    );
    trees(
        &mut cmd,
        &mb.command_histograms.slice()[..mb.command_histograms_size],
        704,
        &mut out,
    );
    trees(
        &mut dst,
        &mb.distance_histograms.slice()[..mb.distance_histograms_size],
        distance_width,
        &mut out,
    );
    let mut pos = 0;
    for c in &state.commands_.slice()[..ncmd] {
        cmd.put(&mut out, c.cmd_prefix_ as usize);
        extra(c, &mut out);
        for _ in 0..c.insert_len_ {
            let prev = if pos > 0 {
                data[pos - 1]
            } else {
                state.prev_byte_
            };
            let prev2 = match pos {
                0 => state.prev_byte2_,
                1 => state.prev_byte_,
                _ => data[pos - 2],
            };
            let context = Context(prev, prev2, mode) as usize;
            let index = lit.next_type(&mut out) * 64 + context;
            lit.codes[lit_map[index] as usize].put(&mut out, data[pos] as usize);
            pos += 1;
        }
        pos += c.copy_len() as usize;
        if dist(c) {
            let index = dst.next_type(&mut out) * 4 + c.distance_context() as usize;
            dst.codes[dst_map[index] as usize].put(&mut out, c.dist_prefix_ as usize & 1023);
            out.add(c.dist_prefix_ as usize >> 10, c.dist_extra_ as usize);
        }
    }
    debug_assert_eq!(pos, n);

    out
}

// A meta-block contains complete input blocks and possibly a short
// final read. Only a wrapped meta-block needs a contiguous copy.
fn flush_block(state: &mut Encoder, last: bool) -> Vec<u8> {
    let n = (state.input_pos_ - state.last_flush_pos_) as usize;
    let ring = &state.ringbuffer_;
    let mask = ring.mask_ as usize;
    let start = state.last_flush_pos_ as usize & mask;
    let data = &ring.data_mo.slice()[ring.buffer_index..];
    let mut wrapped = Vec::new();
    if start + n > mask + 1 {
        wrapped.reserve_exact(n);
        wrapped.extend_from_slice(&data[start..=mask]);
        wrapped.extend_from_slice(&data[..n - (mask + 1 - start)]);
    }
    let payload_bytes = payload(state, &wrapped);
    let literals = state.num_literals_ + state.last_insert_len_;
    let ncmd = state.num_commands_ + usize::from(state.last_insert_len_ != 0);
    let mut store = false;
    if ncmd < (n >> 8) + 2 && literals * 100 > 99 * n {
        let mut sample = [0u32; 256];
        for &v in payload_bytes.iter().step_by(13) {
            sample[v as usize] += 1;
        }
        store = brotli::enc::bit_cost::BitsEntropy(&sample, 256) > (n as f32) * 7.92 / 13.;
    }
    let width = if n <= 65536 {
        16
    } else if n <= 1048576 {
        20
    } else {
        24
    };
    let mut out = Bits {
        buf: vec![0; if n == 0 { 4 } else { n + 4096 }],
        pos: state.last_bytes_bits_ as usize,
    };
    out.buf[..2].copy_from_slice(&state.last_bytes_.to_le_bytes());
    if n == 0 {
        debug_assert!(last);
        out.add(2, 3);
        out.buf.truncate(out.pos.div_ceil(8));
        return out.buf;
    }
    if !store {
        out = write_compressed(state, &wrapped, last, width, out);
        store = (out.pos + if last { 7 } else { 0 }) / 8 > n + 4;
    }
    let data = payload(state, &wrapped);
    let prev = if n >= 2 {
        data[n - 2]
    } else {
        state.prev_byte_
    };
    let recent = data[n - 1];
    if store {
        // Uncompressed data cannot reference or change the distance cache.
        out.pos = state.last_bytes_bits_ as usize;
        out.add(1, 0);
        out.add(2, width / 4 - 4);
        out.add(width, n - 1);
        out.add(1, 1);
        out.buf.truncate(out.pos.div_ceil(8));
        out.buf.extend_from_slice(data);
        if last {
            out.buf.push(3);
        }
        state.dist_cache_[..4].copy_from_slice(&state.saved_dist_cache_);
        state.last_bytes_ = 0;
        state.last_bytes_bits_ = 0;
    } else if last {
        out.buf.truncate(out.pos.div_ceil(8));
    } else {
        let complete = out.pos / 8;
        state.last_bytes_bits_ = (out.pos % 8) as u8;
        state.last_bytes_ = if state.last_bytes_bits_ == 0 {
            0
        } else {
            (out.buf[complete] as u16) & ((1 << state.last_bytes_bits_) - 1)
        };
        out.buf.truncate(complete);
    }
    state.prev_byte2_ = prev;
    state.prev_byte_ = recent;
    state
        .saved_dist_cache_
        .copy_from_slice(&state.dist_cache_[..4]);
    state.last_flush_pos_ = state.input_pos_;
    state.num_commands_ = 0;
    state.num_literals_ = 0;
    state.last_insert_len_ = 0;
    out.buf
}

pub(super) fn encode(
    src: &mut impl Read,
    dst: &mut impl Write,
    cancel: &CancellationToken,
) -> Result<u64> {
    let mut state = Encoder::new(StandardAlloc::default());
    state.params.quality = 11;
    state.params.lgwin = 22;
    check(
        state.input_block_size() == BLOCK,
        "unexpected Brotli encoder block size",
    )?;
    let mut buf = vec![0; BLOCK];
    let mut total = 0u64;
    let mut send = |data: &[u8]| -> Result<()> {
        for chunk in data.chunks(super::BUFFER) {
            write_chunk(dst, chunk, cancel)?;
        }
        total += data.len() as u64;
        Ok(())
    };
    loop {
        let mut filled = 0;
        while filled < BLOCK {
            cancel.check()?;
            let end = (filled + super::COPY_BUFFER).min(BLOCK);
            let n = match src.read(&mut buf[filled..end]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                other => other?,
            };
            check(n <= end - filled, "invalid Brotli stream read count")?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        cancel.check()?;
        if filled > 0 {
            state.copy_input_to_ring_buffer(filled, &buf[..filled]);
            parse::block(&mut state);
        }
        let last = filled < BLOCK;
        let ring_size = state.ringbuffer_.mask_ as usize + 1;
        let buffered = (state.input_pos_ - state.last_flush_pos_) as usize;
        if last
            || buffered + BLOCK > ring_size
            || state.num_literals_ >= ring_size / 8
            || state.num_commands_ >= ring_size / 8
        {
            cancel.check()?;
            send(&flush_block(&mut state, last))?;
        }
        if last {
            break;
        }
    }
    cancel.check()?;
    dst.flush()?;
    Ok(total)
}
