//! RFC 7932 bit packing, block switches and prefix codes shared by
//! the Optimal and SmallestSize encoders.
use brotli::enc::command::Command;
use brotli::enc::{
    brotli_bit_stream::BrotliStoreHuffmanTree,
    command::{GetCopyLengthCode, GetInsertLengthCode},
    constants::{kCopyBase, kCopyExtra, kInsBase, kInsExtra},
    entropy_encode::{
        BrotliConvertBitDepthsToSymbols, BrotliCreateHuffmanTree,
        BrotliOptimizeHuffmanCountsForRle, HuffmanTree,
    },
};

#[derive(Default)]
pub(super) struct Span {
    pub(super) kind: usize,
    pub(super) len: usize,
}
pub(super) struct Split {
    pub(super) spans: Vec<Span>,
    pub(super) hist: Vec<Vec<u32>>,
}
pub(super) struct Bits {
    pub(super) buf: Vec<u8>,
    pub(super) pos: usize,
}
impl Bits {
    // At most 24 bits plus seven pending bits fit in a little-endian word.
    pub(super) fn add(&mut self, n: usize, value: usize) {
        debug_assert!(n <= 24 && value < (1usize << n));
        let offset = self.pos >> 3;
        let shift = self.pos & 7;
        if offset + 4 > self.buf.len() {
            self.buf.resize(offset + 4096, 0);
        }
        let low = u32::from(self.buf[offset]) & ((1 << shift) - 1);
        let bits = ((value as u32) << shift) | low;
        self.buf[offset..offset + 4].copy_from_slice(&bits.to_le_bytes());
        self.pos += n;
    }
    pub(super) fn count(&mut self, types: usize) {
        let n = types - 1;
        self.add(1, usize::from(n != 0));
        if n > 0 {
            let k = n.ilog2() as usize;
            self.add(3, k);
            self.add(k, n - (1 << k));
        }
    }
    pub(super) fn context(&mut self, kinds: usize, repeat: usize) {
        self.count(kinds);
        if kinds == 1 {
            return;
        }
        // A type has 64 literal contexts or 4 distance contexts. Encode
        // the first symbol, then repeat it for the rest of the run.
        self.add(1, 1);
        self.add(4, repeat - 1);
        let mut hist = vec![1; kinds + repeat];
        hist[1..repeat].fill(0);
        hist[repeat] = kinds as u32;
        let tree = Code::build(self, &hist);
        for id in 0..kinds {
            tree.put(self, if id == 0 { 0 } else { id + repeat });
            tree.put(self, repeat);
            self.add(repeat, (1 << repeat) - 1);
        }
        self.add(1, 1);
    }
}
#[derive(Default)]
pub(super) struct Code {
    lengths: Vec<u8>,
    values: Vec<u16>,
}
impl Code {
    pub(super) fn build(out: &mut Bits, hist: &[u32]) -> Self {
        let n = hist.len();
        let width = (n - 1).ilog2() as usize + 1;
        let mut lengths = vec![0u8; n];
        let mut values = vec![0u16; n];
        let mut symbols: Vec<_> = (0..n).filter(|&i| hist[i] != 0).take(5).collect();
        if symbols.len() <= 1 {
            out.add(4, 1);
            out.add(width, *symbols.first().unwrap_or(&0));
        } else {
            // A secondary tree over the 18 code lengths can be larger
            // than a small primary alphabet.
            let mut work = vec![HuffmanTree::default(); (2 * n + 1).max(37)];
            BrotliCreateHuffmanTree(hist, n, 15, &mut work, &mut lengths);
            BrotliConvertBitDepthsToSymbols(&lengths, n, &mut values);
            if symbols.len() <= 4 {
                out.add(2, 1);
                out.add(2, symbols.len() - 1);
                for i in 0..symbols.len() {
                    for j in i + 1..symbols.len() {
                        if lengths[symbols[j]] < lengths[symbols[i]] {
                            symbols.swap(i, j);
                        }
                    }
                    out.add(width, symbols[i]);
                }
                if symbols.len() == 4 {
                    out.add(1, usize::from(lengths[symbols[0]] == 1));
                }
            } else {
                let end = (out.pos >> 3) + 4096;
                if out.buf.len() < end {
                    out.buf.resize(end, 0);
                }
                BrotliStoreHuffmanTree(&lengths, n, &mut work, &mut out.pos, &mut out.buf);
            }
        }
        Self { lengths, values }
    }
    pub(super) fn put(&self, out: &mut Bits, sym: usize) {
        out.add(self.lengths[sym] as usize, self.values[sym] as usize)
    }
}

