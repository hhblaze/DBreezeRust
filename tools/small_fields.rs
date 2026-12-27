//! Binary field observations, in the same input order as SmallFields.cs.
//! Output carries Rust symbols and types. The reference reports its own
//! MethodInfo signatures independently.
use dbreeze::{
    Encode, Result,
    utils::{BytesProcessing as B, FromDbBytes, LittleEndian},
};
use std::io::{BufWriter, Write};

fn main() -> Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    fn scan(
        out: &mut impl Write,
        path: &str,
        ty: &str,
        width: u32,
        read: impl Fn(&[u8]) -> Result<Option<u16>>,
    ) -> Result<()> {
        let count = 1u32 << (width * 8);
        writeln!(out, "{path}\t{ty}\t{count}\t3")?;
        for i in 0..count {
            let raw = i.to_le_bytes();
            let value = read(&raw[..width as usize])?.map_or(65536, u32::from);
            out.write_all(&value.to_le_bytes()[..3])?;
        }
        let mut edge = |input: &[u8]| -> Result<()> {
            let value = match read(input) {
                Ok(Some(n)) => u32::from(n),
                Ok(None) => 65536,
                Err(_) => 65537,
            };
            out.write_all(&value.to_le_bytes()[..3])
        };
        edge(&[])?;
        for len in 1..=5 {
            if len == width as usize {
                continue;
            }
            for &tail in if len > 2 {
                &[0, 255, 220][..]
            } else {
                &[0][..]
            } {
                let mut input = [tail; 5];
                for i in 0..if len == 1 { 256u32 } else { 65536u32 } {
                    input[..2].copy_from_slice(&(i as u16).to_le_bytes());
                    edge(&input[..len])?;
                }
            }
        }
        Ok(())
    }
    macro_rules! fields {
        ($ty:ty,$width:literal,$count:expr,$sample:expr,$write:path,$read:path,$encoder:literal,$decoder:literal,$opt_width:expr) => {{
            let sample: fn(u32) -> $ty = $sample;
            let name = stringify!($ty);
            let nullable = concat!("Option<", stringify!($ty), ">");
            writeln!(out, "{}\t{name}\t{}\t{}", $encoder, $count, $width)?;
            for i in 0..$count {
                let v = $write(sample(i))?;
                assert_eq!(v.len(), $width);
                out.write_all(&v)?;
            }
            writeln!(
                out,
                "{}\t{nullable}\t{}\t{}",
                $encoder,
                $count + 1,
                $opt_width
            )?;
            for i in 0..=$count {
                let v = $write(i.checked_sub(1).map(sample))?;
                assert_eq!(v.len(), $opt_width);
                out.write_all(&v)?;
            }
            scan(&mut out, $decoder, name, $width, |raw| {
                let v: $ty = $read(raw)?;
                Ok(Some(v as u16))
            })?;
            scan(&mut out, $decoder, nullable, $opt_width, |raw| {
                let v: Option<$ty> = $read(raw)?;
                Ok(v.map(|n| n as u16))
            })?;
        }};
    }
    fn encode(x: impl Encode) -> Result<Vec<u8>> {
        x.encode()
    }
    fn little(x: impl LittleEndian) -> Result<Vec<u8>> {
        Ok(x.to_db_le().as_ref().to_vec())
    }
    macro_rules! big {
        ($t:ty,$width:literal,$n:expr,$sample:expr,$opt_width:expr) => {
            fields!(
                $t,
                $width,
                $n,
                $sample,
                encode,
                FromDbBytes::from_db_bytes,
                "data_types::Encode::encode",
                "utils::FromDbBytes::from_db_bytes",
                $opt_width
            )
        };
    }
    big!(bool, 1, 2u32, |x| x == 1, 1);
    big!(u8, 1, 256u32, |x| x as u8, 2);
    big!(i8, 1, 256u32, |x| x as i8, 2);
    big!(i16, 2, 65536u32, |x| x as i16, 3);
    big!(u16, 2, 65536u32, |x| x as u16, 3);
    macro_rules! little16 {
        ($ty:ty) => {
            fields!(
                $ty,
                2,
                65536u32,
                |x| x as $ty,
                little,
                LittleEndian::from_db_le,
                "utils::LittleEndian::to_db_le",
                "utils::LittleEndian::from_db_le",
                3
            )
        };
    }
    little16!(i16);
    little16!(u16);
    writeln!(
        out,
        "utils::BytesProcessing::utf16_unit_bytes\tu16\t65536\t2"
    )?;
    for unit in 0..=u16::MAX {
        out.write_all(&B::utf16_unit_bytes(unit))?;
    }
    writeln!(
        out,
        "utils::BytesProcessing::nullable_utf16_unit_bytes\tOption<u16>\t65537\t3"
    )?;
    for unit in std::iter::once(None).chain((0..=u16::MAX).map(Some)) {
        out.write_all(&B::nullable_utf16_unit_bytes(unit))?;
    }
    scan(
        &mut out,
        "utils::BytesProcessing::first_utf16_unit",
        "u16",
        2,
        |b| B::first_utf16_unit(b).map(Some),
    )?;
    scan(
        &mut out,
        "utils::FromDbBytes::from_db_bytes",
        "Option<char>",
        3,
        |b| Ok(Option::<char>::from_db_bytes(b)?.map(|x| x as u16)),
    )?;
    out.flush()
}
