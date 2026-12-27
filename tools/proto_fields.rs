use dbreeze::{
    Result,
    utils::{FieldError, biser::*, gunzip},
};
use std::io::{BufWriter, Write};
const EXTRAS: &[&[u8]] = &[
    &[10],
    &[10, 1],
    &[10, 3, 7],
    &[99, 0, 20, 1, 7],
    &[10, 128, 128, 128, 128],
    &[10, 128, 128, 128, 128, 1],
    &[128, 128, 128, 128],
    &[128, 128, 128, 128, 1],
    &[1, 0, 1, 0],
    &[1, 1, 9, 2, 2, 5],
    &[1, 1, 9, 1, 1, 8],
    &[0, 2, 3, 3],
    &[0, 2, 0, 0],
    &[0, 1, 0],
    &[0, 1, 2, 7],
    &[1, 255, 1, 4, 9],
    &[1, 65, 1, 1, 9, 1, 65, 0],
    &[1, 65, 0, 1, 65, 0],
    &[1, 65, 1, 128, 128, 128, 128, 1],
    &[1, 65, 3, 1, 0],
    &[1, 65, 2, 1, 9, 0],
    &[0, 0, 128, 128, 128, 128, 0],
    &[1, 128, 128, 128, 128, 1],
    &[10, 0, 10, 1, 255, 10, 0],
    &[1, 0, 0, 0, 0, 0],
    &[0, 0, 1, 255, 0],
];

fn encode(kind: u8, i: i32, mode: Compression) -> Result<Option<Vec<u8>>> {
    let n = match i {
        ..0 => 0,
        0..256 => i as usize,
        _ => [256, 257, 511, 1024, 4096, 16383, 16384][i as usize - 256],
    };
    let payload: Vec<u8> = (0..n).map(|p| (i + 17 * p as i32) as u8).collect();
    let x = match i % 7 {
        0 => 127,
        1 => 128,
        2 => 16384,
        3 => 268435455,
        4 => 268435456,
        5 => u32::MAX,
        _ => 42,
    };
    let list: [Option<&[u8]>; 4] = [None, Some(&[]), Some(&payload), Some(&[])];
    fn input<T>(i: i32, items: &[T]) -> Option<&[T]> {
        match i {
            -2 => None,
            -1 => Some(&[]),
            _ => Some(items),
        }
    }
    match kind {
        0 => encode_list_net8(input(i, &list)).map(Some),
        1 => encode_uint_map_net8(
            input(i, &[(9, Some(&payload)), (0, None), (x, Some(&[]))]),
            mode,
        ),
        2 => encode_blobs_net8(
            input(i, &[("猫", None), ("", Some(&[])), ("A", Some(&list))]),
            mode,
        ),
        3 => encode_sets_net8(
            input(
                i,
                &[("猫", None), ("", Some(&[])), ("A", Some(&[8, 1, 0, x]))],
            ),
            mode,
        ),
        _ => unreachable!(),
    }
}

