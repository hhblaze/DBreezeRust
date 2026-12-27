//! Windows Release comparison with the pinned DBreeze assembly. Two private
//! tables per writer. All workers use the same engine and commit journal.
use dbreeze::{DBreezeEngine, Result};
use std::{path::Path, sync::Barrier, time::Instant};

#[cfg(measure_alloc)]
fn allocated() -> usize {
    bench_alloc::allocated()
}
#[cfg(not(measure_alloc))]
fn allocated() -> usize {
    0
}

const BATCHES: usize = 100;
fn tables(worker: usize) -> [String; 2] {
    [format!("left{worker}"), format!("right{worker}")]
}
fn quantiles(mut values: Vec<u64>) -> [u64; 3] {
    assert_eq!(values.len(), BATCHES);
    values.sort_unstable();
    [values[49], values[94], values[98]]
}
fn run(folder: &Path, keys: usize, writers: usize, run: i32) -> Result<()> {
    let path = folder.join(run.to_string());
    assert!(!path.exists());
    let engine = DBreezeEngine::open(&path)?;
    let per_batch = keys / BATCHES;
    let per_worker = BATCHES / writers;
    let ready = Barrier::new(writers + 1);
    let go = Barrier::new(writers + 1);
    let (elapsed, bytes, samples) = std::thread::scope(|s| -> Result<_> {
        let mut threads = Vec::new();
        for worker in 0..writers {
            let (engine, ready, go) = (&engine, &ready, &go);
            threads.push(s.spawn(move || -> Result<_> {
                let [a, b] = tables(worker);
                let mut samples = Vec::with_capacity(per_worker);
                ready.wait();
                go.wait();
                let mut tx = engine.get_transaction()?;
                tx.synchronize_tables(&[&a, &b])?;
                for batch in 0..per_worker {
                    let put = Instant::now();
                    let start = (per_batch * batch) as i32;
                    let end = start + per_batch as i32;
                    for k in start..end {
                        tx.insert(&a, k, k)?;
                        tx.insert(&b, k, !k)?;
                    }
                    let put = put.elapsed().as_nanos() as u64;
                    let commit = Instant::now();
                    tx.commit()?;
                    let commit = commit.elapsed().as_nanos() as u64;
                    let update = Instant::now();
                    for k in start..end {
                        tx.insert(&a, k, !k)?;
                        tx.insert(&b, k, k)?;
                    }
                    let update = update.elapsed().as_nanos() as u64;
                    let rollback = Instant::now();
                    tx.rollback();
                    samples.push((commit, rollback.elapsed().as_nanos() as u64, put, update));
                }
                Ok(samples)
            }));
        }
        ready.wait();
        let before = allocated();
        let timer = Instant::now();
        go.wait();
        let mut samples = Vec::with_capacity(BATCHES);
        for t in threads {
            samples.extend(t.join().unwrap()?);
        }
        Ok((timer.elapsed().as_nanos(), allocated() - before, samples))
    })?;
    drop(engine);
    let bytes_on_disk = std::fs::read_dir(&path)?
        .map(|f| Ok(f?.metadata()?.len()))
        .sum::<Result<u64>>()?;
    let reopened = DBreezeEngine::open(&path)?;
    let tx = reopened.get_transaction()?;
    for worker in 0..writers {
        let [a, b] = tables(worker);
        let count = (keys / writers) as u64;
        assert_eq!(tx.count(&a)?, count);
        assert_eq!(tx.count(&b)?, count);
        for k in 0..count as i32 {
            assert_eq!(tx.select::<i32, i32>(&a, k)?.value()?, Some(k));
            assert_eq!(tx.select::<i32, i32>(&b, k)?.value()?, Some(!k));
        }
    }
    if run >= 0 {
        let [c50, c95, c99] = quantiles(samples.iter().map(|s| s.0).collect());
        let [r50, r95, r99] = quantiles(samples.iter().map(|s| s.1).collect());
        let [p50, p95, p99] = quantiles(samples.iter().map(|s| s.2).collect());
        let [u50, u95, u99] = quantiles(samples.iter().map(|s| s.3).collect());
        println!(
            "rust,{keys},{writers},{run},{elapsed},{c50},{c95},{c99},{r50},{r95},{r99},{p50},{p95},{p99},{u50},{u95},{u99},{bytes},{bytes_on_disk}"
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let keys = args[2].parse::<usize>().unwrap();
    let writers = args[3].parse::<usize>().unwrap();
    assert!(
        matches!(writers, 1 | 4)
            && keys.is_multiple_of(BATCHES)
            && keys > 0
            && keys <= i32::MAX as usize
    );
    for round in -1..5 {
        run(Path::new(&args[1]), keys, writers, round)?;
    }
    Ok(())
}
