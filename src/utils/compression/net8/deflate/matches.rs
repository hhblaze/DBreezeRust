//! Level-one and level-six token selection for the Windows x64 reference. Keep 32 KiB
//! of recent positions and at most one future match, independent of input size.
use super::Token;
use std::cell::RefCell;

const WINDOW: usize = 32768;
const RESERVE: usize = 262;
const REACH: usize = WINDOW - RESERVE;

// The reference indexes CRC32C over four bytes with initial state zero.
// Level six always substitutes zero for the fourth byte. A table for
// each byte position reproduces the same hash on non-x86 CPUs.
const fn buckets() -> [[u16; 256]; 4] {
    let mut result = [[0; 256]; 4];
    let mut b = 0;
    while b < 256 {
        let mut r = b as u32;
        let mut step = 0;
        while step < 32 {
            r = (r >> 1) ^ (0x82f63b78 & 0u32.wrapping_sub(r & 1));
            step += 1;
            if step % 8 == 0 {
                result[(32 - step) / 8][b] = (r as u16) & 0x7fff;
            }
        }
        b += 1;
    }
    result
}
static HASH: [[u16; 256]; 4] = buckets();

struct Index {
    origin: usize,
    end: usize,
    head: Vec<usize>,
    back: Vec<u16>,
}
impl Index {
    fn new() -> Self {
        Self {
            origin: 0,
            end: 0,
            head: vec![0; WINDOW],
            back: vec![0; WINDOW],
        }
    }
    // Each input owns a disjoint interval of positions. Saturating
    // subtraction maps all previous heads to the zero sentinel. Reserve
    // the whole interval before inserting anything, even on unwind.
    fn begin(&mut self, len: usize) {
        if let Some(end) = self.end.checked_add(len) {
            self.origin = self.end;
            self.end = end;
        } else {
            self.head.fill(0);
            self.origin = 0;
            self.end = len;
        }
        self.back[..len.min(WINDOW)].fill(0);
    }
    fn insert(&mut self, src: &[u8], i: usize) -> usize {
        self.add::<false>(src, i)
    }
    fn add<const FAST: bool>(&mut self, src: &[u8], i: usize) -> usize {
        let mut hash =
            HASH[0][src[i] as usize] ^ HASH[1][src[i + 1] as usize] ^ HASH[2][src[i + 2] as usize];
        if FAST {
            // For a final three-byte match the Windows fast encoder still
            // hashes one lookahead byte. Before the first window slide it
            // is zero. After sliding, the same slot retains the byte one
            // window earlier in this input. Never read beyond the slice.
            let last = src.get(i + 3).copied().unwrap_or_else(|| {
                if i >= WINDOW + REACH {
                    src[src.len() - WINDOW]
                } else {
                    0
                }
            });
            hash ^= HASH[3][last as usize];
        }
        let bucket = usize::from(hash);
        let previous =
            std::mem::replace(&mut self.head[bucket], self.origin + i).saturating_sub(self.origin);
        self.back[i % WINDOW] = i.saturating_sub(previous).min(WINDOW) as u16;
        previous
    }
    fn best<const FAST: bool>(&mut self, src: &[u8], base: usize, i: usize) -> Span {
        let mut hit = Span {
            length: 1,
            distance: 0,
            skip: 1,
        };
        if i + 3 > src.len() {
            return hit;
        }
        let mut pos = self.add::<FAST>(src, i);
        // At a full block boundary the next symbol may already have
        // been inserted before the output buffer filled.
        if pos == i && i != 0 {
            pos -= 1;
        }
        let cap = (src.len() - i).min(258);
        let (limit, nice) = if FAST { (4, 8) } else { (128, 128) };
        for _ in 0..limit {
            if pos <= base || pos >= i || i - pos > REACH {
                break;
            }
            if src[i + hit.length] == src[pos + hit.length] && src[i..i + 3] == src[pos..pos + 3] {
                let mut n = 3;
                while n + 8 <= cap && src[i + n..i + n + 8] == src[pos + n..pos + n + 8] {
                    n += 8;
                }
                while n < cap && src[i + n] == src[pos + n] {
                    n += 1;
                }
                if n > hit.length {
                    hit.length = n;
                    hit.distance = i - pos;
                    if n >= nice || n == cap {
                        break;
                    }
                }
            }
            let delta = usize::from(self.back[pos % WINDOW]);
            if delta == 0 {
                break;
            }
            pos = pos.saturating_sub(delta);
            if i - pos >= REACH {
                break;
            }
        }
        hit
    }
    fn cover(&mut self, src: &[u8], i: usize, hit: &Span) {
        if i + hit.length + 3 >= src.len() {
            return;
        }
        let begin = if hit.length > 256 {
            hit.length - 1
        } else {
            hit.skip
        };
        for j in i + begin..i + hit.length {
            self.insert(src, j);
        }
    }
}

