//! Canonical Huffman codes and length runs for the Windows .NET 8 encoder.
//! RFC 1951 defines the bit stream. Equal weights must also be resolved
//! consistently with the reference, which uses a binary heap with depth ties.

use super::Bits;

#[derive(Clone, Copy, Default)]
struct Node {
    weight: u32,
    depth: u16,
    parent: usize,
}

fn sink(heap: &mut [usize], tree: &[Node], at: usize) {
    let rank = |i: usize| {
        let node = tree[heap[i]];
        (node.weight, node.depth)
    };
    let mut path = at;
    let last = heap.len();
    let item = tree[heap[at]];
    let priority = (item.weight, item.depth);
    // Find the final location before shifting any indices.
    while path * 2 + 1 < last {
        let left = path * 2 + 1;
        let child = if left + 1 < last && rank(left + 1) <= rank(left) {
            left + 1
        } else {
            left
        };
        if priority <= rank(child) {
            break;
        }
        path = child;
    }
    while at != path {
        let child = path;
        path = (path - 1) / 2;
        heap.swap(at, child);
    }
}

/// Code lengths in symbol order. Reserve two leaves even for a
/// one-symbol alphabet. Padding symbols never contribute to the cost.
#[derive(Default)]
struct Scratch {
    heap: Vec<usize>,
    tree: Vec<Node>,
    order: Vec<usize>,
}
impl Scratch {
    fn lengths(&mut self, freq: &[u32], max: u8, widths: &mut Vec<u8>) {
        let Self { heap, tree, order } = self;
        heap.clear();
        tree.clear();
        order.clear();
        heap.extend(
            freq.iter()
                .enumerate()
                .filter_map(|(i, &n)| (n != 0).then_some(i)),
        );
        tree.reserve(freq.len() * 2);
        tree.extend(freq.iter().map(|&weight| Node {
            weight,
            ..Node::default()
        }));
        let mut used = heap.last().map_or(0, |i| i + 1);
        while heap.len() < 2 {
            let pad = if used < 3 {
                let n = used;
                used += 1;
                n
            } else {
                0
            };
            tree[pad].weight = 1;
            heap.push(pad);
        }
        for i in (0..heap.len() / 2).rev() {
            sink(heap, tree, i);
        }
        order.reserve(heap.len() * 2);
        while heap.len() > 1 {
            let a = heap.swap_remove(0);
            sink(heap, tree, 0);
            let b = heap[0];
            let index = tree.len();
            tree.push(Node {
                weight: tree[a].weight + tree[b].weight,
                depth: tree[a].depth.max(tree[b].depth) + 1,
                parent: 0,
            });
            tree[a].parent = index;
            tree[b].parent = index;
            order.extend([a, b]);
            heap[0] = index;
            sink(heap, tree, 0);
        }
        widths.clear();
        widths.resize(tree.len(), 0);
        let mut counts = [0usize; 16];
        let mut overflow = 0i32;
        for &i in order.iter().rev() {
            let bits = widths[tree[i].parent] + 1;
            if bits > max {
                overflow += 1;
            }
            widths[i] = bits.min(max);
            if i < used {
                counts[widths[i] as usize] += 1;
            }
        }
        widths.truncate(used);
        if overflow != 0 {
            let limit = max as usize;
            while overflow > 0 {
                let i = (1..limit).rev().find(|&n| counts[n] > 0).unwrap();
                counts[i] -= 1;
                counts[i + 1] += 2;
                counts[limit] -= 1;
                overflow -= 2;
            }
            let mut leaves = order.iter().copied().filter(|i| *i < used);
            for width in (1..=limit).rev() {
                for i in leaves.by_ref().take(counts[width]) {
                    widths[i] = width as u8;
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Book {
    widths: Vec<u8>,
    codes: Vec<u16>,
}
impl Book {
    pub fn from_widths(widths: Vec<u8>) -> Self {
        let mut book = Self {
            widths,
            ..Default::default()
        };
        book.update_codes();
        book
    }
    fn update_codes(&mut self) {
        let widths = &self.widths;
        self.codes.clear();
        let mut next = [0u32; 16];
        for &n in widths {
            if n != 0 {
                next[n as usize] += 1;
            }
        }
        let mut prefix = 0;
        for count in next.iter_mut().skip(1) {
            let first = prefix << 1;
            prefix = first + *count;
            *count = first;
        }
        self.codes.extend(widths.iter().map(|&n| {
            if n == 0 {
                return 0;
            }
            let word = &mut next[n as usize];
            let out = word.reverse_bits() >> (32 - n);
            *word += 1;
            out as u16
        }));
    }
    pub fn cost(&self, counts: &[u32]) -> u32 {
        counts
            .iter()
            .zip(&self.widths)
            .map(|(&n, &w)| n * u32::from(w))
            .sum()
    }
    pub fn emit(&self, bits: &mut Bits, symbol: usize) {
        bits.put(self.codes[symbol], self.widths[symbol]);
    }
}

const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];
#[derive(Clone, Copy)]
struct Run {
    symbol: u8,
    extra: u8,
    bits: u8,
}
fn runs(mut symbols: &[u8], out: &mut Vec<Run>) {
    while let Some(&v) = symbols.first() {
        let mut n = symbols.iter().take_while(|&&s| s == v).count();
        symbols = &symbols[n..];
        if v != 0 {
            out.push(Run {
                symbol: v,
                bits: 0,
                extra: 0,
            });
            n -= 1;
        }
        while n >= 3 {
            let (symbol, bits, base, limit) = if v != 0 {
                (16, 2, 3, 6)
            } else if n < 11 {
                (17, 3, 3, 10)
            } else {
                (18, 7, 11, 138)
            };
            let chunk = n.min(limit);
            out.push(Run {
                symbol,
                bits,
                extra: (chunk - base) as u8,
            });
            n -= chunk;
        }
        for _ in 0..n {
            out.push(Run {
                symbol: v,
                bits: 0,
                extra: 0,
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Dynamic {
    scratch: Scratch,
    pub literal: Book,
    pub distance: Book,
    meta: Book,
    runs: Vec<Run>,
    used: usize,
    pub cost: u32,
}
impl Dynamic {
    pub fn rebuild(&mut self, lit: &[u32], dist: &[u32]) {
        self.scratch.lengths(lit, 15, &mut self.literal.widths);
        self.scratch.lengths(dist, 15, &mut self.distance.widths);
        self.literal.update_codes();
        self.distance.update_codes();
        self.runs.clear();
        runs(&self.literal.widths, &mut self.runs);
        runs(&self.distance.widths, &mut self.runs);
        let mut freq = [0u32; 19];
        let mut cost = 14 + self.literal.cost(lit) + self.distance.cost(dist);
        for run in &self.runs {
            freq[run.symbol as usize] += 1;
            cost += u32::from(run.bits);
        }
        let widths = &mut self.meta.widths;
        self.scratch.lengths(&freq, 7, widths);
        widths.resize(19, 0);
        self.used = (1 + ORDER.iter().rposition(|&i| widths[i] != 0).unwrap()).max(4);
        self.meta.update_codes();
        self.cost = cost + 3 * self.used as u32 + self.meta.cost(&freq);
    }
    pub fn emit(&self, bits: &mut Bits) {
        bits.put((self.literal.widths.len() - 257) as u16, 5);
        bits.put((self.distance.widths.len() - 1) as u16, 5);
        bits.put((self.used - 4) as u16, 4);
        for &i in &ORDER[..self.used] {
            bits.put(self.meta.widths[i] as u16, 3);
        }
        for run in &self.runs {
            self.meta.emit(bits, run.symbol as usize);
            bits.put(run.extra as u16, run.bits);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_prefix_codes_are_complete_even_when_the_unbounded_tree_overflows() {
        for (limit, size) in [(7, 19), (15, 286)] {
            let mut freq = vec![0; size];
            freq[0] = 1;
            freq[1] = 1;
            for i in 2..size.min(20) {
                freq[i] = freq[i - 1] + freq[i - 2];
            }
            let mut work = Scratch::default();
            let mut widths = Vec::new();
            work.lengths(&freq, limit, &mut widths);
            assert_eq!(widths.len(), size.min(20));
            assert_eq!(widths.iter().max(), Some(&limit));
            assert_eq!(
                widths.iter().map(|&w| 1u32 << (limit - w)).sum::<u32>(),
                1 << limit
            );
            work.lengths(&vec![0; size], limit, &mut widths);
            assert_eq!(widths, [1, 1]);
        }
    }
}
