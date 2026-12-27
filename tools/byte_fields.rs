use dbreeze::{
    Encode, Result,
    data_types::{DateTime, Decimal},
    utils::{BytesProcessing as B, FromDbBytes, StringProcessing as S},
};

fn scalar<T: Copy + Encode + FromDbBytes + PartialEq + std::fmt::Debug>(v: T) -> Result<()>
where
    Option<T>: Encode + FromDbBytes,
{
    let field = v.encode()?;
    let option = Some(v).encode()?;
    let empty = None::<T>.encode()?;
    let decoded = T::from_db_bytes(&field)?;
    let mut longer = field.clone();
    longer.push(0x55);
    assert_eq!(decoded, T::from_db_bytes(&longer)?);
    let read = Option::<T>::from_db_bytes;
    assert_eq!(read(&option)?, Some(decoded));
    assert_eq!(read(&empty)?, None);
    assert_eq!(read(&option[..option.len() - 1])?, None);
    let mut alternate = option.clone();
    alternate.push(0);
    assert_eq!(read(&alternate)?, None);
    alternate.pop();
    alternate[0] = 255;
    if option.len() == 1 {
        assert_eq!(read(&alternate)?.unwrap().encode()?, [0]);
    } else {
        assert_eq!(read(&alternate)?, Some(decoded));
    }
    let h = B::to_hex;
    println!(
        "field {} {} {} {}",
        h(&field),
        h(&option),
        h(&empty),
        h(&decoded.encode()?)
    );
    Ok(())
}