// RFC 7932, section 6. The final length code has 24 extra bits.
const BASE: [usize; 26] = [
    1, 5, 9, 13, 17, 25, 33, 41, 49, 65, 81, 97, 113, 145, 177, 209, 241, 305, 369, 497, 753, 1265,
    2289, 4337, 8433, 16625,
];
fn length_code(len: usize) -> usize {
    BASE.partition_point(|&b| b <= len) - 1
}
pub(super) struct Channel {
    pub(super) split: Split,
    types: Code,
    sizes: Code,
    pub(super) codes: Vec<Code>,
    current: usize,
    left: usize,
}
impl Channel {
    pub(super) fn new(split: Split, out: &mut Bits) -> Self {
        let kinds = split.hist.len();
        Self::with_types(split, kinds, out)
    }
    pub(super) fn with_types(split: Split, kinds: usize, out: &mut Bits) -> Self {
        let mut channel = Self {
            split,
            types: Code::default(),
            sizes: Code::default(),
            codes: Vec::new(),
            current: 0,
            left: usize::MAX,
        };
        out.count(kinds);
        if kinds > 1 {
            let mut types = vec![0; kinds + 2];
            let mut sizes = [0; 26];
            for (i, s) in channel.split.spans.iter().enumerate() {
                if i > 0 {
                    types[channel.type_code(i)] += 1;
                }
                sizes[length_code(s.len)] += 1;
            }
            channel.types = Code::build(out, &types);
            channel.sizes = Code::build(out, &sizes);
            channel.start(out);
        }
        channel
    }
    fn type_code(&self, i: usize) -> usize {
        let span = &self.split.spans;
        let kind = span[i].kind;
        let prev = if i < 2 { 1 } else { span[i - 2].kind };
        if kind == span[i - 1].kind + 1 {
            1
        } else if kind == prev {
            0
        } else {
            kind + 2
        }
    }
    fn start(&mut self, out: &mut Bits) {
        if self.current != 0 {
            self.types.put(out, self.type_code(self.current));
        }
        let len = self.split.spans[self.current].len;
        self.left = len;
        let code = length_code(len);
        self.sizes.put(out, code);
        let width = if code == 25 {
            24
        } else {
            (BASE[code + 1] - BASE[code]).ilog2() as usize
        };
        out.add(width, len - BASE[code]);
    }
    pub(super) fn trees(&mut self, out: &mut Bits) {
        let mut work = [0; 704];
        for hist in &mut self.split.hist {
            BrotliOptimizeHuffmanCountsForRle(hist.len(), hist, &mut work);
            self.codes.push(Code::build(out, hist));
        }
    }
    pub(super) fn put(&mut self, out: &mut Bits, symbol: usize) {
        let kind = self.next_type(out);
        self.codes[kind].put(out, symbol);
    }
    pub(super) fn next_type(&mut self, out: &mut Bits) -> usize {
        if self.left == 0 {
            self.current += 1;
            self.start(out);
        }
        let id = self.split.spans[self.current].kind;
        self.left -= 1;
        id
    }
}
pub(super) fn dist(c: &Command) -> bool {
    c.copy_len() != 0 && c.cmd_prefix_ >= 128
}
pub(super) fn extra(c: &Command, out: &mut Bits) {
    let insert = c.insert_len_;
    // The top seven bits hold a signed length adjustment for dictionary hits.
    let copy = (c.copy_len() as i32 + ((c.copy_len_ as i32) >> 25)) as u32;
    let a = GetInsertLengthCode(insert as usize) as usize;
    let b = GetCopyLengthCode(copy as usize) as usize;
    out.add(kInsExtra[a] as usize, (insert - kInsBase[a]) as usize);
    out.add(kCopyExtra[b] as usize, (copy - kCopyBase[b]) as usize);
}
