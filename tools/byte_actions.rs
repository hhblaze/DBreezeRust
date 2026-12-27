use dbreeze::{
    Result,
    utils::{BytesProcessing as B, FieldError},
};
use std::io::{BufWriter, Write};

const DATA: [Option<&[u8]>; 7] = [
    None,
    Some(b""),
    Some(&[0]),
    Some(&[255]),
    Some(&[0, 0, 1]),
    Some(&[1, 2, 3, 4, 5, 6, 7, 8]),
    Some(&[255, 255, 255, 0, 0]),
];
const OFFSETS: [i32; 10] = [i32::MIN, -1, 0, 1, 2, 4, 7, 8, 9, i32::MAX];

#[derive(Default)]
struct Group {
    bytes: Vec<u8>,
    count: usize,
}
impl Group {
    fn value(&mut self, data: Option<&[u8]>) {
        self.count += 1;
        if let Some(data) = data {
            assert!(data.len() < 248);
            self.bytes.push(data.len() as u8);
            self.bytes.extend_from_slice(data);
        } else {
            self.bytes.push(255)
        }
    }
    fn observe<T: AsRef<[u8]>>(&mut self, result: Result<T>) {
        match result {
            Ok(data) => self.value(Some(data.as_ref())),
            Err(e) => {
                self.count += 1;
                self.bytes.push(match FieldError::from_io(&e).unwrap() {
                    FieldError::ArgumentNull => 248,
                    FieldError::ArgumentOutOfRange => 249,
                    FieldError::NullReference => 250,
                    FieldError::IndexOutOfRange => 251,
                    FieldError::Overflow => 252,
                    FieldError::Argument => 253,
                    other => panic!("unexpected byte action error {other}"),
                });
            }
        }
    }
    fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.bytes.len())?;
        out.write_all(&self.bytes)?;
        self.bytes.clear();
        self.count = 0;
        Ok(())
    }
    fn copy(
        &mut self,
        initial: Option<&[u8]>,
        at: i32,
        src: Option<&[u8]>,
        range: Option<(i32, i32)>,
        same: bool,
    ) {
        let mut dst = initial.map(<[u8]>::to_vec);
        let result = if same && let Some(data) = dst.as_mut() {
            B::copy_inside_self(data, at, range)
        } else {
            B::copy_inside_array(dst.as_deref_mut(), at, src, range)
        };
        self.observe(result.map(|_| []));
        self.value(dst.as_deref());
    }
    fn move_all(&mut self, initial: Option<&[u8]>, at: i32, src: Option<&[u8]>, same: bool) {
        self.copy(initial, at, src, None, same);
        for start in OFFSETS {
            for n in OFFSETS {
                self.copy(initial, at, src, Some((start, n)), same);
            }
        }
    }
    fn join(&mut self, parts: Option<&[Option<&[u8]>]>) {
        self.observe(B::concat_list(None, parts));
        for first in DATA {
            self.observe(B::concat_many(first, parts));
            self.observe(B::concat_list(first, parts));
        }
    }
    fn number(&mut self, data: Option<&[u8]>) {
        self.value(data.map(B::clone_array).as_deref());
        self.value(data.map(B::reverse).as_deref());
        self.value(data.map(|d| B::remove_leading(d, 0)));
        self.value(data.map(|d| B::remove_leading(d, 255)));
        let v = data.unwrap_or_default();
        self.value(Some(&B::crc16(v)));
        self.value(B::increment(v, false).as_deref());
        self.value(B::increment(v, true).as_deref());
        self.value(B::decrement(v).as_deref());
        self.value(B::step_prefix(v, 1, true).as_deref());
        self.value(B::step_prefix(v, 1, false).as_deref());
    }
}

