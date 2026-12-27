use dbreeze::{
    Result,
    data_types::{DateTime, DecimalBits, Guid},
    utils::{FieldError, biser::*},
};
use std::io::{BufWriter, Write};
fn values() -> impl Iterator<Item = u64> {
    let mut state = 17_u64;
    let edges = (0..64).flat_map(|i| {
        let x = 1_u64 << i;
        [x - 1, x, x + 1, !x, x.wrapping_neg()]
    });
    (0..256_u64)
        .flat_map(|n| [n, !n])
        .chain(edges)
        .chain((0..16384).map(move |_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            state
        }))
}
const EXTRA: &[&[u8]] = &[
    &[0, 0, 9, 10],
    &[0, 2, 7],
    &[0, 3, 7, 8],
    &[0, 2, 7, 8, 90, 91],
    &[2, 9, 10],
    &[3, 9, 10],
    &[128, 0, 42, 99, 4],
    &[129, 0, 42, 99],
    &[130, 0, 3, 4, 5],
    &[0, 0, 1, 2, 3],
    &[0, 1, 255, 1, 2],
    &[0, 2, 195, 169, 80, 81],
    &[0, 3, 237, 160, 128, 80],
    &[0, 4, 240, 159, 144, 157, 83],
    &[0, 4, 97, 98, 99, 100],
    &[0, 0, 2, 195, 169, 80],
    &[0, 0, 4, 240, 159, 144, 157, 83],
    &[0, 0, 0, 3, 4, 5],
    &[0, 0, 0, 0, 3, 4, 5],
    &[0, 0, 0, 0, 0, 0],
    &[2, 129, 130],
    &[2, 128, 128, 1, 2, 3],
    &[1, 128, 128, 128, 128, 128, 128, 128, 128, 128, 1],
    &[0, 255, 255, 255, 255, 15, 7, 9],
    &[0, 255, 255, 255, 255, 31, 9],
    &[0, 0, 255, 255, 255, 255, 15, 7, 9],
    &[255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1, 7, 8],
    &[128, 128, 128, 128, 128, 128, 128, 128, 128, 2, 7, 8],
    &[
        128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 1, 99, 66,
    ],
    &[
        128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128,
    ],
    &[0, 128, 128, 128, 128, 128, 128, 128, 128, 128, 2, 7, 8],
    &[0, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 1, 7, 8],
];