struct Span {
    length: usize,
    distance: usize,
    // Prefix already indexed by a previous lookahead.
    skip: usize,
}
impl Span {
    // Shift a second match backwards if this replaces the first
    // by a single literal or removes it completely.
    fn extend_left(&mut self, src: &[u8], base: usize, i: usize, first: &mut Self) {
        if self.length < 3 || first.length < 3 || self.distance <= first.length + self.length {
            return;
        }
        let start = i + first.length - self.distance;
        if start + 1 < base + first.length {
            return;
        }
        let count = (256usize.saturating_sub(self.length))
            .min(first.length)
            .min(start - base);
        if count + 1 < first.length {
            return;
        }
        let mut n = 0;
        while n < count && src[start - 1 - n] == src[i + first.length - 1 - n] {
            n += 1;
        }
        if n + 1 >= first.length {
            first.length -= n;
            self.skip += n;
            self.length += n;
        }
    }
}

thread_local! {static INDEX:RefCell<Index>=RefCell::new(Index::new());}
pub(super) fn encode<const FAST: bool>(
    src: &[u8],
    mut emit: impl FnMut(usize, usize, Token) -> bool,
) -> usize {
    let mut run = |index: &mut Index| {
        index.begin(src.len());
        let mut base = 0;
        let mut i = 0;
        let mut future = None;
        while i < src.len() {
            let mut end = src.len().min(base + WINDOW * 2);
            if end - i < RESERVE {
                if i >= base + WINDOW + REACH {
                    base += WINDOW;
                    end = src.len().min(base + WINDOW * 2);
                }
                future = None;
            }
            let window = &src[..end];
            let mut hit = future
                .take()
                .unwrap_or_else(|| index.best::<FAST>(window, base, i));
            if FAST {
                // Fastest takes the first match without a second lookahead.
                // Only short matches contribute intermediate positions.
                if hit.length <= 4 && i + hit.length + 3 <= end {
                    for j in i + 1..i + hit.length {
                        index.add::<true>(window, j);
                    }
                }
            } else {
                index.cover(window, i, &hit);
            }
            if !FAST && end - i > hit.length + RESERVE {
                let mut next = index.best::<false>(window, base, i + hit.length);
                next.extend_left(window, base, i, &mut hit);
                if next.length == 3 && next.distance > 12000 {
                    next.length = 1;
                }
                future = Some(next);
            }
            // A zero length means the already indexed next span
            // absorbed this match. The next iteration consumes that span.
            let token = match hit.length {
                0 => continue,
                1 => Token::literal(src[i]),
                len => Token::link(len as u16, hit.distance as u16),
            };
            i += hit.length;
            if emit(i, base, token) {
                future = None;
            }
        }
        base
    };
    INDEX
        .try_with(|index| run(&mut index.borrow_mut()))
        .unwrap_or_else(|_| run(&mut Index::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_positions_never_cross_a_member_or_counter_wrap() {
        let mut index = Index::new();
        let data = b"abababababab";
        for _ in 0..4 {
            index.begin(data.len());
            assert_eq!(index.insert(data, 1), 0);
            assert_eq!(index.insert(data, 3), 1);
            index.begin(0);
        }
        index.end = usize::MAX - data.len();
        index.begin(data.len());
        assert_eq!(index.end, usize::MAX);
        assert_eq!(index.insert(data, 1), 0);
        assert_eq!(index.insert(data, 3), 1);
        index.begin(data.len());
        assert_eq!(index.origin, 0);
        assert!(index.head.iter().all(|&x| x == 0));
        assert_eq!(index.insert(data, 1), 0);
        assert_eq!(index.insert(data, 3), 1);
    }
}
