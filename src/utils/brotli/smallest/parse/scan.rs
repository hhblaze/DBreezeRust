//! Candidate copies for a block wholly inside the sliding window.
use super::{HISTORY, LONG};
use brotli::enc::{
    StandardAlloc,
    backward_references::{
        AnyHasher,
        hash_to_binary_tree::{
            BackwardMatch, H10, H10Buckets, H10DefaultParams, StoreAndFindMatchesH10,
        },
        kInvalidMatch,
    },
    static_dict::{
        BrotliFindAllStaticDictionaryMatches, BrotliGetDictionary, FindMatchLengthWithLimit,
    },
};
type Tree = H10<StandardAlloc, H10Buckets<StandardAlloc>, H10DefaultParams>;

#[derive(Clone, Copy)]
pub(super) struct Match {
    pub distance: u32,
    pub length: u32,
}
impl Match {
    pub fn len(self) -> usize {
        (self.length >> 5) as usize
    }
    pub fn code(self) -> usize {
        (self.length & 31) as usize
    }
}

pub(super) struct Matches {
    counts: Vec<u8>,
    entries: Vec<Match>,
}
impl Matches {
    pub fn scan(
        tree: &mut Tree,
        data: &[u8],
        start_pos: usize,
        n: usize,
        mask: usize,
        max_distance: usize,
    ) -> Self {
        let mut counts = vec![0; n - start_pos];
        let mut entries = Vec::with_capacity(n - start_pos);
        let mut i = start_pos;
        // A short scan adds at most two lengths. A tree search visits
        // at most 64 nodes, followed by at most 34 dictionary lengths.
        let mut tree_hits = [0; 64];
        let mut dictionary = [kInvalidMatch; 38];
        while i + 4 <= n {
            let start = entries.len();
            let rest = n - i;
            let cur = i & mask;
            let mut best = 1;
            for j in (i.saturating_sub(63).max(1)..i).rev() {
                let prev = j & mask;
                if data[prev..prev + 2] != data[cur..cur + 2] {
                    continue;
                }
                let len = FindMatchLengthWithLimit(&data[prev..], &data[cur..], rest);
                if len > best {
                    entries.push(Match {
                        distance: (i - j) as u32,
                        length: (len as u32) << 5,
                    });
                    best = len;
                    if best > 2 {
                        break;
                    }
                }
            }
            if best < rest {
                let used = StoreAndFindMatchesH10(
                    tree,
                    data,
                    i,
                    mask,
                    None,
                    rest,
                    i.min(HISTORY),
                    &mut best,
                    &mut tree_hits,
                );
                for &hit in &tree_hits[..used] {
                    let m = BackwardMatch(hit);
                    entries.push(Match {
                        distance: m.distance(),
                        length: m.length_and_code(),
                    });
                }
            }
            let min = (best + 1).max(4);
            if min <= 37 && min <= rest {
                dictionary.fill(kInvalidMatch);
                BrotliFindAllStaticDictionaryMatches(
                    BrotliGetDictionary(),
                    &data[cur..],
                    min,
                    rest,
                    &mut dictionary,
                );
                for (length, &id) in dictionary.iter().enumerate().take(rest + 1).skip(min) {
                    if id >= kInvalidMatch {
                        continue;
                    }
                    let distance = i.min(HISTORY) + 1 + (id >> 5) as usize;
                    if distance <= max_distance {
                        entries.push(Match {
                            distance: distance as u32,
                            length: ((length as u32) << 5) | (id & 31),
                        });
                    }
                }
            }
            if best > LONG {
                entries[start] = *entries.last().unwrap();
                entries.truncate(start + 1);
                counts[i - start_pos] = 1;
                let end = (i + best).min(n + 1 - tree.StoreLookahead());
                if i + 1 < end {
                    tree.StoreRange(data, mask, i + 1, end);
                }
                i += best;
            } else {
                counts[i - start_pos] = (entries.len() - start) as u8;
                i += 1;
            }
        }
        Self { counts, entries }
    }

    pub fn positions(&self) -> impl Iterator<Item = &[Match]> {
        let mut offset = 0;
        self.counts.iter().map(move |&count| {
            let start = offset;
            offset += count as usize;
            &self.entries[start..offset]
        })
    }
}
