use dbreeze::{
    Result,
    data_types::{DateTime, DecimalBits},
    utils::{FieldError, biser::*},
};
use std::io::{BufWriter, Write};
fn values() -> impl Iterator<Item = u64> {
    let mut state = 17_u64;
    let edges = (0..64).flat_map(|i| {
        let x = 1_u64 << i;
        [x - 1, x, x + 1, !x, x.wrapping_neg()]
    });
    BOUNDS
        .into_iter()
        .map(|n| n as u64)
        .chain(edges)
        .chain((0..8192).map(move |_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            state
        }))
}
const BOUNDS: [i64; 13] = [
    i64::MIN,
    -1000000000000000,
    -999999999999999,
    -62135596800001,
    -62135596800000,
    -1,
    0,
    1,
    253402300799999,
    253402300800000,
    999999999999999,
    1000000000000000,
    i64::MAX,
];
const MAX: u64 = 3155378975999999999;
const TICKS: [u64; 18] = [
    0,
    1,
    4999,
    5000,
    5001,
    14999,
    15000,
    15001,
    621355967999985000,
    621355967999995000,
    621355968000005000,
    621355968000015000,
    MAX - 10000,
    MAX - 5001,
    MAX - 5000,
    MAX - 4999,
    MAX - 1,
    MAX,
];
const SIZES: [usize; 9] = [0, 1, 2, 63, 64, 127, 128, 255, 8192];
struct Message(u32);
impl JsEncode for Message {
    fn write_js(&self, out: &mut Encoder) -> Result<()> {
        out.js_add_long(i64::from(self.0))?.add(self.0 & 1 != 0)?;
        Ok(())
    }
}
fn text(n: u64) -> [u16; 4] {
    [
        n as u16,
        (n >> 16) as u16,
        (n >> 32) as u16,
        (n >> 48) as u16,
    ]
}
fn long_text(n: usize) -> Vec<u16> {
    (0..n).map(|i| (i * 13) as u16).collect()
}
fn date(n: u64) -> DateTime {
    DateTime(n % (MAX + 1))
}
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
type Read = fn(&mut Net8Decoder<'_>) -> Result<Option<Vec<u8>>>;
impl Group {
    fn write(&mut self, f: impl FnOnce(&mut Encoder) -> Result<&mut Encoder>) {
        let mut e = Encoder::new();
        let status = match f(&mut e) {
            Ok(_) => 0,
            Err(e) if FieldError::from_io(&e) == Some(FieldError::NullReference) => 1,
            Err(e) if e.to_string() == "integer out of Biser JS range" => 2,
            Err(e) => panic!("{e:?}"),
        };
        let mut bytes = vec![status];
        bytes.extend(e.encode());
        self.record(&bytes);
    }
    fn serialize(
        &mut self,
        out: &mut impl Write,
        name: &str,
        f: impl Fn(&mut Encoder, u64) -> Result<&mut Encoder>,
    ) -> Result<()> {
        for n in values() {
            self.write(|e| f(e, n));
        }
        self.flush(out, &format!("{name}-write"))
    }
    fn read(&mut self, data: Option<&[u8]>, get: Read) {
        let mut d = Net8Decoder::new(data);
        let result = get(&mut d);
        let status = match &result {
            Ok(None) => 0,
            Ok(Some(_)) => 1,
            Err(e) => match FieldError::from_io(e) {
                Some(FieldError::NullReference) => 2,
                Some(FieldError::ArgumentOutOfRange) => 3,
                Some(FieldError::Argument) => 4,
                Some(FieldError::Overflow) => 5,
                Some(FieldError::Format) => 6,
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
        self.record(&record);
    }
    fn raw(
        &mut self,
        out: &mut impl Write,
        name: &str,
        get: Read,
        data: impl Fn(u64) -> Result<Vec<u8>>,
    ) -> Result<()> {
        self.read(None, get);
        self.read(Some(&[]), get);
        for n in 0..=u8::MAX {
            self.read(Some(&[n]), get);
        }
        for n in values() {
            let mut field = data(n)?;
            field.extend([165, 90]);
            self.read(Some(&field), get);
        }
        self.flush(out, &format!("{name}-read"))
    }
}
fn time(d: &mut Net8Decoder<'_>) -> Result<Option<Vec<u8>>> {
    Ok(Some(d.js_get_date()?.0.to_le_bytes().to_vec()))
}
fn units(d: &mut Net8Decoder<'_>) -> Result<Option<Vec<u8>>> {
    Ok(d.js_get_utf16()?
        .map(|u| u.into_iter().flat_map(u16::to_le_bytes).collect()))
}
fn double(d: &mut Net8Decoder<'_>) -> Result<Option<Vec<u8>>> {
    Ok(Some(d.js_get_double()?.to_le_bytes().to_vec()))
}
fn main() -> Result<()> {
    let out = &mut BufWriter::new(std::io::stdout().lock());
    let mut group = Group::default();
    group.serialize(out, "Int32", |e, n| e.js_add_long(n as i32 as i64))?;
    group.serialize(out, "UInt32", |e, n| e.js_add_long(n as u32 as i64))?;
    group.serialize(out, "Int64", |e, n| e.js_add_long(n as i64))?;
    group.serialize(out, "UInt64", |e, n| e.js_add_ulong_net8(n))?;
    group.serialize(out, "Boolean", |e, n| e.add(n & 1 != 0))?;
    group.serialize(out, "Single", |e, n| {
        Ok(e.js_add_double(f32::from_bits(n as u32) as f64))
    })?;
    group.serialize(out, "Double", |e, n| Ok(e.js_add_double(f64::from_bits(n))))?;
    group.serialize(out, "Decimal", |e, n| {
        e.js_add_decimal_bits(DecimalBits([
            n as u32,
            (n >> 32) as u32,
            !n as u32,
            (((n & 1) << 31) | ((n % 29) << 16)) as u32,
        ]))
    })?;
    group.write(|e| e.js_add_object(None));
    group.serialize(out, "Object", |e, n| {
        e.js_add_object(Some(&Message(n as u32)))
    })?;
    group.write(|e| e.js_add_byte_array(None));
    group.write(|e| e.js_add_byte_array(Some(&[])));
    group.serialize(out, "ByteArray", |e, n| {
        e.js_add_byte_array(Some(&n.to_le_bytes()))
    })?;
    group.write(|e| e.js_add_string_net8(None));
    for n in SIZES {
        group.write(|e| e.js_add_string_net8(Some(&long_text(n))));
    }
    group.serialize(out, "String", |e, n| e.js_add_string_net8(Some(&text(n))))?;
    for t in TICKS {
        group.write(|e| e.js_add_date(DateTime(t)));
    }
    for offset in [-840, -90, 0, 60, 345, 840] {
        group.write(|e| e.js_add_date_with_offset(DateTime(621355968000005000), offset));
    }
    group.serialize(out, "DateTime", |e, n| e.js_add_date(date(n)))?;
    group.raw(
        out,
        "Long",
        |d| Ok(Some(d.js_get_long()?.to_le_bytes().to_vec())),
        |n| Ok(get_signed_varint_bytes(n as i64)),
    )?;
    group.raw(
        out,
        "Bool",
        |d| Ok(Some(vec![u8::from(d.js_get_bool()?)])),
        |n| Ok(vec![n as u8]),
    )?;
    for n in 2..9 {
        group.read(Some(&[0; 9][..n]), double);
    }
    group.raw(out, "Double", double, |n| {
        let mut b = vec![n as u8];
        b.extend(n.to_le_bytes());
        Ok(b)
    })?;
    for n in [-1, 0, 1, 2, 3, 2147483648, 4294967296, 4294967297] {
        let mut b = get_signed_varint_bytes(n);
        b.extend([7, 8]);
        group.read(Some(&b), |d| d.js_get_byte_array());
    }
    group.raw(
        out,
        "ByteArray",
        |d| d.js_get_byte_array(),
        |n| {
            let mut b = vec![16];
            b.extend(n.to_le_bytes());
            Ok(b)
        },
    )?;
    for t in TICKS {
        let mut e = Encoder::new();
        e.js_add_date(DateTime(t))?;
        group.read(Some(&e.encode()), time);
    }
    for n in BOUNDS {
        group.read(Some(&get_signed_varint_bytes(n)), time);
    }
    group.raw(out, "Date", time, |n| {
        let mut e = Encoder::new();
        e.js_add_date(date(n))?;
        Ok(e.encode())
    })?;
    for n in SIZES {
        let mut e = Encoder::new();
        e.js_add_utf16(long_text(n))?;
        group.read(Some(&e.encode()), units);
    }
    group.raw(out, "String", units, |n| {
        let mut e = Encoder::new();
        e.js_add_utf16(text(n))?;
        Ok(e.encode())
    })?;
    out.flush()
}
