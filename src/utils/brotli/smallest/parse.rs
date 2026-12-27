//! Quality-11 input blocks in a sliding window.
//! Use Brotli's public H10 index and dictionary with a local two-pass
//! shortest path. The index survives successive meta-blocks.
mod price;
mod scan;

use super::{BLOCK, Encoder};
use brotli::{
    Allocator, SliceWrapper, SliceWrapperMut,
    enc::{
        backward_references::{
            AnyHasher, UnionHasher, hash_to_binary_tree::InitializeH10, kDistanceCacheIndex,
            kDistanceCacheOffset,
        },
        command::{
            BrotliDistanceParams, Command, GetCopyLengthCode, GetInsertLengthCode,
            PrefixEncodeCopyDistance,
        },
        constants::{kCopyExtra, kInsExtra},
        static_dict::FindMatchLengthWithLimit,
    },
};
use price::Prices;
use scan::{Match, Matches};

// RFC 7932 limits the backward distance to (1 << WBITS) - 16.
// The ring has twice that window size, so data are still contiguous.
const HISTORY: usize = (1 << 22) - 16;
const LONG: usize = 325;
const NORMAL: u8 = 16;

#[derive(Clone, Copy, Default)]
struct Step {
    cost: f32,
    start: u32,
    copy: u32,
    distance: u32,
    recent: u32,
    short: u8,
    word: u8,
}

impl Step {
    fn distance_code(self) -> usize {
        if self.short == NORMAL {
            self.distance as usize + 15
        } else {
            self.short as usize
        }
    }

    fn command(self, end: usize, carry: usize, dist: &BrotliDistanceParams) -> Command {
        let copy = self.copy as usize;
        let length = if self.word == 0 {
            copy
        } else {
            self.word as usize
        };
        Command::new(
            dist,
            end - self.start as usize - copy + carry,
            copy,
            length,
            self.distance_code(),
        )
    }
}

#[derive(Clone, Copy, Default)]
struct Start {
    pos: usize,
    delta: f32,
    cache: [i32; 4],
}

fn cache(nodes: &[Step], end: usize, initial: &[i32]) -> [i32; 4] {
    let mut at = nodes[end].recent;
    let mut last = [0; 4];
    let mut count = 0;
    while at != 0 && count < 4 {
        let step = nodes[at as usize];
        last[count] = step.distance as i32;
        count += 1;
        at = nodes[step.start as usize].recent;
    }
    last[count..].copy_from_slice(&initial[..4 - count]);
    last
}

// RFC 7932, section 5. Each group combines eight insert codes with
// eight copy codes. Two additional groups reuse the last distance.
fn symbol(insert: usize, copy: usize, repeat: bool) -> usize {
    let group = if repeat && insert < 8 && copy < 16 {
        copy / 8
    } else {
        [[2, 3, 6], [4, 5, 8], [7, 9, 10]][insert / 8][copy / 8]
    };
    group * 64 + insert % 8 * 8 + copy % 8
}

struct Search<'a> {
    data: &'a [u8],
    origin: usize,
    mask: usize,
    prices: &'a Prices,
    nodes: &'a mut [Step],
    queue: [Start; 8],
    active: usize,
}

