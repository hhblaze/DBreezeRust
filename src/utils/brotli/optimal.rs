//! Quality 4 for arrays and incremental streams, using the .NET H4/H54 selection.
//! The .NET encoder uses four candidates eight slots apart and only
//! indexes the last four periods of a long periodic match.
//!
//! This uses the brotli 8.0.4 public encoder state and its match
//! scorer, static dictionary, block writer and Huffman encoder. When
//! a histogram counter can exceed u16, wide handles the block split
//! and writes the quality-4 codes with the same public primitives. No
//! native code or changes to the dependency are required.
//! See _docs/okf/utility-compatibility.md for size and version bounds.
mod wide;
use super::{CancellationToken, Result, check, write_chunk};
use brotli::{
    Allocator, SliceWrapper, SliceWrapperMut,
    enc::{
        StandardAlloc,
        backward_references::{
            AnyHasher, BasicHashComputer, BasicHasher, H4Sub, H9Opts, H54Sub, HasherSearchResult,
            Struct1, UnionHasher,
        },
        command::{Command, ComputeDistanceCode},
        dictionary_hash::kStaticDictionaryHash,
        encode::BrotliEncoderStateStruct,
        static_dict::BrotliGetDictionary,
    },
};
use std::io::{self, Read, Write};
const RING: usize = 1 << 23;
const MAX_BACKWARD: usize = (1 << 22) - 16;
const SYMBOL_LIMIT: usize = RING / 8;
const REBASE: usize = 1 << 30;
const BLOCK: usize = 1 << 16;
// H4 indexes the low five bytes of a little-endian window. At the
// size-hint threshold an array can switch to a different matcher.
pub(super) const LIMIT: usize = 1 << 20;
const BASE: u64 = 30 * 8 * 8 + 100;
type Encoder = BrotliEncoderStateStruct<StandardAlloc>;

// Gather the four slots into the contiguous view the Rust scoring
// routine expects. Keep its dictionary state across all input blocks.
struct Candidates([u32; 4], bool);
impl SliceWrapper<u32> for Candidates {
    fn slice(&self) -> &[u32] {
        &self.0
    }
}
impl SliceWrapperMut<u32> for Candidates {
    fn slice_mut(&mut self) -> &mut [u32] {
        &mut self.0
    }
}
impl BasicHashComputer for Candidates {
    fn HashBytes(&self, _: &[u8]) -> u32 {
        0
    }
    fn BUCKET_BITS(&self) -> i32 {
        2
    }
    fn USE_DICTIONARY(&self) -> i32 {
        i32::from(!self.1)
    }
    fn BUCKET_SWEEP(&self) -> i32 {
        4
    }
}

struct Positions {
    slots: <StandardAlloc as Allocator<u32>>::AllocatedMemory,
    mask: usize,
    scores: BasicHasher<Candidates>,
}
impl Positions {
    fn new(encoder: &Encoder) -> Self {
        let params = encoder.params.hasher;
        let wide = encoder.params.size_hint >= LIMIT;
        let buckets = if wide { 1 << 20 } else { 1 << 17 };
        Self {
            // Include the eight extra slots required by the writer's hash storage.
            slots: vec![0; buckets + 8].into(),
            mask: buckets - 1,
            scores: BasicHasher {
                buckets_: Candidates([0; 4], wide),
                h9_opts: H9Opts::new(&params),
                GetHasherCommon: Struct1 {
                    params,
                    is_prepared_: 1,
                    dict_num_lookups: 0,
                    dict_num_matches: 0,
                },
            },
        }
    }
    fn hash(&self, state: &Encoder, p: usize) -> usize {
        let bytes = ring(state);
        let index = p & (RING - 1);
        let window = u64::from_le_bytes(bytes[index..index + 8].try_into().unwrap());
        // H54 indexes seven bytes instead of five. In both cases each
        // bucket has four candidates distributed eight positions apart.
        let (shift, discard) = if self.scores.buckets_.1 {
            (8, 44)
        } else {
            (24, 47)
        };
        ((window << shift).wrapping_mul(0x1e35_a7bd_1e35_a7bd) >> discard) as usize
    }
    fn remember(&mut self, state: &Encoder, p: usize) {
        let key = self.hash(state, p);
        self.slots.slice_mut()[(key + (p & 24)) & self.mask] = p as u32;
    }
    fn best(
        &mut self,
        end: usize,
        p: usize,
        skip: usize,
        state: &Encoder,
    ) -> Option<HasherSearchResult> {
        let key = self.hash(state, p);
        for (i, candidate) in self.scores.buckets_.0.iter_mut().enumerate() {
            *candidate = self.slots.slice()[(key + 8 * i) & self.mask];
        }
        self.slots.slice_mut()[(key + (p & 24)) & self.mask] = p as u32;
        let mut result = HasherSearchResult {
            len: skip,
            len_x_code: 0,
            distance: 0,
            score: BASE,
        };
        // The scorer looks one byte past a full match. Read from the
        // encoder's padded ring, never beyond the caller's input.
        let ring = ring(state);
        self.scores
            .FindLongestMatch(
                Some(BrotliGetDictionary()),
                &kStaticDictionaryHash,
                ring,
                RING - 1,
                None,
                &state.dist_cache_,
                p,
                end - p,
                p.min(MAX_BACKWARD),
                0,
                state.params.dist.max_distance,
                &mut result,
            )
            .then_some(result)
    }
}

