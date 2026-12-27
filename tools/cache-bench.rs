use dbreeze::{DBreezeEngine, Result};
use std::time::Instant;

fn permutation(n: i32, mut seed: u32) -> Vec<i32> {
    let mut keys: Vec<i32> = (0..n).collect();
    for i in (1..keys.len()).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        keys.swap(i, seed as usize % (i + 1));
    }
    keys
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let engine = DBreezeEngine::open(&args[1])?;
    let n: i32 = args[2].parse().unwrap();
    let count: usize = args[3].parse().unwrap();
    let tables: Vec<_> = (0..count).map(|i| format!("t{i}")).collect();
    if args[4] == "create" {
        let keys = permutation(n, 11);
        for (i, name) in tables.iter().enumerate() {
            let mut tx = engine.get_transaction()?;
            assert_eq!(tx.count(name)?, 0);
            for &k in &keys {
                tx.insert(name, k, k + i as i32)?;
            }
            tx.commit()?;
        }
        return Ok(());
    }
    let keys = permutation(n, 6347);
    let sample = if count == 1 {
        keys.len()
    } else {
        keys.len().min(25000)
    };
    let queries = &keys[..sample];
    let expected = (0..count)
        .map(|i| queries.iter().map(|&k| k as i64 + i as i64).sum::<i64>())
        .sum::<i64>();
    for round in -1..5 {
        for op in ["random", "parallel4", "scan"] {
            let mut timings = Vec::with_capacity(sample * count);
            #[cfg(measure_alloc)]
            let before = bench_alloc::allocated();
            let start = Instant::now();
            let total = match op {
                "random" => {
                    let tx = engine.get_transaction()?;
                    let mut sum = 0;
                    for &key in queries {
                        for name in &tables {
                            let before = Instant::now();
                            sum += tx.select::<_, i32>(name, key)?.value()?.unwrap() as i64;
                            timings.push(before.elapsed().as_nanos() as u64);
                        }
                    }
                    sum
                }
                "parallel4" => std::thread::scope(|s| -> Result<i64> {
                    let workers = queries
                        .chunks(queries.len().div_ceil(4))
                        .map(|slice| {
                            let e = &engine;
                            let names = &tables;
                            s.spawn(move || -> Result<i64> {
                                let tx = e.get_transaction()?;
                                let mut sum = 0;
                                for &key in slice {
                                    for name in names {
                                        sum += tx.select::<_, i32>(name, key)?.value()?.unwrap()
                                            as i64;
                                    }
                                }
                                Ok(sum)
                            })
                        })
                        .collect::<Vec<_>>();
                    workers.into_iter().map(|w| w.join().unwrap()).sum()
                })?,
                _ => {
                    let tx = engine.get_transaction()?;
                    let mut sum = 0;
                    for table in &tables {
                        for r in tx.select_forward::<i32, i32>(table)? {
                            sum += r?.value()?.unwrap() as i64;
                        }
                    }
                    sum
                }
            };
            let elapsed = start.elapsed().as_nanos();
            #[cfg(measure_alloc)]
            let allocated = bench_alloc::allocated() - before;
            #[cfg(not(measure_alloc))]
            let allocated = -1;
            let ops = if op == "scan" {
                assert_eq!(
                    total,
                    n as i64 * count as i64 * (n as i64 + count as i64 - 2) / 2
                );
                n as usize * count
            } else {
                assert_eq!(total, expected);
                sample * count
            };
            if round >= 0 {
                timings.sort_unstable();
                let q = |x: usize| {
                    if timings.is_empty() {
                        0
                    } else {
                        timings[(timings.len() - 1) * x / 100]
                    }
                };
                println!(
                    "{},{n},{count},{round},{op},{ops},{elapsed},{},{},{},{allocated}",
                    args[4],
                    q(50),
                    q(95),
                    q(99)
                );
            }
        }
    }
    Ok(())
}
