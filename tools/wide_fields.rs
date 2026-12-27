use dbreeze::{
    Encode, Result,
    data_types::DateTime,
    utils::{BytesProcessing as B, FieldError, FromDbBytes, LittleEndian},
};
use std::io::{BufWriter, Write};

fn words(width: usize) -> impl Iterator<Item = u64> {
    let pairs = (0..width * 8)
        .step_by(16)
        .flat_map(|shift| (0..65536u64).map(move |word| word << shift));
    let bytes = [u64::MAX, 0x55aa55aa55aa55aa]
        .into_iter()
        .flat_map(move |background| {
            (0..width * 8).step_by(8).flat_map(move |shift| {
                (0..256u64).map(move |byte| (background & !(255 << shift)) | (byte << shift))
            })
        });
    pairs.chain(bytes)
}

fn stamp(value: Result<DateTime>) -> Result<[u8; 8]> {
    match value {
        Ok(date) => Ok(date.0.to_le_bytes()),
        Err(e) if FieldError::from_io(&e) == Some(FieldError::ArgumentOutOfRange) => Ok([255; 8]),
        Err(e) => Err(e),
    }
}
fn main() -> Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    macro_rules! fields {
        ($t:ty,$u:ty,$width:literal,$le:literal) => {{
            let w = $width;
            let bias = <$t>::MIN as $u;
            let missing = None::<$t>;
            if $le {
                out.write_all(&missing.to_db_le())?
            } else {
                out.write_all(&missing.encode()?)?
            }
            let mut marked = [0u8; $width + 1];
            for (i, word) in words(w).enumerate() {
                let bits = word as $u;
                let value = bits as $t;
                let input = bits.to_le_bytes();
                marked[0] = 1 + (i % 255) as u8;
                marked[1..].copy_from_slice(&input);
                let check = |plain: &[u8], optional: &[u8]| {
                    let reference = if $le {
                        (bits ^ bias).to_le_bytes()
                    } else {
                        (bits ^ bias).to_be_bytes()
                    };
                    assert_eq!(plain, reference);
                    assert_eq!(optional[0], 1);
                    assert_eq!(&optional[1..], reference);
                };
                let (read, nullable) = if $le {
                    let a = value.to_db_le();
                    let b = Some(value).to_db_le();
                    check(&a, &b);
                    out.write_all(&a)?;
                    out.write_all(&b)?;
                    (
                        <$t>::from_db_le(&input)?,
                        Option::<$t>::from_db_le(&marked)?.unwrap(),
                    )
                } else {
                    let a = value.encode()?;
                    let b = Some(value).encode()?;
                    check(&a, &b);
                    out.write_all(&a)?;
                    out.write_all(&b)?;
                    (
                        <$t>::from_db_bytes(&input)?,
                        Option::<$t>::from_db_bytes(&marked)?.unwrap(),
                    )
                };
                assert_eq!(read, nullable);
                assert_eq!(
                    read as $u,
                    (if $le { bits } else { bits.swap_bytes() }) ^ bias
                );
                out.write_all(&(read as $u as u64).to_le_bytes())?;
                out.write_all(&(nullable as $u as u64).to_le_bytes())?;
            }
        }};
    }
    fields!(i32, u32, 4, false);
    fields!(u32, u32, 4, false);
    fields!(i32, u32, 4, true);
    fields!(u32, u32, 4, true);
    fields!(i64, u64, 8, false);
    fields!(u64, u64, 8, false);
    fields!(i64, u64, 8, true);
    fields!(u64, u64, 8, true);
    const LIMIT: u64 = 3_155_378_976_000_000_000;
    out.write_all(&None::<DateTime>.encode()?)?;
    for (i, n) in words(8)
        .chain([
            0,
            1,
            LIMIT - 2,
            LIMIT - 1,
            LIMIT,
            LIMIT + 1,
            1 << 63,
            u64::MAX,
        ])
        .enumerate()
    {
        let value = DateTime(n % LIMIT);
        out.write_all(&value.encode()?)?;
        out.write_all(&Some(value).encode()?)?;
        out.write_all(&B::encode_legacy_date(value)?)?;
        let plain = n.to_be_bytes();
        let legacy = (n ^ (1 << 63)).to_be_bytes();
        let mut marked = [0; 9];
        marked[0] = 1 + (i % 255) as u8;
        marked[1..].copy_from_slice(&plain);
        for answer in [
            DateTime::from_db_bytes(&plain),
            Option::<DateTime>::from_db_bytes(&marked).map(Option::unwrap),
            B::decode_legacy_date(&legacy),
        ] {
            let bytes = stamp(answer)?;
            assert_eq!(bytes, if n < LIMIT { n.to_le_bytes() } else { [255; 8] });
            out.write_all(&bytes)?;
        }
    }
    for len in 0..=256 {
        let mut data = vec![0; len];
        let mut send = |data: &[u8]| out.write_all(&B::dynamic_u64(data).to_le_bytes());
        send(&data)?;
        data.fill(255);
        send(&data)?;
        for (i, b) in data.iter_mut().enumerate() {
            *b = i as u8;
        }
        send(&data)?;
        for k in 0..len {
            data.fill(0);
            data[k] = 255;
            send(&data)?;
        }
    }
    out.flush()
}