fn numeric_fields() -> Result<()> {
    use dbreeze::data_types::DecimalBits;
    fn single(v: f32) -> Result<()> {
        let field = v.encode()?;
        println!(
            "single {} {:08X}",
            B::to_hex(&field),
            f32::from_db_bytes(&field)?.to_bits()
        );
        Ok(())
    }
    fn double(v: f64) -> Result<()> {
        let field = v.encode()?;
        println!(
            "double {} {:016X}",
            B::to_hex(&field),
            f64::from_db_bytes(&field)?.to_bits()
        );
        Ok(())
    }
    fn decimal(v: DecimalBits) -> Result<()> {
        let field = v.encode()?;
        let nullable = Some(v).encode()?;
        assert_eq!(DecimalBits::from_db_bytes(&field)?, v);
        assert_eq!(Option::<DecimalBits>::from_db_bytes(&nullable)?, Some(v));
        println!("decimal {} {}", B::to_hex(&field), B::to_hex(&nullable));
        Ok(())
    }
    for f in [
        0.0,
        -0.0,
        f32::from_bits(1),
        -f32::from_bits(1),
        f32::MAX,
        f32::MIN,
        0.1,
        1.2345675,
    ] {
        single(f)?
    }
    for d in [
        0.0,
        -0.0,
        f64::from_bits(1),
        -f64::from_bits(1),
        f64::MAX,
        f64::MIN,
        0.1,
        1.234567890123455,
    ] {
        double(d)?
    }
    for scale in [0, 1, 7, 8, 9, 16, 24, 28] {
        for negative in [false, true] {
            for part in [0, u32::MAX] {
                decimal(DecimalBits([
                    part,
                    part,
                    part,
                    (u32::from(negative) << 31) | (scale << 16),
                ]))?;
            }
        }
    }
    for part in [0u64, 1, 10, 1234, 10000000, (1u64 << 56) - 1] {
        let data = B::concat(&[&[0x81, 0x44], &part.to_be_bytes()[1..]]);
        println!("mantissa {:016X}", f64::from_db_bytes(&data)?.to_bits());
    }
    for part in [0u32, 1, 10, 1234, 10000000, (1u32 << 24) - 1] {
        let mut data = part.to_be_bytes();
        data[0] = 0xad;
        println!("mantissa {:08X}", f32::from_db_bytes(&data)?.to_bits());
    }
    let mut state = 0x3333333312345678u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..512 {
        let mut f = next() as u32;
        let mut d = next();
        if f & 0x7f800000 == 0x7f800000 {
            f ^= 1 << 23
        }
        if d & 0x7ff0000000000000 == 0x7ff0000000000000 {
            d ^= 1 << 52
        }
        single(f32::from_bits(f))?;
        double(f64::from_bits(d))?;
        decimal(DecimalBits([
            next() as u32,
            next() as u32,
            next() as u32,
            ((i & 1) << 31) | ((i % 29) << 16),
        ]))?;
    }
    let mut power = 1i128;
    for _ in 0..29 {
        for coefficient in [power - 1, power, power + 1] {
            decimal(DecimalBits::try_from(Decimal {
                coefficient,
                scale: 0,
            })?)?;
        }
        power *= 10;
    }
    Ok(())
}
pub fn run() -> Result<()> {
    numeric_fields()?;
    for seed in [
        0u64,
        1,
        2,
        127,
        128,
        255,
        256,
        32767,
        32768,
        65535,
        65536,
        2147483647,
        2147483648,
        4294967295,
        0x7654321089abcdef,
        1u64 << 63,
        u64::MAX,
    ] {
        scalar::<u8>(seed as u8)?;
        scalar::<i8>(seed as i8)?;
        scalar::<u16>(seed as u16)?;
        scalar::<i16>(seed as i16)?;
        scalar::<u32>(seed as u32)?;
        scalar::<i32>(seed as i32)?;
        scalar::<u64>(seed)?;
        scalar::<i64>(seed as i64)?;
        scalar::<bool>(seed & 1 != 0)?;
        scalar::<char>(char::from_u32((seed % 0xd800) as u32).unwrap())?;
        scalar::<DateTime>(DateTime(seed % 3155378976000000000))?;
        scalar::<f32>((seed as i64) as f32 / 32.0)?;
        scalar::<f64>((seed as i64) as f64 / 128.0)?;
        scalar::<Decimal>(Decimal {
            coefficient: if seed & 1 == 0 {
                i128::from(seed)
            } else {
                -i128::from(seed)
            },
            scale: (seed % 29) as u8,
        })?;
    }
    let h = B::to_hex;
    let a: &[u8] = &[1, 2, 3];
    let b: &[u8] = &[7, 8];
    let mut dest = [0; 9];
    B::copy_inside(&mut dest, 2, a)?;
    B::copy_inside(&mut dest, 5, &a[1..])?;
    dest.copy_within(2..6, 3);
    println!("copy {}", h(&dest));
    let many = B::concat(&[a, b, &[], &[], a]);
    println!(
        "concat {} {} {} {} {} {}",
        h(&B::concat(&[&[2], &[3]])),
        h(&B::concat(&[&[2], b])),
        h(&B::concat(&[a, &[7]])),
        h(&B::concat(&[b, &[], &[], a])),
        h(&many),
        h(&many)
    );
    let values: &[&dyn Encode] = &[&-42i32, &0x11223344u32, &"abc", &b, &true];
    assert!(B::to_bytes(&[])?.is_none());
    println!(
        "to-bytes - {} {}",
        h(&B::to_bytes(values)?.unwrap()),
        h(&dbreeze::data_types::to_bytes(values)?)
    );
    let mixed: &[&dyn Encode] = &[
        &Some(42i32),
        &Some(Decimal {
            coefficient: 175,
            scale: 2,
        }),
        &Some(255u8),
        &Some(false),
    ];
    assert!(B::to_bytes(&[&None::<i32>]).is_err());
    assert_eq!(B::to_bytes_with_first(&None::<i32>, mixed)?, None);
    let joined = B::to_bytes(mixed)?.unwrap();
    assert_eq!(
        B::to_bytes_with_first(mixed[0], &mixed[1..])?.unwrap(),
        joined
    );
    println!("boxed {} -", h(&joined));
    let inputs: [Option<&[u8]>; 6] = [
        None,
        Some(&[]),
        Some(a),
        Some(b),
        Some(&[1, 2]),
        Some(&[1, 2, 3]),
    ];
    for x in inputs {
        for y in inputs {
            let idx = B::index_of(x.unwrap_or_default(), y.unwrap_or_default())
                .map_or(-1, |i| i as isize);
            let ordering = B::compare(x, y);
            println!(
                "compare {} {} {} {}",
                u8::from(B::equals(x, y)),
                u8::from(ordering.is_lt()),
                u8::from(ordering.is_ge()),
                idx
            );
        }
    }
    for value in ["", "test", "abc", "я", "🐝"] {
        println!(
            "index {}",
            B::index_of_string("abcя🐝test".as_bytes(), value, S::utf8_bytes)
                .map_or(-1, |i| i as isize)
        );
    }
    for unit in [
        0u16, 1, 255, 0xd7ff, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xe000, 0xffff,
    ] {
        let [lo, hi] = unit.to_le_bytes();
        println!(
            "unit {} {} {}",
            h(&B::utf16_unit_bytes(unit)),
            B::first_utf16_unit(&[lo, hi])?,
            B::first_utf16_unit(&[lo, hi, 0, 0xdc])?
        );
    }
    Ok(())
}
