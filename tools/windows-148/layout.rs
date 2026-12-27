use dbreeze::{CacheOptions, Configuration, DBreezeEngine, Result};
use std::path::Path;
use std::time::Instant;

fn read_points(db: &DBreezeEngine, keys: &[i32], workers: usize, expected: i64) -> Result<u128> {
    let timer = Instant::now();
    let sum = std::thread::scope(|s| -> Result<i64> {
        let mut threads = Vec::new();
        for part in keys.chunks_exact(keys.len() / workers) {
            threads.push(s.spawn(move || -> Result<i64> {
                let tx = db.get_transaction()?;
                let mut total = 0;
                for &k in part {
                    let row = tx.select::<i64, Vec<u8>>("kv", k as i64)?;
                    assert!(row.exists());
                    let v = row.value()?.unwrap();
                    total += 1 + v[0] as i64 * 257 + v[255] as i64;
                }
                Ok(total)
            }));
        }
        threads.into_iter().map(|h| h.join().unwrap()).sum()
    })?;
    let ns = timer.elapsed().as_nanos();
    assert_eq!(sum, expected);
    Ok(ns)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let bytes = std::fs::read(&args[2])?;
    let mut ints = bytes
        .chunks_exact(4)
        .map(|p| i32::from_le_bytes(p.try_into().unwrap()));
    let size = ints.next().unwrap();
    let order: Vec<_> = ints.take(size as usize).collect();
    let sample: Vec<_> = std::fs::read(&args[4])?
        .chunks_exact(8)
        .take(size as usize)
        .map(|p| i32::try_from(i64::from_le_bytes(p.try_into().unwrap())).unwrap())
        .collect();
    let pool: Vec<Vec<u8>> = (0..4096)
        .map(|i| {
            (0..256)
                .map(|j| (i * 31 + j * 17 + (i >> 8)) as u8)
                .collect()
        })
        .collect();
    for n in [4000, size] {
        let home = Path::new(&args[1]).join(n.to_string());
        for table in args[3].split(',').chain(["large"]) {
            let keys: Vec<_> = match table {
                "ordered" => (0..n).collect(),
                "large" => (0..n * 10).collect(),
                _ => order.iter().copied().filter(|k| *k < n).collect(),
            };
            let db = DBreezeEngine::open(home.join(table))?;
            let mut tx = db.get_transaction()?;
            for k in keys {
                tx.insert("kv", k as i64, pool[k as usize & 4095].as_slice())?;
            }
            tx.commit()?;
        }
        for table in args[3].split(',') {
            let db = DBreezeEngine::open(home.join(table))?;
            let mut tx = db.get_transaction()?;
            tx.values_lazy_loading_is_on = false;
            let mut sum = 0i64;
            let mut count = 0;
            let timer = Instant::now();
            for row in tx.select_forward::<i64, Vec<u8>>("kv")? {
                let row = row?;
                assert_eq!(row.key, count);
                count += 1;
                let v = row.value()?.unwrap();
                sum += 1 + v[0] as i64 * 257 + v[255] as i64;
            }
            let ns = timer.elapsed().as_nanos();
            assert_eq!(count, n as i64);
            if n == size {
                println!("{table},{n},{ns},{sum}");
            }
        }
        for table in ["ordered", "large"] {
            let keys: Vec<_> = if table == "large" && n == size {
                sample.clone()
            } else {
                order.iter().copied().filter(|k| *k < n).collect()
            };
            let expected: i64 = keys
                .iter()
                .map(|&k| {
                    let v = &pool[k as usize & 4095];
                    1 + v[0] as i64 * 257 + v[255] as i64
                })
                .sum();
            for workers in if args[3].starts_with("ordered") {
                [1, 4]
            } else {
                [4, 1]
            } {
                let db = &DBreezeEngine::open(home.join(table))?;
                let ns = read_points(db, &keys, workers, expected)?;
                if n == size {
                    println!("{table}{workers},{n},{ns},{expected}");
                }
            }
            if table == "large" && n == size {
                // Independent paired passes. Keep the decoded-node budget unchanged.
                assert_eq!(CacheOptions::default().page_slots, 8192);
                for mib in if args[3].starts_with("ordered") {
                    [32, 320]
                } else {
                    [320, 32]
                } {
                    let db = DBreezeEngine::with_cache(
                        Configuration {
                            folder: Some(home.join(table)),
                            ..Default::default()
                        },
                        CacheOptions {
                            page_slots: mib * 256,
                            ..Default::default()
                        },
                    )?;
                    for pass in 1..=2 {
                        let ns = read_points(&db, &keys, 4, expected)?;
                        let bytes = db.cache_usage()?.page_bytes;
                        println!("cache{mib}_{pass},{n},{ns},{expected},{bytes}");
                    }
                }
            }
        }
    }
    Ok(())
}
