//! RFC 1951 encoding for the DBreeze.Net8 Windows x64 GZip API.
//! Keep the block boundaries and token choices separate from the strict
//! first-member codec used by the storage engine.
mod matches;
mod tree;
use std::{cell::RefCell, sync::LazyLock};
use tree::{Book, Dynamic};

struct Bits {
    bytes: Vec<u8>,
    low: u32,
    used: u8,
}
impl Bits {
    fn put(&mut self, word: u16, width: u8) {
        debug_assert!(width <= 16 && (word as u32) < 1 << width);
        self.low |= u32::from(word) << self.used;
        self.used += width;
        while self.used >= 8 {
            self.bytes.push(self.low as u8);
            self.low >>= 8;
            self.used -= 8;
        }
    }
    fn align(&mut self) {
        if self.used != 0 {
            self.put(0, 8 - self.used);
        }
    }
}

static FIXED: LazyLock<(Book, Book)> = LazyLock::new(|| {
    let mut widths = vec![8; 288];
    widths[144..256].fill(9);
    widths[256..280].fill(7);
    (Book::from_widths(widths), Book::from_widths(vec![5; 32]))
});

struct Token {
    symbol: u16,
    distance: u16,
    length_offset: u8,
    length_bits: u8,
    dist_code: u8,
    dist_bits: u8,
}
impl Token {
    fn literal(byte: u8) -> Self {
        Self {
            symbol: byte.into(),
            distance: 0,
            length_offset: 0,
            length_bits: 0,
            dist_code: 0,
            dist_bits: 0,
        }
    }
    fn link(len: u16, distance: u16) -> Self {
        let n = len - 3;
        let (code, bits) = match n {
            0..=7 => (n, 0),
            255 => (28, 0),
            _ => {
                let width = n.ilog2() - 2;
                ((n >> width) + 4 * width as u16, width as u8)
            }
        };
        let d = distance - 1;
        let dist_bits = d.checked_ilog2().unwrap_or_default().saturating_sub(1) as u8;
        let dist_code = (d >> dist_bits) as u8 + dist_bits * 2;
        Self {
            symbol: 257 + code,
            distance,
            length_offset: (n & ((1 << bits) - 1)) as u8,
            length_bits: bits,
            dist_code,
            dist_bits,
        }
    }
}
const BLOCK: usize = 16383;
struct Block {
    dynamic: Dynamic,
    data: Vec<Token>,
    literals: [u32; 286],
    distances: [u32; 30],
    extra: u32,
}
impl Block {
    fn new(cap: usize) -> Self {
        Self {
            dynamic: Dynamic::default(),
            data: Vec::with_capacity(cap.min(BLOCK)),
            literals: [0; 286],
            distances: [0; 30],
            extra: 0,
        }
    }
    fn push(&mut self, token: Token) {
        self.literals[token.symbol as usize] += 1;
        if token.distance != 0 {
            self.distances[token.dist_code as usize] += 1;
            self.extra += u32::from(token.length_bits + token.dist_bits);
        }
        self.data.push(token);
    }
    fn emit(&mut self, out: &mut Bits, raw: &[u8], available: bool, last: bool) {
        self.literals[256] = 1;
        let common = self.extra + 3;
        let fixed =
            (common + FIXED.0.cost(&self.literals) + FIXED.1.cost(&self.distances)).div_ceil(8);
        let dynamic = &mut self.dynamic;
        dynamic.rebuild(&self.literals, &self.distances);
        let packed = (common + dynamic.cost).div_ceil(8);
        out.put(u16::from(last), 1);
        if available
            && raw.len() + 4 <= fixed.min(packed) as usize
            && raw.len() <= u16::MAX as usize
        {
            out.put(0, 2);
            out.align();
            let n = raw.len() as u16;
            out.bytes.extend_from_slice(&n.to_le_bytes());
            out.bytes.extend_from_slice(&(!n).to_le_bytes());
            out.bytes.extend_from_slice(raw);
        } else {
            let (literal, distance) = if fixed <= packed {
                out.put(1, 2);
                (&FIXED.0, &FIXED.1)
            } else {
                out.put(2, 2);
                dynamic.emit(out);
                (&dynamic.literal, &dynamic.distance)
            };
            for token in &self.data {
                literal.emit(out, token.symbol as usize);
                if token.distance > 0 {
                    out.put(u16::from(token.length_offset), token.length_bits);
                    distance.emit(out, token.dist_code as usize);
                    out.put(
                        (token.distance - 1) & ((1 << token.dist_bits) - 1),
                        token.dist_bits,
                    );
                }
            }
            literal.emit(out, 256);
        }
        self.reset();
    }
    fn reset(&mut self) {
        self.data.clear();
        self.literals.fill(0);
        self.distances.fill(0);
        self.extra = 0;
    }
}

// The per-thread workspace holds one RFC 1951 block at most. Codes,
// frequencies and matches are always rebuilt for the next member.
thread_local! {
    static WORK: RefCell<Block> = RefCell::new(Block::new(0));
}
pub(super) fn gzip(data: &[u8]) -> Vec<u8> {
    compress::<false>(data)
}