fn bytes(out: &mut Vec<u8>, b: Option<&[u8]>) {
    out.extend(b.map_or(-1, |b| b.len() as i32).to_le_bytes());
    if let Some(b) = b {
        out.extend_from_slice(b);
    }
}
fn items(out: &mut Vec<u8>, list: Option<&NullableBlobs>) {
    out.extend(list.map_or(-1, |v| v.len() as i32).to_le_bytes());
    if let Some(list) = list {
        for b in list {
            bytes(out, b.as_deref());
        }
    }
}
fn decode(kind: u8, data: Option<&[u8]>, dest: u8, mode: Compression) -> Vec<u8> {
    let mut list = None;
    let mut ints = UIntMap::new();
    let mut blobs = NullableBlobMap::new();
    let mut sets = SetMap::new();
    if dest == 2 {
        ints.insert(0, Some(vec![42]));
        blobs.insert("A".into(), vec![Some(vec![42])]);
        sets.insert("A".into(), [42].into());
    }
    let status = match kind {
        0 => decode_list_net8(data).map(|d| list = d),
        1 => decode_uint_map_net8(data, (dest != 1).then_some(&mut ints), mode, 32767),
        2 => decode_blobs_net8(data, (dest != 1).then_some(&mut blobs), mode, 32767),
        3 => decode_sets_net8(data, (dest != 1).then_some(&mut sets), mode, 32767),
        _ => unreachable!(),
    };
    let mut out = vec![match status {
        Ok(()) => 0,
        Err(e) => match FieldError::from_io(&e) {
            Some(FieldError::NullReference) => 1,
            Some(FieldError::Argument) => 2,
            Some(FieldError::IndexOutOfRange) => 3,
            Some(FieldError::Format) => 4,
            _ => panic!("{e:?}"),
        },
    }];
    match kind {
        0 => items(&mut out, list.as_ref()),
        _ if dest == 1 => out.extend((-1i32).to_le_bytes()),
        1 => {
            out.extend((ints.len() as i32).to_le_bytes());
            for (k, v) in ints {
                out.extend(k.to_le_bytes());
                bytes(&mut out, v.as_deref());
            }
        }
        2 => {
            out.extend((blobs.len() as i32).to_le_bytes());
            for (k, v) in blobs {
                bytes(&mut out, Some(k.as_bytes()));
                items(&mut out, Some(&v));
            }
        }
        _ => {
            out.extend((sets.len() as i32).to_le_bytes());
            for (k, v) in sets {
                bytes(&mut out, Some(k.as_bytes()));
                out.extend((v.len() as i32).to_le_bytes());
                for n in v {
                    out.extend(n.to_le_bytes());
                }
            }
        }
    }
    out
}
#[derive(Default)]
struct Group {
    records: u32,
    data: Vec<u8>,
}
impl Group {
    fn push(&mut self, bytes: Option<&[u8]>) {
        self.records += 1;
        self.data.extend(
            bytes
                .map_or(-1, |b| i16::try_from(b.len()).unwrap())
                .to_le_bytes(),
        );
        if let Some(bytes) = bytes {
            self.data.extend_from_slice(bytes);
        }
    }
    fn flush(&mut self, out: &mut impl Write, label: &str) -> Result<()> {
        writeln!(out, "{label}\t{}\t{}", self.records, self.data.len())?;
        out.write_all(&self.data)?;
        self.records = 0;
        self.data.clear();
        Ok(())
    }
}
fn main() -> Result<()> {
    use Compression::{Gzip, NoCompression as Raw};
    let mut group = Group::default();
    let mut out = BufWriter::new(std::io::stdout().lock());
    for kind in 0..4 {
        let label = ["list", "uint", "blobs", "sets"][kind as usize];
        let modes: &[_] = if kind == 0 { &[Raw] } else { &[Raw, Gzip] };
        for &mode in modes {
            for i in -2..263 {
                let b = encode(kind, i, mode)?;
                if mode == Gzip
                    && let Some(data) = b
                {
                    group.push(Some(&gunzip(&data, 32767)?));
                } else {
                    group.push(b.as_deref());
                }
            }
        }
        group.flush(&mut out, &format!("{label}-write"))?;
        let mut observe = |b: Option<&[u8]>, d, m| group.push(Some(&decode(kind, b, d, m)));
        observe(None, 0, Raw);
        observe(Some(&[]), 0, Raw);
        for n in 0..=u8::MAX {
            observe(Some(&[n]), 0, Raw);
        }
        for n in 0..=u16::MAX {
            observe(Some(&n.to_le_bytes()), 0, Raw);
        }
        for d in 0..3 {
            for data in EXTRAS {
                observe(Some(data), d, Raw);
            }
            for &mode in modes {
                for i in -2..263 {
                    observe(encode(kind, i, mode)?.as_deref(), d, mode);
                }
            }
        }
        group.flush(&mut out, &format!("{label}-read"))?;
    }
    out.flush()
}
