use dbreeze::{
    Result,
    utils::{FieldError, biser::*},
};
use std::io::{BufWriter, Write};

fn edges() -> impl Iterator<Item = u64> {
    (0..64).flat_map(|i| {
        let x = 1_u64 << i;
        [x - 1, x, x + 1, !x, x.wrapping_neg()]
    })
}
fn inputs() -> impl Iterator<Item = u64> {
    let mut state = 17_u64;
    (0..65536_u64)
        .flat_map(|n| [n, !n])
        .chain(edges())
        .chain((0..32768).map(move |_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            state
        }))
}
#[derive(Default)]
struct Group {
    bytes: Vec<u8>,
    records: u32,
}
impl Group {
    fn length(&mut self, n: i16) {
        self.records += 1;
        self.bytes.extend_from_slice(&n.to_le_bytes());
    }
    fn push(&mut self, bytes: &[u8]) {
        self.length(i16::try_from(bytes.len()).unwrap());
        self.bytes.extend_from_slice(bytes);
    }
    fn flush(&mut self, label: &str, out: &mut impl Write) -> Result<()> {
        writeln!(out, "{label}\t{}\t{}", self.records, self.bytes.len())?;
        out.write_all(&self.bytes)?;
        self.records = 0;
        self.bytes.clear();
        Ok(())
    }
    fn target(&mut self, data: Option<&[u8]>, limit: i32) {
        match to_target_from_array(data, limit) {
            Ok(value) => self.push(&value.to_le_bytes()),
            Err(e) => self.length(match FieldError::from_io(&e) {
                Some(FieldError::NullReference) => -1,
                Some(FieldError::ArgumentOutOfRange) => -2,
                Some(FieldError::Argument) => -3,
                _ => panic!("{e:?}"),
            }),
        }
    }
}
fn main() -> Result<()> {
    let mut group = Group::default();
    let mut out = BufWriter::new(std::io::stdout().lock());
    for x in inputs() {
        group.push(&get_varint_bytes(x));
    }
    group.flush("unsigned", &mut out)?;
    for x in inputs() {
        group.push(&get_signed_varint_bytes(x as i64));
    }
    group.flush("signed", &mut out)?;
    for x in inputs() {
        group.push(&decode_zig_zag(x).to_le_bytes());
    }
    group.flush("unzig", &mut out)?;
    for x in inputs() {
        group.push(&encode_zig_zag_bits(x as i64, 64).to_le_bytes());
    }
    for x in edges() {
        for width in [i32::MIN].into_iter().chain(-65..=65).chain([i32::MAX]) {
            group.push(&encode_zig_zag_bits(x as i64, width).to_le_bytes());
        }
    }
    group.flush("zig", &mut out)?;
    for x in inputs() {
        group.target(Some(&get_varint_bytes(x)), 64);
    }
    for n in 0..=u8::MAX {
        group.target(Some(&[n]), 64);
    }
    for n in 0..=u16::MAX {
        group.target(Some(&n.to_le_bytes()), 64);
    }
    for limit in [
        i32::MIN,
        -1,
        0,
        1,
        6,
        7,
        8,
        14,
        28,
        32,
        56,
        62,
        63,
        64,
        69,
        70,
        127,
        128,
        i32::MAX,
    ] {
        group.target(None, limit);
        group.target(Some(&[]), limit);
        for n in 0..=20 {
            for fill in [128, 255] {
                let mut data = vec![fill; n];
                group.target(Some(&data), limit);
                for last in [0, 1, 2, 63, 64, 127] {
                    data.extend_from_slice(&[last, 254, 13]);
                    group.target(Some(&data), limit);
                    data.truncate(n);
                }
            }
        }
    }
    group.flush("target", &mut out)?;
    out.flush()
}
