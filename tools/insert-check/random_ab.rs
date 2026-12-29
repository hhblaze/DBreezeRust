//! Isolate the ordinary Insert + one Commit path with the classic KV fixture.
//! The parent samples OS counters at the two barriers, outside the timer.
#[allow(dead_code)]
#[path = "../windows-148/core.rs"]
mod core;
use core::{Input, checksum};
use dbreeze::{DBreezeEngine, Result};
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

fn barrier(message: &str) -> Result<()> {
    println!("{message}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    assert_eq!(line.trim(), "go");
    Ok(())
}

#[inline(never)]
fn measure(input: &Input, dir: &Path, mode: &str, warm: bool, full_check: bool) -> Result<()> {
    let n = input.random.len();
    let engine = DBreezeEngine::open(dir)?;
    let mut order: Vec<i64> = if mode == "seq" {
        (0..n as i64).collect()
    } else {
        input.random.clone()
    };
    if !warm {
        barrier("ready")?;
    }
    let start = Instant::now();
    let mut tx = engine.get_transaction()?;
    let opened = start.elapsed();
    // The sort variants start with the same random permutation. Count
    // preparation inside the timed interval, including building a key/reference list.
    let mut sort_time = std::time::Duration::ZERO;
    if mode == "sorted-refs" {
        let mut rows: Vec<_> = order.iter().map(|&k| (k, input.value(k, false))).collect();
        rows.sort_unstable_by_key(|row| row.0);
        sort_time = start.elapsed() - opened;
        for (k, v) in rows {
            tx.insert("kv", k, v)?;
        }
    } else {
        if mode == "sorted" {
            order.sort_unstable();
            sort_time = start.elapsed() - opened;
        }
        for &k in &order {
            tx.insert("kv", k, input.value(k, false))?;
        }
    }
    let before_commit = start.elapsed();
    tx.commit()?;
    let committed = start.elapsed();
    drop(tx);
    let elapsed = start.elapsed();
    if !warm {
        barrier("done")?;
    }
    let reader = engine.get_transaction()?;
    assert_eq!(reader.count("kv")? as usize, n);
    let step = if full_check { 1 } else { (n / 256).max(1) };
    for &k in order.iter().step_by(step).chain(order.last()) {
        assert_eq!(
            reader.select::<i64, Vec<u8>>("kv", k)?.value()?.unwrap(),
            input.value(k, false)
        );
    }
    drop(reader);
    drop(engine);
    if !warm {
        let sum = order.iter().fold(0u64, |acc, &k| {
            acc.wrapping_add(checksum(k, input.value(k, false)))
        });
        println!(
            "{},{},{},{},{},{},{}",
            n,
            opened.as_nanos(),
            sort_time.as_nanos(),
            (before_commit - opened - sort_time).as_nanos(),
            (committed - before_commit).as_nanos(),
            (elapsed - committed).as_nanos(),
            sum as i64
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let root = Path::new(&args[1]);
    let fixtures = Path::new(&args[2]);
    let mode = args[3].as_str();
    assert!(matches!(mode, "seq" | "random" | "sorted" | "sorted-refs"));
    for (name, size) in [("warm", 10000), ("main", 1000000)] {
        let input = Input::load(fixtures, size)?;
        measure(
            &input,
            &root.join(name),
            mode,
            size == 10000,
            args.get(4).is_some_and(|s| s == "--verify-all"),
        )?;
    }
    Ok(())
}
