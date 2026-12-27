//! Public decimal codecs. Include the sign and scale of zero in every
//! observation, including the result of reading malformed fields.
use dbreeze::{
    Encode, Result,
    data_types::DecimalBits,
    utils::{FieldError, FromDbBytes},
};
use std::io::{BufWriter, Write};
const MASK: u128 = (1 << 96) - 1;
fn make(n: u128, neg: bool, scale: u8) -> DecimalBits {
    DecimalBits([
        n as u32,
        (n >> 32) as u32,
        (n >> 64) as u32,
        (u32::from(neg) << 31) | (u32::from(scale) << 16),
    ])
}
fn thresholds() -> Result<Vec<u128>> {
    let mut power = 1;
    let mut values = Vec::new();
    for digits in 1..=29 {
        let (mut lo, mut hi) = (0, power + power / 2);
        while lo < hi {
            let mid = (hi + lo) >> 1;
            if make(mid, false, 0).encode()?[14] & 31 < digits {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        values.push(lo);
        power *= 10;
    }
    Ok(values)
}

#[derive(Default)]
struct Group {
    body: Vec<u8>,
    count: usize,
}
impl Group {
    fn length(&mut self, n: i16) {
        self.count += 1;
        self.body.extend_from_slice(&n.to_le_bytes());
    }
    fn bytes(&mut self, data: &[u8]) {
        self.length(i16::try_from(data.len()).unwrap());
        self.body.extend_from_slice(data);
    }
    fn bits(&mut self, value: DecimalBits) {
        self.length(16);
        for n in value.0 {
            self.body.extend_from_slice(&n.to_le_bytes())
        }
    }
    fn encode(&mut self, value: DecimalBits) -> Result<()> {
        let a = value.encode()?;
        let b = Some(value).encode()?;
        assert_eq!(b[0], 1);
        assert_eq!(a, b[1..]);
        assert_eq!(DecimalBits::from_db_bytes(&a)?, value);
        assert_eq!(Option::<DecimalBits>::from_db_bytes(&b)?, Some(value));
        self.bytes(&a);
        self.bytes(&b);
        Ok(())
    }
    fn scales(&mut self, n: u128) -> Result<()> {
        for scale in 0..=28 {
            self.encode(make(n, false, scale))?;
            self.encode(make(n, true, scale))?;
        }
        Ok(())
    }
    fn read(&mut self, input: Option<&[u8]>, nullable: bool) {
        let result = if nullable {
            Option::<DecimalBits>::from_optional_db_bytes(input)
        } else {
            DecimalBits::from_optional_db_bytes(input).map(Some)
        };
        match result {
            Ok(Some(value)) => self.bits(value),
            Ok(None) => self.length(-1),
            Err(error) => self.length(match FieldError::from_io(&error) {
                Some(FieldError::Overflow) => -2,
                Some(FieldError::Argument) => -3,
                Some(FieldError::NullReference) => -4,
                Some(FieldError::IndexOutOfRange) => -5,
                _ => panic!("{error}"),
            }),
        }
    }
    fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.body.len())?;
        out.write_all(&self.body)?;
        self.body.clear();
        self.count = 0;
        Ok(())
    }
}
fn disk(mode: &str, path: &str) -> Result<()> {
    use dbreeze::{DBreezeEngine, Scan, data_types::Decimal, utils::BytesProcessing};
    let db = DBreezeEngine::open(path)?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["amounts", "range", "previous"])?;
    let small = make(9_999_999_999_999_939, false, 1);
    let large = make(999_999_999_999_994, false, 0);
    let previous = BytesProcessing::from_hex("F1033B2E3C9FD07C9B18D9E1000014")?.unwrap();
    let mut amounts = Vec::new();
    for n in thresholds()? {
        for value in [n - 1, n, n + 1] {
            for scale in [0, 7, 28] {
                for neg in [false, true] {
                    amounts.push(make(value, neg, scale));
                }
            }
        }
    }
    match mode {
        "create" => {
            tx.insert("previous", &previous, 71)?;
            tx.insert("range", small, 1)?;
            tx.insert("range", large, 2)?;
            for (i, &key) in amounts.iter().enumerate() {
                tx.insert("amounts", key, i as i32)?;
            }
            tx.commit()?;
        }
        "edit" => {
            for (i, &key) in amounts.iter().enumerate() {
                match i % 3 {
                    0 => {
                        assert!(tx.remove_key("amounts", key)?);
                    }
                    1 => {
                        tx.insert("amounts", key, -(i as i32))?;
                    }
                    _ => {}
                }
            }
            tx.commit()?;
        }
        "read" => {}
        _ => panic!("invalid decimal operation"),
    }
    assert!(!DecimalBits::is_canonical_key(&previous)?);
    let prior = tx
        .select_forward::<Decimal, i32>("previous")?
        .next()
        .unwrap()?;
    assert_eq!(
        prior.key,
        Decimal {
            coefficient: 9_999_999_999_999_960_065,
            scale: 0
        }
    );
    assert_eq!(prior.value()?, Some(71));
    assert_eq!(
        tx.select::<_, i32>("previous", previous)?.value()?,
        Some(71)
    );
    assert!(!tx.select::<_, i32>("previous", prior.key)?.exists());
    println!("prior {} raw=71 typed=missing", prior.key.coefficient);
    let ids = tx
        .select_forward::<DecimalBits, i32>("range")?
        .map(|row| Ok(row?.value()?.unwrap().to_string()))
        .collect::<Result<Vec<_>>>()?;
    println!("forward {}", ids.join(","));
    let scan = Scan::default().start(small, true)?.stop(large, true)?;
    let rows = tx
        .scan::<DecimalBits, i32>("range", scan)?
        .collect::<Result<Vec<_>>>()?;
    println!("inclusive {}", rows.len());
    for r in tx.select_forward::<Vec<u8>, i32>("amounts")? {
        let r = r?;
        assert!(DecimalBits::is_canonical_key(&r.key)?);
        println!(
            "raw {} {}",
            BytesProcessing::to_hex(&r.key),
            r.value()?.unwrap()
        );
    }
    for r in tx.select_forward::<DecimalBits, i32>("amounts")? {
        let r = r?;
        assert_eq!(tx.select::<_, i32>("amounts", r.key)?.value()?, r.value()?);
        let [lo, mid, hi, flags] = r.key.0;
        println!(
            "typed {lo:08X}{mid:08X}{hi:08X}{flags:08X} {}",
            r.value()?.unwrap()
        );
    }
    for (i, &key) in amounts.iter().enumerate() {
        let hit = tx.select::<_, i32>("amounts", key)?.value()?;
        println!(
            "find {i} {}",
            hit.map_or_else(|| "none".into(), |v| v.to_string())
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, path] = args.as_slice() {
        return disk(mode, path);
    }
    let mut output = BufWriter::new(std::io::stdout().lock());
    let mut g = Group::default();
    let edges = thresholds()?;
    for &n in &edges {
        g.bits(make(n, false, 0));
    }
    g.flush(&mut output, "thresholds")?;
    g.bytes(&None::<DecimalBits>.encode()?);
    let mut power = 1;
    for (j, &n) in edges.iter().enumerate() {
        for offset in 0..=64 {
            g.scales((n + MASK + 1 + offset - 32) & MASK)?;
            if j >= 15 {
                g.scales((power + MASK + 1 + offset - 32) & MASK)?;
            }
        }
        power *= 10;
    }
    for i in 0..96 {
        let bit = 1u128 << i;
        for value in [bit - 1, bit, bit + 1] {
            g.scales(value)?;
        }
    }
    let mut seed = 17u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        u128::from(seed)
    };
    for i in 0..32768 {
        let n = next() | (next() << 32) | (next() << 64);
        g.encode(make(n, i & 1 == 1, (i % 29) as u8))?;
    }
    g.flush(&mut output, "decimal-write")?;
    for nullable in [false, true] {
        g.read(None, nullable);
        for n in 0..=32 {
            g.read(Some(&[0xab; 32][..n]), nullable);
        }
        for m in 0..=255 {
            let mut field = make(15, false, 1).encode()?;
            if nullable {
                field.insert(0, m)
            } else {
                field[0] = m;
            }
            g.read(Some(&field), nullable);
        }
        for n in [1, MASK / 10, MASK] {
            for neg in [false, true] {
                let mut field = [0u8; 16];
                field[0] = 1;
                field[1] = if neg { 0 } else { 128 };
                let coeff = if neg { !n } else { n };
                field[2..14].copy_from_slice(&coeff.to_be_bytes()[4..]);
                for i in 0..=u16::MAX {
                    field[14..].copy_from_slice(&i.to_be_bytes());
                    g.read(Some(&field[usize::from(!nullable)..]), nullable);
                }
            }
        }
        g.flush(
            &mut output,
            if nullable {
                "decimal-null"
            } else {
                "decimal-read"
            },
        )?;
    }
    output.flush()
}