/// SmallWorld.Utils encodes raw vector arrays using CompressionLevel.Fastest.
pub(crate) fn gzip_fastest(data: &[u8]) -> Vec<u8> {
    compress::<true>(data)
}

fn compress<const FAST: bool>(data: &[u8]) -> Vec<u8> {
    WORK.try_with(|cell| {
        let mut block = cell.try_borrow_mut().ok()?;
        block.reset();
        if data.len().min(BLOCK) > block.data.capacity() {
            let cap = data.len().max(block.data.capacity() * 2).min(BLOCK);
            block.data.reserve_exact(cap);
        }
        Some(write_member::<FAST>(data, &mut block))
    })
    .ok()
    .flatten()
    .unwrap_or_else(|| write_member::<FAST>(data, &mut Block::new(data.len())))
}
fn write_member<const FAST: bool>(data: &[u8], block: &mut Block) -> Vec<u8> {
    let mut output = Bits {
        bytes: Vec::with_capacity(data.len().min(8192) + 32),
        low: 0,
        used: 0,
    };
    output
        .bytes
        .extend_from_slice(&[31, 139, 8, 0, 0, 0, 0, 0, if FAST { 4 } else { 0 }, 10]);
    let mut start = 0;
    // GZipStream drains the native writer in 8192-byte chunks. A full
    // output buffer discards the encoder's local lookahead between calls.
    let mut boundary = 8192;
    let base = matches::encode::<FAST>(data, |end, window, token| {
        block.push(token);
        if block.data.len() == BLOCK {
            block.emit(&mut output, &data[start..end], start >= window, false);
            start = end;
            if output.bytes.len() >= boundary {
                boundary = (output.bytes.len() / 8192 + 1) * 8192;
                return true;
            }
        }
        false
    });
    block.emit(&mut output, &data[start..], start >= base, true);
    output.align();
    output.bytes.extend_from_slice(&super::super::trailer(data));
    output.bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_order_does_not_change_encoded_bytes() {
        let mut state = 0x7d34_3db1u32;
        let mut data = vec![0u8; 131_089];
        for byte in &mut data {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (state >> 24) as u8;
        }
        let repeated = b"red zulu apple blue ".repeat(8192);
        let short = b"red zulu apple blue ";
        for bytes in [
            &data[..],
            &repeated,
            short.as_slice(),
            &data[..16383],
            &[],
            &data[..257],
            &data[1..65537],
            short,
        ] {
            let expected = write_member::<false>(bytes, &mut Block::new(bytes.len()));
            assert_eq!(gzip(bytes), expected);
            assert_eq!(crate::utils::gunzip(&expected, bytes.len()).unwrap(), bytes);
            let fast = write_member::<true>(bytes, &mut Block::new(bytes.len()));
            assert_eq!(gzip_fastest(bytes), fast);
            assert_eq!(crate::utils::gunzip(&fast, bytes.len()).unwrap(), bytes);
        }
    }

    #[test]
    fn fastest_reference_across_window_slides() {
        // Windows x64 GZipStream(CompressionLevel.Fastest), one Write per member.
        // Compare the entire member, including header and trailer, to the CLR.
        assert_eq!(
            gzip_fastest(&[]),
            [
                31, 139, 8, 0, 0, 0, 0, 0, 4, 10, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
        for (size, alphabet, expected_len, expected_crc) in [
            (32767, 256, 32797, 0x2592_f674),
            (65274, 7, 28462, 0xa884_d026),
            (65276, 4, 22306, 0x00ef_c46f),
            (65280, 7, 28465, 0xc9a1_7715),
            (65536, 2, 14885, 0xfd2e_8009),
            (98044, 2, 22220, 0x65e1_3629),
            (98304, 7, 42723, 0xb7ad_c09e),
            (131088, 4, 44650, 0x0c24_e0b6),
            (262148, 256, 262248, 0x170a_0cc0),
        ] {
            let mut state = 0x7d34_3db1u32;
            let data = (0..size)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    ((state >> 24) % alphabet) as u8
                })
                .collect::<Vec<_>>();
            let bytes = gzip_fastest(&data);
            let mut crc = flate2::Crc::new();
            crc.update(&bytes);
            assert_eq!(
                (bytes.len(), crc.sum()),
                (expected_len, expected_crc),
                "size {size}"
            );
            assert_eq!(crate::utils::gunzip(&bytes, size).unwrap(), data);
        }
    }

    #[test]
    fn workspace_guard_falls_back_to_private_state() {
        let data = b"zulu red blue red blue red blue ";
        let expected = gzip(data);
        WORK.with(|work| {
            let mut active = work.borrow_mut();
            active.push(Token::literal(77));
            assert_eq!(gzip(data), expected);
            assert_eq!(active.data.len(), 1);
        });
        // Even a partially filled buffer is cleared on the next entry.
        assert_eq!(gzip(data), expected);
    }
}