fn raw(data: Vec<f64>) -> Vec<u8> {
    data.iter()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .collect()
}
// Opt in from double-limits.ps1 only. Each invocation tests one size.
fn double_limit(n: usize) -> Result<()> {
    assert!(matches!(
        n,
        268435449 | 268435455 | 268435456 | 536870911 | 536870912 | 536870915
    ));
    let mut input = vec![0.0; n];
    input[..3].copy_from_slice(&[1.25, -0.0, f64::from_bits(0x7ff8000000000035)]);
    input[n - 1] = 89.125;
    assert!(B::doubles_to_bytes_from_array(Some(&input)).is_err());
    match B::doubles_to_bytes_net8(Some(&input)) {
        Ok(b) => {
            assert!(b.len() <= 24);
            println!("{n} bytes {} [{}]", b.len(), B::to_hex(&b))
        }
        Err(e) if e.kind() == std::io::ErrorKind::OutOfMemory => {
            println!("{n} OutOfMemoryException")
        }
        Err(e) if FieldError::from_io(&e) == Some(FieldError::ArgumentOutOfRange) => {
            println!("{n} ArgumentOutOfRangeException")
        }
        Err(e) => return Err(e),
    }
    Ok(())
}
fn main() -> Result<()> {
    if let Some(n) = std::env::args().nth(1) {
        return double_limit(n.parse().unwrap());
    }
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut g = Group::default();
    for x in DATA {
        for offset in OFFSETS {
            for length in std::iter::once(None).chain(OFFSETS.map(Some)) {
                match B::substring_from_array(x, offset, length) {
                    Ok(data) => g.value(data),
                    Err(e) => g.observe::<&[u8]>(Err(e)),
                }
            }
            if offset == i32::MAX {
                continue;
            }
            g.observe(B::enlarge_big_endian_from_array(x, offset));
            g.observe(B::enlarge_little_endian_from_array(x, offset));
        }
    }
    g.flush(&mut out, "slice")?;
    for dest in DATA {
        for at in OFFSETS {
            for src in DATA {
                g.move_all(dest, at, src, false);
            }
            g.move_all(dest, at, None, true);
        }
    }
    g.flush(&mut out, "move")?;
    for dest in DATA {
        for at in OFFSETS {
            for src in DATA {
                if at != i32::MAX || src.is_some_and(|s| !s.is_empty()) {
                    g.observe(B::copy_inside_growing_from_array(dest, at, src));
                }
            }
        }
    }
    g.flush(&mut out, "grow")?;
    for i in 0..=u16::MAX {
        let [a, b] = i.to_le_bytes();
        g.value(Some(&B::concat(&[&[a], &[b]])));
    }
    for x in DATA.map(Option::unwrap_or_default) {
        for i in 0..=u8::MAX {
            g.value(Some(&B::concat(&[x, &[i]])));
            g.value(Some(&B::concat(&[&[i], x])));
        }
        for y in DATA.map(Option::unwrap_or_default) {
            g.value(Some(&B::concat(&[x, y])));
        }
    }
    g.flush(&mut out, "join")?;
    g.join(None);
    g.join(Some(&[]));
    for x in DATA {
        for y in DATA {
            for z in DATA {
                g.join(Some(&[x, y, z]));
            }
        }
    }
    g.flush(&mut out, "many")?;
    let buf = vec![0; 65536];
    for n in [32768, 65536] {
        let refs = vec![Some(buf.as_slice()); n];
        g.observe(B::concat_list(None, Some(&refs)));
        g.observe(B::concat_many(Some(&[]), Some(&refs)));
        g.observe(B::concat_list(Some(&[]), Some(&refs)));
    }
    g.flush(&mut out, "oversize")?;
    for x in DATA {
        g.number(x);
    }
    for i in 0..=u8::MAX {
        g.number(Some(&[i]));
        g.value(Some(&B::bits(i)));
        g.value(Some(B::remove_leading(&[i, i, !i], i)));
    }
    for i in 0..=u16::MAX {
        g.number(Some(&i.to_le_bytes()));
    }
    for n in 0..=32 {
        for fill in [0, 255] {
            for pos in 0..=n {
                let mut x = vec![fill; n];
                if pos < n {
                    x[pos] = 127;
                }
                g.number(Some(&x));
                for at in OFFSETS {
                    g.value(B::step_prefix(&x, at, true).as_deref());
                    g.value(B::step_prefix(&x, at, false).as_deref());
                }
            }
        }
    }
    g.flush(&mut out, "number")?;
    assert_eq!(
        FieldError::from_io(&B::doubles_to_bytes_net8(None).unwrap_err()),
        Some(FieldError::NullReference)
    );
    g.observe(B::doubles_to_bytes_from_array(None));
    g.observe(B::bytes_to_doubles_from_array(None).map(raw));
    for n in 0..=129 {
        let bytes: Vec<_> = (0..n).map(|i| (i * 17 + n) as u8).collect();
        let values: Vec<_> = bytes
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        g.observe(B::bytes_to_doubles_from_array(Some(&bytes)).map(raw));
        assert_eq!(
            B::doubles_to_bytes_from_array(Some(&values))?,
            B::doubles_to_bytes_net8(Some(&values))?
        );
        g.observe(B::doubles_to_bytes_net8(Some(&values)));
    }
    for e in 0u64..4096 {
        for m in [0, 1, 1 << 51, (1 << 52) - 1] {
            let bits = e << 52 | m;
            let values = [f64::from_bits(bits)];
            assert_eq!(
                B::doubles_to_bytes_from_array(Some(&values))?,
                B::doubles_to_bytes_net8(Some(&values))?
            );
            g.observe(B::doubles_to_bytes_net8(Some(&values)));
            g.observe(B::bytes_to_doubles_from_array(Some(&bits.to_le_bytes())).map(raw));
        }
    }
    g.flush(&mut out, "double")?;
    let mut length = |n: i64| {
        if !(0..=0x7fff_ffc7).contains(&n) {
            return;
        }
        match B::double_array_byte_count_net8(n as usize) {
            Err(e) if e.kind() == std::io::ErrorKind::OutOfMemory => {
                g.count += 1;
                g.bytes.push(254);
            }
            result => g.observe(result.map(|count| (count as i32).to_le_bytes())),
        }
    };
    for i in 0..=8i64 {
        for d in -64..=64 {
            length((i << 28) + d);
        }
    }
    let mut state = 17_u32;
    for _ in 0..8192 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        length((state % 0x7fff_ffc8) as i64);
    }
    g.flush(&mut out, "double-length")?;
    out.flush()
}