impl Search<'_> {
    fn enqueue(&mut self, i: usize, initial: &[i32]) {
        let delta = self.nodes[i].cost - self.prices.prefix[i];
        if delta > 0. {
            return;
        }
        let item = Start {
            pos: i,
            delta,
            cache: cache(self.nodes, i, initial),
        };
        // Newer candidates win ties. When full, evict the previous
        // tail before locating the new candidate's insertion point.
        self.active = (self.active + 1).min(8);
        let mut j = 0;
        while j + 1 < self.active && self.queue[j].delta < delta {
            j += 1;
        }
        self.queue.copy_within(j..self.active - 1, j + 1);
        self.queue[j] = item;
    }

    fn lower_bound(&self, i: usize) -> usize {
        let start = self.queue[0].pos;
        let p = self.prices;
        let mut cost = self.nodes[start].cost + p.minimum + (p.prefix[i] - p.prefix[start]);
        let mut len = 2;
        let mut next = 10;
        let mut width = 4;
        while i + len < self.nodes.len() && self.nodes[i + len].cost <= cost {
            len += 1;
            if len == next {
                cost += 1.;
                next += width;
                width *= 2;
            }
        }
        len
    }

    fn relax(&mut self, i: usize, found: &[Match]) -> usize {
        let min = self.lower_bound(i);
        let at = i + self.origin;
        let limit = self.nodes.len() - 1 - i;
        let cur = at & self.mask;
        let p = self.prices;
        let mut farthest = 0;
        for (rank, start) in self.queue[..self.active.min(5)].iter().enumerate() {
            let ins = GetInsertLengthCode(i - start.pos) as usize;
            let base = start.delta + kInsExtra[ins] as f32 + p.prefix[i];
            let mut visit =
                |len: usize, word: usize, distance: usize, short: u8, with_distance: f32| {
                    let copy = GetCopyLengthCode(if word == 0 { len } else { word }) as usize;
                    let sym = symbol(ins, copy, short == 0);
                    let cost = if sym < 128 { base } else { with_distance }
                        + kCopyExtra[copy] as f32
                        + p.commands[sym];
                    let end = i + len;
                    if cost < self.nodes[end].cost {
                        let recent = if short != 0 && distance <= at.min(HISTORY) {
                            end as u32
                        } else {
                            self.nodes[start.pos].recent
                        };
                        self.nodes[end] = Step {
                            cost,
                            start: start.pos as u32,
                            copy: len as u32,
                            distance: distance as u32,
                            recent,
                            short,
                            word: word as u8,
                        };
                        farthest = farthest.max(len);
                    }
                };
            let mut best = min - 1;
            for j in 0..16 {
                if best >= limit {
                    break;
                }
                let dist = start.cache[kDistanceCacheIndex[j] as usize]
                    + i32::from(kDistanceCacheOffset[j]);
                if dist <= 0 || dist as usize > at.min(HISTORY) {
                    continue;
                }
                let prev = (at - dist as usize) & self.mask;
                // A short code can use a previous byte at the end of the ring,
                // but the lookahead byte used to test it must not wrap.
                if prev + best > self.mask || self.data[prev + best] != self.data[cur + best] {
                    continue;
                }
                let n = FindMatchLengthWithLimit(&self.data[prev..], &self.data[cur..], limit);
                for len in best + 1..=n {
                    visit(len, 0, dist as usize, j as u8, base + p.distances[j]);
                }
                best = best.max(n);
            }
            if rank >= 2 {
                continue;
            }
            let mut len = min;
            for &m in found {
                let dist = m.distance as usize;
                let mut prefix = 0;
                PrefixEncodeCopyDistance(dist + 15, 0, 0, &mut prefix, &mut 0);
                let cost = base + (prefix >> 10) as f32 + p.distances[(prefix & 1023) as usize];
                if dist > at.min(HISTORY) || m.len() > LONG {
                    len = len.max(m.len());
                }
                while len <= m.len() {
                    visit(len, m.code(), dist, NORMAL, cost);
                    len += 1;
                }
            }
        }
        farthest
    }

    fn run(&mut self, matches: &Matches, initial: &[i32]) -> usize {
        self.nodes.fill(Step {
            cost: f32::INFINITY,
            ..Step::default()
        });
        self.nodes[0].cost = 0.;
        let mut next = 0;
        for (i, found) in matches
            .positions()
            .take(self.nodes.len().saturating_sub(4))
            .enumerate()
        {
            self.enqueue(i, initial);
            if i >= next {
                let max = self.relax(i, found);
                if max >= 16384 {
                    next = i + max;
                }
                if let [only] = found
                    && only.len() > LONG
                {
                    next = next.max(i + only.len());
                }
            }
        }
        self.nodes.iter().rposition(|s| s.cost.is_finite()).unwrap()
    }
}

// A copy may run to the end of one block and continue at the start of
// the next. A dictionary reference cannot extend into subsequent input.
fn extend(
    last: &mut Command,
    dist: &BrotliDistanceParams,
    offset: usize,
    data: &[u8],
    at: usize,
    mask: usize,
    rest: usize,
) -> usize {
    let code = last.restore_distance_code(dist) as usize;
    let len = last.copy_len() as usize;
    if offset > (at - len).min(HISTORY) || (code >= 16 && code != offset + 15) {
        return 0;
    }
    let extra = FindMatchLengthWithLimit(&data[(at - offset) & mask..], &data[at & mask..], rest);
    if extra > 0 {
        last.init(
            dist,
            last.insert_len_ as usize,
            len + extra,
            len + extra,
            code,
        );
    }
    extra
}

