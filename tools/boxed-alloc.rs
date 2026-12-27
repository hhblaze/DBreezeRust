//! Measure only component encoding and concatenation. Field construction,
//! consumer verification and stdout all stay outside the measured loop.
use bench_alloc::allocated;
use dbreeze::{
    Encode, Result,
    data_types::{DateTime, DecimalBits, to_index},
    objects::ObjectIndex,
    utils::BytesProcessing as B,
};
use std::hint::black_box;

fn sample(label: &str, fields: &[&dyn Encode]) -> Result<()> {
    let expected = B::to_bytes(fields)?.unwrap();
    let mut prefix = vec![7];
    prefix.extend_from_slice(&expected);
    assert_eq!(to_index(7, fields)?, prefix);
    assert_eq!(
        B::to_bytes_with_first(fields[0], &fields[1..])?.unwrap(),
        expected
    );
    assert_eq!(ObjectIndex::from_parts(7, fields)?.key, expected);
    if let Some(dir) = std::env::args_os().nth(1) {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{label}.bin")),
            &prefix,
        )?;
    }
    for trial in -1..5 {
        for op in ["array", "receiver", "index", "object"] {
            let before = allocated();
            for _ in 0..10000 {
                let input = black_box(fields);
                match op {
                    "array" => {
                        black_box(B::to_bytes(input)?);
                    }
                    "receiver" => {
                        black_box(B::to_bytes_with_first(input[0], &input[1..])?);
                    }
                    "index" => {
                        black_box(to_index(7, input)?);
                    }
                    "object" => {
                        black_box(ObjectIndex::from_parts(7, input)?);
                    }
                    _ => unreachable!(),
                }
            }
            let bytes = allocated() - before;
            if trial >= 0 {
                println!("{label},{op},{trial},10000,{},{bytes}", expected.len());
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    sample("tiny", &[&1u8])?;
    sample("id", &[&42_i32])?;
    sample("tuple", &[&42_i32, &Some(-9_i64), &true, &"abcdef"])?;
    sample(
        "scalar",
        &[
            &0.5_f64,
            &2_f32,
            &DateTime(20),
            &DecimalBits([7, 0, 0, 0]),
            &Some(88u8),
        ],
    )?;
    sample("bytes", &[&45_i32, &[0x5au8; 4096], &"owner", &999u32])
}
