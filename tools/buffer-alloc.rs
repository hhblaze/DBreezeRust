//! Consume exactly the same compressed bytes as the reference DLL.
use dbreeze::{
    Result,
    utils::{BytesProcessing as B, FromDbBytes, compression::gzip_decompress_net8},
};
use std::{hint::black_box, path::PathBuf};

fn sample<T>(name: &str, count: usize, f: impl Fn() -> Result<T>, expected: T) -> Result<()>
where
    T: PartialEq,
{
    assert!(f()? == expected);
    for pass in 0..=5 {
        let start = bench_alloc::allocated();
        for _ in 0..count {
            black_box(f()?);
        }
        let bytes = bench_alloc::allocated() - start;
        if pass != 0 {
            println!("{name},{pass},{count},{bytes}");
        }
    }
    Ok(())
}
fn gzip_lifetime(input: &[u8]) -> Result<()> {
    use bench_alloc::allocation_totals;
    let measure = || -> Result<(usize, usize)> {
        let start = allocation_totals();
        let data = gzip_decompress_net8(Some(black_box(input)), 1)?;
        assert_eq!(data.as_deref(), Some(&[55][..]));
        drop(black_box(data));
        let end = allocation_totals();
        Ok((end.0 - start.0, end.1 - start.1))
    };
    for trial in 0..=5 {
        let start = allocation_totals();
        let (first, next) = std::thread::scope(|scope| {
            scope
                .spawn(|| -> Result<_> { Ok((measure()?, measure()?)) })
                .join()
                .unwrap()
        })?;
        let end = allocation_totals();
        if trial != 0 {
            println!(
                "{trial},{},{},{},{},{},{}",
                first.0,
                first.1,
                next.0,
                next.1,
                end.0 - start.0,
                end.1 - start.1
            );
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).unwrap());
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--gzip-lifetime")) {
        return gzip_lifetime(&std::fs::read(dir.join("gzip1"))?);
    }
    let text = "ab🌳水".repeat(8192);
    for (name, ascii) in [("ascii", true), ("utf8", false)] {
        let expected = std::fs::read(dir.join(name))?;
        sample(
            name,
            10000,
            || B::fixed_size_column(Some(black_box(&text)), 13, ascii),
            expected,
        )?;
    }
    sample(
        "char",
        10000,
        || B::first_utf16_unit(black_box(&[0, 216, 0, 220])),
        0xd800,
    )?;
    sample(
        "i32",
        10000,
        || Option::<i32>::from_db_bytes(black_box(&[1, 128, 0, 0, 1])),
        Some(1),
    )?;
    sample(
        "hex",
        10000,
        || Ok(B::hex_separated(black_box(&[1, 208, 171]), " ")),
        String::from("01 D0 AB"),
    )?;
    for n in [1, 4096, 65535, 65536, 65537, 1048576] {
        let name = format!("gzip{n}");
        let bytes = std::fs::read(dir.join(&name))?;
        sample(
            &name,
            (1048576 / n).clamp(4, 256),
            || gzip_decompress_net8(Some(black_box(&bytes)), n),
            Some(vec![55; n]),
        )?;
    }
    Ok(())
}
