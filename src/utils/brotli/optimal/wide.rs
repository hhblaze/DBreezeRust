//! Quality-4 block splitting and emission for large symbol streams.
//!
//! brotli 8.0.4 narrows a u32 histogram count to u16 before taking its
//! logarithm. Its private writer cannot take a precomputed split. Use
//! the public Huffman primitives and RFC 7932's simple context maps.
//! This path assumes lgwin=22, no postfix or direct distance codes,
//! and a single literal context per type. Other levels stay in brotli.
use super::super::codes::{Bits, Channel, Span, Split, dist, extra};
use super::{Command, Encoder, RING, ring};

// An alphabet's total can exceed the range of one u16. In particular,
// a literal run and a repeated command can each reach this limit.
fn cost(hist: &[u32]) -> f64 {
    let mut total = 0u32;
    let mut sum = 0.0;
    for &n in hist {
        total += n;
        if n > 1 {
            sum -= n as f64 * f64::from(n).log2();
        }
    }
    (sum + total as f64 * f64::from(total.max(1)).log2()).max(total as f64)
}
fn split(
    mut symbols: impl Iterator<Item = usize>,
    alphabet: usize,
    minimum: usize,
    threshold: f64,
) -> Split {
    // Each batch may extend the current type, return to the preceding
    // type, or begin a new one. After the second consecutive merge,
    // increase the next batch by one minimum size.
    let mut spans: Vec<Span> = Vec::new();
    let mut hist: Vec<Vec<u32>> = Vec::new();
    let mut recent = [0usize; 2];
    let mut previous = [0.0; 2];
    let mut size = minimum;
    let mut merged = 0;
    let mut batch = vec![0; alphabet];
    let mut combine = vec![0; alphabet];
    loop {
        let mut n = 0;
        for s in symbols.by_ref().take(size) {
            batch[s] += 1;
            n += 1;
        }
        let done = n < size;
        let len = n.max(minimum);
        let entropy = cost(&batch);
        let mut delta = [0.0; 2];
        let mut joined = [0.0; 2];
        if !hist.is_empty() {
            for j in 0..2 {
                for ((dest, a), b) in combine.iter_mut().zip(&batch).zip(&hist[recent[j]]) {
                    *dest = *a + *b;
                }
                joined[j] = cost(&combine);
                delta[j] = joined[j] - entropy - previous[j];
            }
        }
        if hist.is_empty() || (hist.len() < 256 && delta[0] > threshold && delta[1] > threshold) {
            recent = [hist.len(), recent[0]];
            previous = [
                entropy,
                if hist.is_empty() {
                    entropy
                } else {
                    previous[0]
                },
            ];
            hist.push(batch.clone());
            spans.push(Span {
                kind: recent[0],
                len,
            });
            size = minimum;
            merged = 0;
        } else {
            let back = usize::from(delta[1] < delta[0] - 20.0);
            if back == 1 {
                recent.swap(0, 1);
                previous.swap(0, 1);
                spans.push(Span {
                    kind: recent[0],
                    len,
                });
                size = minimum;
                merged = 0;
            } else {
                spans.last_mut().unwrap().len += len;
                merged += 1;
                if merged > 1 {
                    size += minimum
                }
            }
            previous[0] = joined[back];
            if hist.len() == 1 {
                previous[1] = previous[0];
            }
            for (dest, value) in hist[recent[0]].iter_mut().zip(&batch) {
                *dest += *value;
            }
        }
        // A final empty batch also provides the minimum trailing padding.
        if done {
            break;
        }
        batch.fill(0);
    }
    Split { spans, hist }
}
fn write(state: &Encoder, commands: &[Command], last: bool) -> Bits {
    let start = state.last_flush_pos_ as usize;
    let n = (state.input_pos_ - state.last_flush_pos_) as usize;
    let bytes = ring(state);
    let mut out = Bits {
        buf: vec![0; n + 4096],
        pos: state.last_bytes_bits_ as usize,
    };
    out.buf[..2].copy_from_slice(&state.last_bytes_.to_le_bytes());
    out.add(if last { 2 } else { 1 }, last as usize);
    let width = if n <= 65536 {
        16
    } else if n <= 1048576 {
        20
    } else {
        24
    };
    out.add(2, width / 4 - 4);
    out.add(width, n - 1);
    if !last {
        out.add(1, 0);
    }
    let mut p = start;
    let literals = commands.iter().flat_map(|c| {
        let first = p;
        p += c.insert_len_ as usize;
        let range = first..p;
        p += c.copy_len() as usize;
        range.map(|pos| bytes[pos & (RING - 1)] as usize)
    });
    let mut lit = Channel::new(split(literals, 256, 512, 400.0), &mut out);
    let mut cmd = Channel::new(
        split(
            commands.iter().map(|c| c.cmd_prefix_ as usize),
            704,
            1024,
            500.0,
        ),
        &mut out,
    );
    let mut dst = Channel::new(
        split(
            commands
                .iter()
                .filter(|c| dist(c))
                .map(|c| c.dist_prefix_ as usize & 1023),
            64,
            512,
            100.0,
        ),
        &mut out,
    );
    out.add(6, 0);
    for _ in &lit.split.hist {
        out.add(2, 2);
    }
    out.context(lit.split.hist.len(), 5);
    out.context(dst.split.hist.len(), 1);
    lit.trees(&mut out);
    cmd.trees(&mut out);
    dst.trees(&mut out);
    let mut pos = start;
    for c in commands {
        cmd.put(&mut out, c.cmd_prefix_ as usize);
        extra(c, &mut out);
        for _ in 0..c.insert_len_ {
            lit.put(&mut out, bytes[pos & (RING - 1)] as usize);
            pos += 1;
        }
        pos += c.copy_len() as usize;
        if dist(c) {
            dst.put(&mut out, c.dist_prefix_ as usize & 1023);
            out.add(c.dist_prefix_ as usize >> 10, c.dist_extra_ as usize);
        }
    }
    assert_eq!(pos - start, n);
    if last {
        out.pos = out.pos.next_multiple_of(8);
    }
    out
}
pub(super) fn try_emit(
    state: &mut Encoder,
    commands: &mut Vec<Command>,
    last: bool,
) -> Option<usize> {
    let n = (state.input_pos_ - state.last_flush_pos_) as usize;
    let literals = state.num_literals_ + state.last_insert_len_;
    // Retain the compact stock encoder below the 16-bit count boundary.
    if literals.max(commands.len() + 1) < 65536 {
        return None;
    }
    // Incompressible data should take the encoder's uncompressed path.
    if commands.len() + usize::from(state.last_insert_len_ > 0) < (n >> 8) + 2
        && literals * 100 > 99 * n
    {
        let mut sample = [0u32; 256];
        let data = ring(state);
        for i in (0..n).step_by(13) {
            sample[data[(state.last_flush_pos_ as usize + i) & (RING - 1)] as usize] += 1;
        }
        if cost(&sample) > n as f64 * 7.92 / 13.0 {
            return None;
        }
    }
    if state.last_insert_len_ != 0 {
        let mut c = Command::default();
        c.init_insert(state.last_insert_len_);
        commands.push(c);
    }
    let out = write(state, commands, last);
    if state.last_insert_len_ != 0 {
        commands.pop();
    }
    let size = out.pos / 8;
    if size > n + 4 {
        return None;
    }
    // A non-final block can end in the middle of a byte. Only publish
    // complete bytes and carry the low bits into either writer on the
    // next call. The ring and candidate slots remain valid.
    state.last_bytes_bits_ = (out.pos & 7) as u8;
    state.last_bytes_ = u16::from(out.buf[size]) & ((1 << state.last_bytes_bits_) - 1);
    state.storage_size_ = out.buf.len();
    state.storage_ = out.buf.into();
    state.last_processed_pos_ = state.input_pos_;
    state.last_flush_pos_ = state.input_pos_;
    state.prev_byte_ = ring(state)[(state.input_pos_ as usize - 1) & (RING - 1)];
    state.prev_byte2_ = ring(state)[(state.input_pos_ as usize - 2) & (RING - 1)];
    state
        .saved_dist_cache_
        .copy_from_slice(&state.dist_cache_[..4]);
    state.last_insert_len_ = 0;
    state.num_literals_ = 0;
    state.num_commands_ = 0;
    commands.clear();
    Some(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entropy_preserves_high_bits() {
        for n in [65535u32, 65536, 65537, 1 << 20] {
            let value = cost(&[n, n, n, n]);
            assert!((value - 8.0 * f64::from(n)).abs() < 1e-6);
            assert_eq!(cost(&[0, n]), f64::from(n));
        }
    }

    #[test]
    fn greedy_split_can_return_to_a_previous_type() {
        let symbols = (0..3).flat_map(|i| (0..1024).map(move |j| (i % 2) * 16 + j % 16));
        let parts = split(symbols, 256, 512, 400.0);
        let ids: Vec<_> = parts.spans.iter().map(|s| s.kind).collect();
        assert_eq!(ids, [0, 1, 0]);
        assert_eq!(parts.hist[0][0], 128);
        assert_eq!(parts.hist[1][16], 64);
    }
}