fn ring(state: &Encoder) -> &[u8] {
    &state.ringbuffer_.data_mo.slice()[state.ringbuffer_.buffer_index..]
}

// Complete a match that ends precisely on a 64 KiB boundary. A
// dictionary reference cannot extend into the next input block.
fn extend(state: &Encoder, cmd: &mut Command, limit: usize, pos: usize) -> usize {
    let code = cmd.restore_distance_code(&state.params.dist) as usize;
    let dist = state.dist_cache_[0] as usize;
    let old = cmd.copy_len() as usize;
    if dist > pos - old || (code >= 16 && code != dist + 15) {
        return pos;
    }
    let mut end = pos;
    let src = ring(state);
    while end < limit && src[end & (RING - 1)] == src[(end - dist) & (RING - 1)] {
        end += 1;
    }
    if end != pos {
        let len = old + (end - pos);
        *cmd = Command::new(
            &state.params.dist,
            cmd.insert_len_ as usize,
            len,
            len + (cmd.copy_len_ >> 25) as usize,
            code,
        );
    }
    end
}

fn block(
    state: &mut Encoder,
    table: &mut Positions,
    cmds: &mut Vec<Command>,
    end: usize,
    mut p: usize,
) {
    if p > 0 && end - p >= 7 {
        for pos in p - 3..p {
            table.remember(state, pos);
        }
    }
    if state.last_insert_len_ == 0
        && let Some(last) = cmds.last_mut()
    {
        p = extend(state, last, end, p);
    }
    let mut literal_start = p;
    let mut sparse = p + 64;
    while p + 8 < end {
        let Some(mut found) = table.best(end, p, 0, state) else {
            p += 1;
            if p > sparse {
                let step = if p > sparse + 256 { 4 } else { 2 };
                let stop = (p + 4 * step).min(end - 7);
                while p < stop {
                    table.remember(state, p);
                    p += step;
                }
            }
            continue;
        };
        // Postpone a match only when the score pays for an extra
        // literal. At most four successive advances are allowed.
        for _ in 0..4 {
            if p + 9 > end {
                break;
            }
            let Some(other) = table.best(end, p + 1, found.len - 1, state) else {
                break;
            };
            if other.score < found.score + 175 {
                break;
            }
            p += 1;
            found = other;
        }
        let max = p.min(MAX_BACKWARD);
        let code = ComputeDistanceCode(found.distance, max, &state.dist_cache_);
        if found.distance <= max && code != 0 {
            state.dist_cache_.copy_within(0..3, 1);
            state.dist_cache_[0] = found.distance as i32;
        }
        let insert = state.last_insert_len_ + p - literal_start;
        state.last_insert_len_ = 0;
        state.num_literals_ += insert;
        cmds.push(Command::new(
            &state.params.dist,
            insert,
            found.len,
            found.len ^ found.len_x_code,
            code,
        ));
        let next = p + found.len;
        let start = if found.distance < found.len / 4 {
            next - 4 * found.distance
        } else {
            p + 2
        };
        for pos in start..next.min(end - 7) {
            table.remember(state, pos);
        }
        sparse = next + found.len + 64;
        p = next;
        literal_start = p;
    }
    state.last_insert_len_ += end - literal_start;
}

fn new_encoder(size_hint: usize, compact: bool) -> Result<Encoder> {
    let mut state = Encoder::new(StandardAlloc::default());
    state.params.quality = 4;
    state.params.lgwin = 22;
    state.params.size_hint = size_hint;
    let size = if compact { LIMIT } else { BLOCK };
    state.params.lgblock = size.ilog2() as i32;
    check(
        state.input_block_size() == size && state.ringbuffer_.mask_ as usize == RING - 1,
        "unexpected Brotli encoder block size",
    )?;
    Ok(state)
}