#[derive(Default)]
struct Group {
    count: u32,
    data: Vec<u8>,
}
impl Group {
    fn record(&mut self, bytes: &[u8]) {
        self.count += 1;
        self.data
            .extend(i16::try_from(bytes.len()).unwrap().to_le_bytes());
        self.data.extend_from_slice(bytes);
    }
    fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.data.len())?;
        out.write_all(&self.data)?;
        self.count = 0;
        self.data.clear();
        Ok(())
    }
}
fn encode(value: impl BiserEncode) -> Result<Vec<u8>> {
    let mut writer = Encoder::new();
    writer.add(value)?;
    Ok(writer.encode())
}
fn probe(
    out: &mut impl Write,
    name: &str,
    fields: Vec<Vec<u8>>,
    read: impl Fn(&mut Net8Decoder<'_>) -> Result<Option<Vec<u8>>>,
) -> Result<()> {
    let mut group = Group::default();
    if !fields.is_empty() {
        for data in &fields {
            group.record(data);
        }
        group.flush(out, &format!("{name}-write"))?;
    }
    let mut raw = |data: Option<&[u8]>| {
        let mut d = Net8Decoder::new(data);
        let result = read(&mut d);
        let status = match &result {
            Ok(None) => 0,
            Ok(Some(_)) => 1,
            Err(e) => match FieldError::from_io(e) {
                Some(FieldError::NullReference) => 2,
                Some(FieldError::IndexOutOfRange) => 3,
                Some(FieldError::Argument) => 4,
                Some(FieldError::ArgumentNull) => 5,
                Some(FieldError::ArgumentOutOfRange) => 6,
                Some(FieldError::Overflow) => 7,
                Some(FieldError::Format) => 8,
                _ => panic!("{e:?}"),
            },
        };
        let mut record = vec![status];
        for _ in 0..2 {
            record.push(if data.is_some() {
                d.get::<u8>().unwrap()
            } else {
                0
            });
        }
        if let Ok(Some(value)) = result {
            record.extend(value);
        }
        group.record(&record);
    };
    for mut field in fields {
        field.extend([165, 90]);
        raw(Some(&field));
    }
    raw(None);
    raw(Some(&[]));
    for n in 0..=u8::MAX {
        raw(Some(&[n]));
    }
    for n in 0..=u16::MAX {
        raw(Some(&n.to_le_bytes()));
    }
    for b in EXTRA {
        raw(Some(b));
    }
    group.flush(out, &format!("{name}-read"))
}
fn pair<T: BiserEncode + BiserDecodeNet8>(
    out: &mut impl Write,
    name: &str,
    value: impl Fn(u64) -> T,
    bytes: impl Fn(T) -> Vec<u8>,
) -> Result<()>
where
    Option<T>: BiserDecodeNet8,
{
    let fields = values().map(|n| encode(value(n))).collect::<Result<_>>()?;
    probe(out, name, fields, |d| d.get::<T>().map(|v| Some(bytes(v))))?;
    let fields = std::iter::once(encode(None::<T>))
        .chain(values().map(|n| encode(Some(value(n)))))
        .collect::<Result<_>>()?;
    probe(out, &format!("{name}-nullable"), fields, |d| {
        d.get::<Option<T>>().map(|v| v.map(&bytes))
    })
}
fn main() -> Result<()> {
    let out = &mut BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    pair::<bool>(out, "Bool", |n| n & 1 != 0, |x| vec![u8::from(x)])?;
    pair::<u8>(out, "Byte", |n| n as u8, |x| vec![x])?;
    pair::<i8>(out, "SByte", |n| n as i8, |x| vec![x as u8])?;
    pair::<i16>(out, "Short", |n| n as i16, |x| x.to_le_bytes().to_vec())?;
    pair::<u16>(out, "UShort", |n| n as u16, |x| x.to_le_bytes().to_vec())?;
    pair::<i32>(out, "Int", |n| n as i32, |x| x.to_le_bytes().to_vec())?;
    pair::<u32>(out, "UInt", |n| n as u32, |x| x.to_le_bytes().to_vec())?;
    pair::<i64>(out, "Long", |n| n as i64, |x| x.to_le_bytes().to_vec())?;
    pair::<u64>(out, "ULong", |n| n as u64, |x| x.to_le_bytes().to_vec())?;
    pair::<f32>(
        out,
        "Float",
        |n| f32::from_bits(n as u32),
        |x| x.to_le_bytes().to_vec(),
    )?;
    pair::<f64>(
        out,
        "Double",
        |n| f64::from_bits(n),
        |x| x.to_le_bytes().to_vec(),
    )?;
    pair::<DateTime>(
        out,
        "DateTime",
        |n| DateTime(n % 3155378976000000000),
        |x| x.0.to_le_bytes().to_vec(),
    )?;
    pair::<DecimalBits>(
        out,
        "Decimal",
        |n| {
            DecimalBits([
                n as u32,
                (n >> 32) as u32,
                !n as u32,
                (((n & 1) << 31) | ((n % 29) << 16)) as u32,
            ])
        },
        |x| x.0.into_iter().flat_map(u32::to_le_bytes).collect(),
    )?;
    pair::<Guid>(
        out,
        "Guid",
        |n| {
            Guid(
                [n.to_le_bytes(), (!n).to_le_bytes()]
                    .concat()
                    .try_into()
                    .unwrap(),
            )
        },
        |x| x.0.to_vec(),
    )?;
    pair::<Utf16Unit>(
        out,
        "Char",
        |n| Utf16Unit(n as u16),
        |x| x.0.to_le_bytes().to_vec(),
    )?;
    let strings = std::iter::once(encode(None::<Utf16String>))
        .chain(values().map(|n| {
            let text = Utf16String(if n == 0 {
                vec![]
            } else {
                vec![
                    n as u16,
                    (n >> 16) as u16,
                    (n >> 32) as u16,
                    (n >> 48) as u16,
                ]
            });
            encode(text)
        }))
        .collect::<Result<_>>()?;
    probe(out, "String", strings, |d| {
        Ok(d.get::<Option<Utf16String>>()?
            .map(|s| s.0.into_iter().flat_map(u16::to_le_bytes).collect()))
    })?;
    let blobs = std::iter::once(encode(None::<Vec<u8>>))
        .chain(values().map(|n| {
            encode(if n == 0 {
                vec![]
            } else {
                n.to_le_bytes().to_vec()
            })
        }))
        .collect::<Result<_>>()?;
    probe(out, "ByteArray", blobs, |d| d.get::<Option<Vec<u8>>>())?;
    probe(out, "CheckNull", vec![], |d| {
        Ok(Some(vec![u8::from(d.check_null()?)]))
    })?;
    out.flush()
}
