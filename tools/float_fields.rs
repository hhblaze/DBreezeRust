use dbreeze::{
    Decode, Encode, Key, Result,
    utils::{FieldError, FromDbBytes},
};
use std::io::{BufWriter, Write};
fn main() -> Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    assert_eq!(None::<f32>.encode()?, [0; 5]);
    assert_eq!(None::<f64>.encode()?, [0; 10]);
    macro_rules! fields {
        ($emit:ident,$t:ty,$width:literal,$bits:literal,$services:literal,$code:expr,$tag:literal) => {
            fn $emit(out: &mut impl Write, raw: u64) -> Result<()> {
                let value = <$t>::from_bits(raw as _);
                let mut data = [0u8; 1 + $width + std::mem::size_of::<$t>()];
                if value.is_finite() {
                    let field = value.encode()?;
                    let mut scratch = [0; 16];
                    let bytes = value.key_bytes(&mut scratch)?;
                    assert_eq!(field, bytes.as_ref());
                    let opt = Some(value).encode()?;
                    assert_eq!(opt[0], 1);
                    assert_eq!(&opt[1..], field);
                    data[1..=$width].copy_from_slice(&field);
                    data[1 + $width..]
                        .copy_from_slice(&<$t>::decode(&field)?.to_bits().to_le_bytes());
                } else {
                    for r in [value.encode(), Some(value).encode()] {
                        assert_eq!(FieldError::from_io(&r.unwrap_err()), Some($code));
                    }
                    data[0] = $tag;
                }
                out.write_all(&data)?;
                Ok(())
            }
            let mask = (1u64 << $bits) - 1;
            let mut state = 0xABC123u64;
            for service in 0u64..$services {
                for sample in 0u64..128 {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    let fraction = match sample {
                        0..=7 => sample,
                        8..=15 => mask - (sample - 8),
                        16..=23 => (1u64 << ($bits - 1)) + sample - 20,
                        _ => state >> (64 - $bits),
                    };
                    let raw = (service << $bits) | fraction;
                    $emit(&mut out, raw)?;
                }
            }
        };
    }
    fields!(single, f32, 4, 23, 512, FieldError::ArgumentOutOfRange, 1);
    fields!(double, f64, 9, 52, 4096, FieldError::Argument, 2);
    macro_rules! edges {
        ($emit:ident,$t:ty,$uint:ty,$bias:literal,$max:literal,$power:literal,$bits:literal) => {
            let mut near = |bits: $uint| -> Result<()> {
                for offset in -2..=2 {
                    let n = (bits as i64 + offset).max(0) as $uint;
                    for raw in [n, n | (1 << (<$uint>::BITS - 1))] {
                        out.write_all(&raw.to_le_bytes())?;
                        $emit(&mut out, raw as u64)?;
                    }
                }
                Ok(())
            };
            for p in -$bias..=$max {
                near(format!("1e{p}").parse::<$t>().unwrap().to_bits())?;
            }
            let power: u64 = $power;
            let cap = (1u64 << $bits) - 1;
            let (mut k, mut five) = (1, 5);
            while five < 10 * power {
                let first = power.div_ceil(five) | 1;
                let upper = cap.min((power * 10 - 1) / five);
                let last = upper - 1 + (upper & 1);
                // Only the first and last eight odd numerators are needed
                // for large intervals. All of them fit exactly in the type.
                let mut q = first;
                while q <= last {
                    if q == first + 16 && last > q + 16 {
                        q = last - 14;
                    }
                    near(((q as $t) / ((1u64 << k) as $t)).to_bits())?;
                    q += 2;
                }
                k += 1;
                five *= 5;
            }
        };
    }
    edges!(single, f32, u32, 45, 38, 10_000_000, 24);
    edges!(double, f64, u64, 324, 308, 1_000_000_000_000_000, 53);
    macro_rules! raw_fields {
        ($t:ty,$header:literal,$width:literal,$bias:literal,$upper:literal,$leading:literal) => {
            let limit: i32 = 1 << ($header * 8);
            let mask: u64 = (1 << (8 * ($width - $header))) - 1;
            let mut tag = 0u8;
            let mut read = |service: i32, mut m: u64| -> Result<()> {
                let mut direct = [0u8; $width];
                let mut nullable = [0u8; $width + 1];
                direct[..$header].copy_from_slice(&service.to_be_bytes()[4 - $header..]);
                if service < limit / 2 {
                    m ^= mask;
                }
                direct[$header..].copy_from_slice(&m.to_be_bytes()[8 - ($width - $header)..]);
                nullable[1..].copy_from_slice(&direct);
                nullable[0] = tag;
                let bits = <$t>::from_db_bytes(&direct)?.to_bits();
                let optional = Option::<$t>::from_db_bytes(&nullable)?;
                assert_eq!(optional.map(<$t>::to_bits), (tag != 0).then_some(bits));
                tag = tag.wrapping_add(1);
                out.write_all(&direct)?;
                out.write_all(&bits.to_le_bytes())
            };
            let leading: u64 = $leading;
            let mut state = 17u64;
            for service in 0..limit {
                for m in [0, 1, leading - 1, leading, leading * 10 - 1, mask] {
                    read(service, m)?;
                }
                for _ in 0..2 {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    read(service, state & mask)?;
                }
            }
            for exp in -$bias..=$upper {
                let mut m = 1;
                while m <= mask {
                    for value in [m - 1, m, m + 1] {
                        read(limit / 2 + $bias + exp, value)?;
                        read($upper - exp, value)?;
                    }
                    m *= 10;
                }
            }
        };
    }
    raw_fields!(f32, 1, 4, 45, 38, 1_000_000);
    raw_fields!(f64, 2, 9, 324, 308, 1_000_000_000_000_000);
    out.flush()
}
