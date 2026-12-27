use dbreeze::{DBreezeEngine, NestedRead, Result, Scan};
use std::path::Path;
use std::time::Instant;

const TABLE: &str = "nested-perf";
fn value(k: i32) -> i32 {
    k ^ 0x55aa55aa
}

struct Timer {
    start: Instant,
    allocated: i64,
}
fn allocated() -> i64 {
    #[cfg(measure_alloc)]
    {
        bench_alloc::allocated() as i64
    }
    #[cfg(not(measure_alloc))]
    {
        -1
    }
}
impl Timer {
    fn start() -> Self {
        let allocated = allocated();
        Self {
            start: Instant::now(),
            allocated,
        }
    }
    fn finish(self, trial: i32, n: i32, op: &str, count: i32, samples: &mut [u64]) {
        let elapsed = self.start.elapsed().as_nanos();
        let delta = if self.allocated < 0 {
            -1
        } else {
            allocated() - self.allocated
        };
        report(trial, n, op, count, elapsed, delta, samples)
    }
}
fn report(
    trial: i32,
    n: i32,
    op: &str,
    count: i32,
    elapsed: u128,
    delta: i64,
    samples: &mut [u64],
) {
    if trial < 0 {
        return;
    }
    samples.sort_unstable();
    let q = |percent: usize| {
        if samples.is_empty() {
            0
        } else {
            samples[(samples.len() - 1) * percent / 100]
        }
    };
    println!(
        "{trial},{n},{op},{count},{elapsed},{},{},{},{delta}",
        q(50),
        q(95),
        q(99)
    );
}
fn scan(child: &NestedRead<'_>, n: i32) -> Result<()> {
    let mut key = 0;
    for row in child.scan::<i32, i32>(Scan::default()) {
        let row = row?;
        assert_eq!(row.key, key);
        assert_eq!(row.value()?, Some(value(key)));
        key += 1;
    }
    assert_eq!(key, n);
    Ok(())
}
fn trial(path: &Path, n: i32, trial: i32, verify: bool) -> Result<()> {
    if verify {
        let db = DBreezeEngine::open(path)?;
        let tx = db.get_transaction()?;
        let child = tx.select_table(TABLE, 42u8, 0)?.get_table(12, 3)?;
        assert_eq!(child.count(), n as usize);
        return scan(&child, n);
    }
    let mut samples = vec![0u64; n as usize];
    {
        let db = DBreezeEngine::open(path)?;
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.count(TABLE)?, 0);
        let timer = Timer::start();
        let mut parent = tx.insert_table(TABLE, 42u8, 0)?;
        let mut child = parent.get_table(12, 3)?;
        for (i, sample) in samples.iter_mut().enumerate() {
            let k = (i as i64 * 7919 % n as i64) as i32;
            let start = Instant::now();
            child.insert(k, value(k))?;
            *sample = start.elapsed().as_nanos() as u64;
        }
        // Keep quantile sorting outside the gap between inserts and commit.
        let elapsed = timer.start.elapsed().as_nanos();
        let delta = if timer.allocated < 0 {
            -1
        } else {
            allocated() - timer.allocated
        };
        let commit = Timer::start();
        tx.commit()?;
        commit.finish(trial, n, "commit", 1, &mut []);
        report(trial, n, "insert", n, elapsed, delta, &mut samples);
    }
    read(path, n, trial, &mut samples, false)
}
fn read(path: &Path, n: i32, trial: i32, samples: &mut [u64], repeat: bool) -> Result<()> {
    let timer = Timer::start();
    let db = DBreezeEngine::open(path)?;
    let tx = db.get_transaction()?;
    let child = tx.select_table(TABLE, 42u8, 0)?.get_table(12, 3)?;
    assert_eq!(child.count(), n as usize);
    timer.finish(trial, n, "open", 1, &mut []);
    for op in ["point", "repeat"] {
        let timer = Timer::start();
        for (i, sample) in samples.iter_mut().enumerate() {
            let k = (i as i64 * 7907 % n as i64) as i32;
            let start = Instant::now();
            let v = child.select::<i32>(k)?;
            *sample = start.elapsed().as_nanos() as u64;
            assert_eq!(v, Some(value(k)));
        }
        timer.finish(trial, n, op, n, samples);
        if !repeat {
            break;
        }
        #[cfg(cache_stats)]
        if trial >= 0 {
            let s = child.point_cache_usage()?;
            println!(
                "stats,{trial},{n},{op},{},{},{},{},{},{},{},{}",
                s.decodes,
                s.hits,
                s.provisional_hits,
                s.collisions,
                s.evictions,
                s.nodes,
                s.admitted,
                s.edge_bytes
            );
        }
    }
    let timer = Timer::start();
    scan(&child, n)?;
    timer.finish(trial, n, "scan", n, &mut []);
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = &args[1];
    let (action, n) = mode.split_once('-').unwrap();
    let verify = match action {
        "bench" | "seed" | "read" => false,
        "check" => true,
        _ => panic!("invalid benchmark action"),
    };
    let n: i32 = n.parse().unwrap();
    assert!(matches!(n, 1000 | 10000 | 100000 | 1000000));
    if action == "seed" {
        return trial(Path::new(&args[2]), n, -1, false);
    }
    if action == "read" {
        for i in -1..5 {
            read(Path::new(&args[2]), n, i, &mut vec![0; n as usize], true)?;
        }
        return Ok(());
    }
    for i in -1..5 {
        trial(&Path::new(&args[2]).join(i.to_string()), n, i, verify)?
    }
    if verify {
        println!("PASS {n} x 6");
    }
    Ok(())
}
