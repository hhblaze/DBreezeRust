//! Compare the requested allocation sizes of the individual field operations.
//! No elapsed times from this instrumented executable are used.
use bench_alloc::allocated;
use dbreeze::{
    Decode, Encode, Key, Result,
    data_types::{DateTime, DecimalBits},
};
use std::hint::black_box;

fn run<T: Key + Decode + Copy>(label: &str, values: &[T]) -> Result<()>
where
    Option<T>: Encode,
{
    let fields = values
        .iter()
        .map(Encode::encode)
        .collect::<Result<Vec<_>>>()?;
    let width = fields[0].len();
    let mut scratch = [0; 16];
    for (v, b) in values.iter().zip(&fields) {
        assert_eq!(b.len(), width);
        assert_eq!(v.key_bytes(&mut scratch)?.as_ref(), b);
        assert_eq!(Some(*v).encode()?[1..], b[..]);
    }
    for trial in -1..5 {
        for op in ["key", "decode", "encode", "some"] {
            let before = allocated();
            match op {
                "key" => {
                    for v in values {
                        black_box(black_box(v).key_bytes(black_box(&mut scratch))?);
                    }
                }
                "decode" => {
                    for b in &fields {
                        black_box(T::decode(black_box(b))?);
                    }
                }
                "encode" => {
                    for v in values {
                        black_box(black_box(v).encode()?);
                    }
                }
                "some" => {
                    for v in values {
                        black_box(black_box(Some(*v)).encode()?);
                    }
                }
                _ => unreachable!(),
            }
            let bytes = allocated() - before;
            if trial >= 0 {
                println!("{label},{op},{trial},{},{width},{bytes}", values.len());
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let nums = (0..10000u32)
        .map(|i| i.wrapping_mul(2654435761))
        .collect::<Vec<_>>();
    run("i32", &nums.iter().map(|&x| x as i32).collect::<Vec<_>>())?;
    run(
        "date",
        &nums
            .iter()
            .map(|&x| DateTime(u64::from(x) * 1000000))
            .collect::<Vec<_>>(),
    )?;
    run(
        "char",
        &nums
            .iter()
            .map(|&x| char::from_u32(x % 0xd800).unwrap())
            .collect::<Vec<_>>(),
    )?;
    run(
        "single",
        &nums
            .iter()
            .map(|&x| (x as i32 as f32) / 16.0)
            .collect::<Vec<_>>(),
    )?;
    run(
        "double",
        &nums
            .iter()
            .map(|&x| (x as i32 as f64) / 16.0)
            .collect::<Vec<_>>(),
    )?;
    run(
        "decimal",
        &nums
            .iter()
            .map(|&x| DecimalBits([x, x.reverse_bits(), 0, (x & 0x80000000) | ((x % 29) << 16)]))
            .collect::<Vec<_>>(),
    )?;
    Ok(())
}
