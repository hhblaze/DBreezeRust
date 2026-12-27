//! Include the independent nullable array input as well as nullable values.
use dbreeze::{
    Result,
    data_types::{DateTime, DecimalBits},
    utils::{BytesProcessing, FieldError, FromDbBytes, LittleEndian},
};
use std::io::{BufWriter, Write};
fn test(
    out: &mut impl Write,
    path: &str,
    ty: &str,
    read: impl Fn(Option<&[u8]>) -> Result<Option<u128>>,
) -> Result<()> {
    writeln!(out, "{path}\t{ty}")?;
    let mut observe = |bytes: Option<&[u8]>| -> Result<()> {
        let (tag, value) = match read(bytes) {
            Ok(Some(n)) => (0, n),
            Ok(None) => (1, 0),
            Err(e) => match FieldError::from_io(&e) {
                Some(FieldError::IndexOutOfRange) => (2, 0),
                Some(FieldError::NullReference) => (3, 0),
                Some(FieldError::ArgumentNull) => (4, 0),
                Some(FieldError::ArgumentOutOfRange) => (5, 0),
                Some(FieldError::Overflow) => (6, 0),
                Some(FieldError::Argument) => (7, 0),
                _ => return Err(e),
            },
        };
        out.write_all(&[tag])?;
        out.write_all(&value.to_le_bytes()[..if ty.contains("DecimalBits") { 16 } else { 8 }])
    };
    observe(None)?;
    for len in 0..=17 {
        let mut bytes = vec![0; len];
        for seed in 0..=255 {
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = (seed + i * 173) as u8;
            }
            observe(Some(&bytes))?;
        }
    }
    for len in [31, 256, 4095, 4096, 65535, 65536, 1048577] {
        let mut input = vec![0; len];
        for b in [0, 1, 128, 255] {
            input.fill(b);
            observe(Some(&input))?;
        }
    }
    if ty.contains("DecimalBits") {
        for sign in [0, 128] {
            for fill in [0, 0x33, 255] {
                let mut data = [fill; 16];
                data[0] = 1;
                data[1] = sign;
                for service in 0..=u16::MAX {
                    data[14..].copy_from_slice(&service.to_be_bytes());
                    observe(Some(&data[usize::from(ty == "DecimalBits")..]))?;
                }
            }
        }
    }
    if ty == "utf16" {
        for unit in 0xd800u16..=0xdbff {
            let [a, b] = unit.to_le_bytes();
            for second in 0xdc00u16..=0xdfff {
                let [c, d] = second.to_le_bytes();
                observe(Some(&[a, b, c, d]))?;
            }
            for d in 0..=255 {
                observe(Some(&[a, b, 0x55, d]))?;
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    macro_rules! fields {
        ($t:ty,$u:ty,$func:ident,$label:literal) => {
            test(&mut out, $label, stringify!($t), |b| {
                Ok(Some(<$t>::$func(b)? as $u as u128))
            })?;
            test(
                &mut out,
                $label,
                concat!("Option<", stringify!($t), ">"),
                |b| Ok(Option::<$t>::$func(b)?.map(|x| x as $u as u128)),
            )?;
        };
    }
    macro_rules! big {
        ($t:ty,$u:ty) => {
            fields!(
                $t,
                $u,
                from_optional_db_bytes,
                "utils::FromDbBytes::from_optional_db_bytes"
            );
        };
    }
    macro_rules! little {
        ($t:ty,$u:ty) => {
            fields!(
                $t,
                $u,
                from_optional_db_le,
                "utils::LittleEndian::from_optional_db_le"
            );
        };
    }
    big!(bool, u8);
    test(
        &mut out,
        "utils::BytesProcessing::first_utf16_unit_from_array",
        "utf16",
        |b| {
            Ok(Some(u128::from(
                BytesProcessing::first_utf16_unit_from_array(b)?,
            )))
        },
    )?;
    test(
        &mut out,
        "utils::FromDbBytes::from_optional_db_bytes",
        "Option<char>",
        |b| Ok(Option::<char>::from_optional_db_bytes(b)?.map(|c| c as u128)),
    )?;
    big!(u8, u8);
    big!(i8, u8);
    big!(i16, u16);
    big!(u16, u16);
    little!(i16, u16);
    little!(u16, u16);
    big!(i32, u32);
    big!(u32, u32);
    little!(i32, u32);
    little!(u32, u32);
    big!(i64, u64);
    big!(u64, u64);
    little!(i64, u64);
    little!(u64, u64);
    macro_rules! typed {
        ($ty:ty,$repr:expr) => {
            test(
                &mut out,
                "utils::FromDbBytes::from_optional_db_bytes",
                stringify!($ty),
                |b| Ok(Some(($repr)(<$ty>::from_optional_db_bytes(b)?))),
            )?;
            test(
                &mut out,
                "utils::FromDbBytes::from_optional_db_bytes",
                concat!("Option<", stringify!($ty), ">"),
                |b| Ok(Option::<$ty>::from_optional_db_bytes(b)?.map($repr)),
            )?;
        };
    }
    typed!(f32, |f: f32| f.to_bits() as u128);
    typed!(f64, |f: f64| f.to_bits() as u128);
    typed!(DateTime, |t: DateTime| t.0 as u128);
    test(
        &mut out,
        "utils::BytesProcessing::decode_legacy_date_from_array",
        "DateTime",
        |b| {
            Ok(Some(
                BytesProcessing::decode_legacy_date_from_array(b)?.0 as u128,
            ))
        },
    )?;
    test(
        &mut out,
        "utils::BytesProcessing::dynamic_u64_from_array",
        "u64",
        |b| Ok(Some(BytesProcessing::dynamic_u64_from_array(b)? as u128)),
    )?;
    typed!(DecimalBits, |bits: DecimalBits| bits
        .0
        .into_iter()
        .rev()
        .fold(0u128, |n, w| (n << 32) | u128::from(w)));
    out.flush()
}