// The writer needs one spare command for trailing literals. All input
// already has an associated match or run. Lend it our slot allocation
// and recover it after each meta-block, preserving the match history.
fn emit(
    state: &mut Encoder,
    table: &mut Positions,
    commands: &mut Vec<Command>,
    last: bool,
) -> Result<usize> {
    if let Some(size) = wide::try_emit(state, commands, last) {
        return Ok(size);
    }
    state.num_commands_ = commands.len();
    commands.push(Command::default());
    state.cmd_alloc_size_ = commands.len();
    state.commands_ = std::mem::take(commands).into();
    state.last_processed_pos_ = state.input_pos_;
    let slots = std::mem::take(&mut table.slots);
    let common = table.scores.GetHasherCommon.clone();
    let opts = table.scores.h9_opts;
    state.hasher_ = if table.scores.buckets_.1 {
        UnionHasher::H54(BasicHasher {
            buckets_: H54Sub { buckets_: slots },
            GetHasherCommon: common,
            h9_opts: opts,
        })
    } else {
        UnionHasher::H4(BasicHasher {
            buckets_: H4Sub { buckets_: slots },
            GetHasherCommon: common,
            h9_opts: opts,
        })
    };
    let mut n = 0;
    let mut output = &mut [][..];
    check(
        state.write_data(
            i32::from(last),
            i32::from(!last),
            &mut n,
            &mut output,
            &mut |_, _, _, _| {},
        ),
        "failed to emit Brotli block",
    )?;
    table.slots = match std::mem::replace(&mut state.hasher_, UnionHasher::Uninit) {
        UnionHasher::H54(h) => h.buckets_.buckets_,
        UnionHasher::H4(h) => h.buckets_.buckets_,
        _ => return Err(io::Error::other("Brotli hash state changed")),
    };
    state.commands_ = Default::default();
    state.cmd_alloc_size_ = 0;
    Ok(n)
}

pub(super) fn compress(mut data: &[u8], cancel: &CancellationToken) -> Result<Vec<u8>> {
    cancel.check()?;
    if data.len() >= LIMIT {
        let mut out = Vec::new();
        let size_hint = data.len();
        encode(&mut data, &mut out, size_hint, cancel)?;
        return Ok(out);
    }
    // A single short array can use the encoder's compact input storage.
    let mut state = new_encoder(data.len(), true)?;
    state.copy_input_to_ring_buffer(data.len(), data);
    let mut table = Positions::new(&state);
    let mut commands = Vec::new();
    for (i, chunk) in data.chunks(BLOCK).enumerate() {
        cancel.check()?;
        let start = i * BLOCK;
        let end = start + chunk.len();
        // Match selection may inspect one byte beyond a complete hit.
        // Give it the same zero padding as a single incremental write.
        let after = state.ringbuffer_.buffer_index + end;
        state.ringbuffer_.data_mo.slice_mut()[after] = 0;
        block(&mut state, &mut table, &mut commands, end, start);
        if let Some(&next) = data.get(end) {
            state.ringbuffer_.data_mo.slice_mut()[after] = next;
        }
    }
    cancel.check()?;
    let n = emit(&mut state, &mut table, &mut commands, true)?;
    cancel.check()?;
    Ok(state.storage_.slice()[..n].to_vec())
}

pub(super) fn encode(
    src: &mut impl Read,
    dst: &mut impl Write,
    size_hint: usize,
    cancel: &CancellationToken,
) -> Result<u64> {
    let mut state = new_encoder(size_hint, false)?;
    let mut table = Positions::new(&state);
    let mut commands = Vec::new();
    let mut buf = vec![0; BLOCK];
    let mut pos = 0;
    let mut total = 0u64;
    loop {
        let mut filled = 0;
        while filled < BLOCK {
            cancel.check()?;
            let result = src.read(&mut buf[filled..]);
            cancel.check()?;
            let n = match result {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                other => other?,
            };
            check(n <= BLOCK - filled, "invalid Brotli stream read count")?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        let last = filled < BLOCK;
        if filled > 0 {
            // Shift old references by a whole number of ring turns before
            // the u32 position would overflow. Only the last window is live.
            if pos == 2 * REBASE {
                for s in table.slots.slice_mut() {
                    *s = s.saturating_sub(REBASE as u32);
                }
                pos -= REBASE;
            }
            state.copy_input_to_ring_buffer(filled, &buf[..filled]);
            block(&mut state, &mut table, &mut commands, pos + filled, pos);
            pos += filled;
        }
        // Close before the next block would wrap the history ring.
        // Count only completed runs of literals, as the unfinished run
        // belongs to the next copy command until the final flush.
        if last
            || state.input_pos_ - state.last_flush_pos_ >= RING as u64
            || state.num_literals_ >= SYMBOL_LIMIT
            || commands.len() >= SYMBOL_LIMIT
        {
            cancel.check()?;
            let n = emit(&mut state, &mut table, &mut commands, last)?;
            for part in state.storage_.slice()[..n].chunks(BLOCK) {
                write_chunk(dst, part, cancel)?;
            }
            total += n as u64;
        }
        if last {
            break;
        }
    }
    cancel.check()?;
    dst.flush()?;
    Ok(total)
}