// H10 keys are 32-bit positions. Alternate between the second and third
// GiB once the first three are past, keeping the ring index invariant.
fn position(offset: u64) -> usize {
    let high = offset >> 30;
    if high < 3 {
        return offset as usize;
    }
    (((1 + ((high - 1) & 1)) << 30) | (offset & ((1 << 30) - 1))) as usize
}
pub(super) fn block(state: &mut Encoder) {
    let mut origin = position(state.last_processed_pos_);
    let n = origin + (state.input_pos_ - state.last_processed_pos_) as usize;
    let ring = &state.ringbuffer_;
    let data = &ring.data_mo.slice()[ring.buffer_index..];
    let mask = ring.mask_ as usize;
    if origin == 0 || (origin == 1 << 30 && state.last_processed_pos_ > 1 << 30) {
        state.params.hasher.type_ = 10;
        // A partial first input block is necessarily the last one. No
        // further byte can reference a tree position beyond this input.
        state.hasher_ = UnionHasher::H10(InitializeH10(
            &mut state.m8,
            n < BLOCK,
            &state.params,
            None,
            n,
        ));
    }
    let UnionHasher::H10(tree) = &mut state.hasher_ else {
        unreachable!("quality 11 uses H10")
    };
    let params = &state.params.dist;
    debug_assert_eq!(
        (
            params.distance_postfix_bits,
            params.num_direct_distance_codes
        ),
        (0, 0)
    );
    let previous = state.num_commands_;
    let carry = state.last_insert_len_;
    if origin > 0 {
        // The last fully indexed position was origin - lookahead.
        // Re-inserting it would replace its own older subtree.
        if n - origin >= tree.HashTypeLength() - 1 {
            let start = origin + 1 - tree.StoreLookahead();
            for i in start..origin.min(start + (n - origin)) {
                // At the join, reserve space for the fragment from the next block.
                let max_back = HISTORY + 15 - (origin - i).max(15);
                brotli::enc::backward_references::hash_to_binary_tree::StoreAndFindMatchesH10(
                    tree,
                    data,
                    i,
                    mask,
                    None,
                    tree.StoreLookahead(),
                    max_back,
                    &mut 0,
                    &mut [],
                );
            }
        }
        if previous > 0 && carry == 0 {
            let last = &mut state.commands_.slice_mut()[previous - 1];
            origin += extend(
                last,
                params,
                state.dist_cache_[0] as usize,
                data,
                origin,
                mask,
                n - origin,
            );
        }
    }
    state.last_processed_pos_ = state.input_pos_;
    if origin == n {
        return;
    }
    let found = Matches::scan(tree, data, origin, n, mask, params.max_distance);
    let mut prices = Prices::first(
        &data[origin & mask..][..n - origin],
        params.alphabet_size as usize,
    );
    let mut nodes = vec![Step::default(); n - origin + 1];
    let mut commands = Vec::new();
    for pass in 0..2 {
        let end = Search {
            data,
            origin,
            mask,
            prices: &prices,
            nodes: &mut nodes,
            queue: [Start::default(); 8],
            active: 0,
        }
        .run(&found, &state.dist_cache_);
        commands.clear();
        let mut pos = end;
        while pos > 0 {
            let step = nodes[pos];
            let pending = if step.start == 0 { carry } else { 0 };
            commands.push(step.command(pos, pending, params));
            pos = step.start as usize;
        }
        commands.reverse();
        if pass == 0 {
            prices.refine(data, origin, mask, carry, &commands);
        } else {
            let recent = cache(&nodes, end, &state.dist_cache_);
            state.dist_cache_[..4].copy_from_slice(&recent);
            state.last_insert_len_ = n - origin - end + if end == 0 { carry } else { 0 };
        }
    }
    state.num_literals_ += commands
        .iter()
        .map(|cmd| cmd.insert_len_ as usize)
        .sum::<usize>();
    state.num_commands_ += commands.len();
    // Reserve room for the insert-only command when the stream ends.
    if state.num_commands_ >= state.cmd_alloc_size_ {
        state.cmd_alloc_size_ = (state.num_commands_ + 1).max(2 * state.cmd_alloc_size_);
        let old = std::mem::replace(
            &mut state.commands_,
            state.m8.alloc_cell(state.cmd_alloc_size_),
        );
        state.commands_.slice_mut()[..previous].copy_from_slice(&old.slice()[..previous]);
    }
    state.commands_.slice_mut()[previous..state.num_commands_].copy_from_slice(&commands);
}
