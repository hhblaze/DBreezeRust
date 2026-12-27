//! Allocation traffic for Brotli Optimal and SmallestSize, excluding preparation and decoding.
use bench_alloc::allocated;
use dbreeze::{
    Result,
    utils::{
        CompressionBrotli as B,
        CompressionLevel::{Optimal, SmallestSize},
    },
};

fn main() -> Result<()> {
    let smallest = match std::env::args().nth(1).as_deref() {
        Some("--smallest") => true,
        None => false,
        Some(_) => panic!("expected --smallest or no option"),
    };
    let level = if smallest { SmallestSize } else { Optimal };
    let lengths: &[usize] = if smallest {
        &[
            0, 543, 544, 65536, 131026, 131072, 131088, 131089, 262145, 1048576,
        ]
    } else {
        &[
            0, 1, 7, 9, 16, 64, 256, 1024, 4096, 65535, 65536, 65537, 131089, 524288, 1048575,
            1048576, 1048577,
        ]
    };
    for &n in lengths {
        let mut v = 135790246u32;
        let data = (0..n)
            .map(|i| {
                if smallest {
                    // Shorter lengths near 131089 start at 63, 17 or 1.
                    let start = if (131026..=131089).contains(&n) {
                        131089 - n
                    } else {
                        0
                    };
                    let pos = (i + start) as u64;
                    return ((pos * pos / 8) ^ pos ^ (pos >> 8)) as u8;
                }
                v = v.wrapping_mul(1664525).wrapping_add(1013904223);
                (v >> 24) as u8 & if i / 8192 % 2 == 0 { 1 } else { 15 }
            })
            .collect::<Vec<_>>();
        for mode in ["array", "stream"] {
            for run in 0..6 {
                let before = allocated();
                let packed = if mode == "array" {
                    B::compress_bytes(&data, level)?
                } else {
                    let mut out = Vec::new();
                    let written = B::compress_stream(&mut data.as_slice(), &mut out, level)?;
                    assert_eq!(written, out.len() as u64);
                    out
                };
                let bytes = allocated() - before;
                if run == 0 {
                    assert_eq!(B::decompress_bytes(&packed, n)?, data);
                } else {
                    println!("{n},{mode},{},{bytes},{}", run - 1, packed.len());
                }
            }
        }
    }
    Ok(())
}
