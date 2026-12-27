//! Windows driver for draft_bench.py. Keep the permutation in memory in the
//! same representation as the pre-spill memory probe. Report the baseline.
use dbreeze::{DBreezeEngine, Result};
use std::{
    io::{self, Write},
    path::Path,
    time::Instant,
};

fn payload(k: i32) -> [u8; 256] {
    let mut bytes = [0; 256];
    bytes[..4].copy_from_slice(&k.to_le_bytes());
    bytes[255] = k.wrapping_mul(17) as u8;
    bytes
}

fn signal(message: &str) -> Result<()> {
    println!("{message}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    assert_eq!(line.trim(), "GO");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let input = std::fs::read(&args[1])?;
    let mut numbers = input
        .chunks_exact(4)
        .map(|k| i32::from_le_bytes(k.try_into().unwrap()));
    let signed = numbers.next().unwrap();
    let n = signed.abs();
    let sequential = signed < 0;
    let keys: Vec<_> = numbers.collect();
    assert_eq!(keys.len(), if sequential { 0 } else { n as usize });
    let budget = args[3].parse::<usize>().unwrap() << 20;
    for warm in [true, false] {
        let warm_keys;
        let order = if warm {
            warm_keys = keys
                .iter()
                .copied()
                .filter(|&k| k < 4000)
                .collect::<Vec<_>>();
            &warm_keys
        } else {
            &keys
        };
        let path = Path::new(&args[2]).join(if warm { "warm" } else { "table" });
        let engine = DBreezeEngine::open(&path)?;
        engine.set_draft_node_budget(budget)?;
        let mut tx = engine.get_transaction()?;
        if !warm {
            signal("ready")?;
        }
        let start = Instant::now();
        let count = if warm { 4000 } else { n };
        if sequential {
            for k in 0..count {
                tx.insert("kv", k as i64, payload(k).as_slice())?;
            }
        } else {
            for &k in order {
                tx.insert("kv", k as i64, payload(k).as_slice())?;
            }
        }
        let commit = Instant::now();
        tx.commit()?;
        let end = Instant::now();
        assert_eq!(tx.count("kv")?, count as u64);
        if !warm {
            for k in [0, 1, n / 3, n / 2, n - 1] {
                assert_eq!(
                    tx.select::<i64, Vec<u8>>("kv", k as i64)?.value()?.unwrap(),
                    payload(k)
                );
            }
            signal(&format!(
                "{} {}",
                (commit - start).as_nanos(),
                (end - commit).as_nanos()
            ))?;
            drop(tx);
            drop(engine);
            let reopened = DBreezeEngine::open(path)?;
            let check = reopened.get_transaction()?;
            assert_eq!(check.count("kv")?, n as u64);
            for k in [0, 1, n / 3, n / 2, n - 1] {
                assert_eq!(
                    check
                        .select::<i64, Vec<u8>>("kv", k as i64)?
                        .value()?
                        .unwrap(),
                    payload(k)
                );
            }
        }
    }
    std::hint::black_box(&input);
    Ok(())
}
