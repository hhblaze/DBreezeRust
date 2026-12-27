//! Allocation traffic for a one-byte disk update and commit.
use bench_alloc::allocated;
use dbreeze::{DBreezeEngine, Result};
use std::path::PathBuf;
fn main() -> Result<()> {
    let base = PathBuf::from(std::env::args_os().nth(1).expect("fresh directory"));
    std::fs::create_dir(&base)?;
    for size in [4096usize, 65536, 2097152, 8388608] {
        let mut expected = vec![7u8; size];
        for name in ["main", "child"] {
            expected.fill(7);
            let dir = base.join(format!("{size}-{name}"));
            let db = DBreezeEngine::open(dir)?;
            let mut tx = db.get_transaction()?;
            let link = if name == "main" {
                tx.insert("t", 3, expected.as_slice())?
            } else {
                tx.insert_table("t", 1, 0)?
                    .insert_or_skip(3, expected.as_slice(), false)?
            }
            .pointer;
            tx.commit()?;
            for run in 0..6 {
                let pos = size / 2 + run;
                let mut data = [run as u8];
                let before = allocated();
                let p = if name == "main" {
                    tx.insert_part("t", 3, &data[..], pos as u32)?
                } else {
                    tx.insert_table("t", 1, 0)?
                        .insert_part(3, &data[..], pos as u32)?
                }
                .pointer;
                data[0] = 0xff;
                std::hint::black_box(&data);
                let patch = allocated() - before;
                tx.commit()?;
                let bytes = allocated() - before;
                assert_eq!(p, link);
                expected[pos] = run as u8;
                let row = if name == "main" {
                    tx.select::<_, Vec<u8>>("t", 3)?
                } else {
                    tx.select_table("t", 1, 0)?.select_row::<_, Vec<u8>>(3)?
                };
                assert_eq!(row.link_to_value(), Some(link));
                assert_eq!(row.value_bytes()?, Some(expected.as_slice()));
                if run > 0 {
                    println!(
                        "{size},{name},{},{bytes},{patch},{}",
                        run - 1,
                        bytes - patch
                    );
                }
            }
        }
    }
    Ok(())
}
