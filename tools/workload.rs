use dbreeze::{DBreezeEngine, Encode, Result, Scan};
use std::time::Instant;

// Link the allocation counter only in the second process. Preserve the
// normal timing binary and exclude sorting and printing from both runs.
#[cfg(measure_alloc)]
struct Phase(usize);
#[cfg(measure_alloc)]
impl Phase {
    fn now() -> Self {
        Self(bench_alloc::allocated())
    }
    fn measure(self) -> u128 {
        (bench_alloc::allocated() - self.0) as u128
    }
}

#[cfg(not(measure_alloc))]
struct Phase(Instant);
#[cfg(not(measure_alloc))]
impl Phase {
    fn now() -> Self {
        Self(Instant::now())
    }
    fn measure(self) -> u128 {
        self.0.elapsed().as_nanos()
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let n: i32 = args[1].parse().unwrap();
    let changes = args.get(3).map_or(n, |s| s.parse().unwrap());
    assert!(n >= 4 && (1..=n).contains(&changes));
    let order = args.get(4).map_or("random", String::as_str);
    assert!(matches!(order, "random" | "sequential"));
    let mut keys: Vec<i32> = (0..n).collect();
    if order == "random" {
        let mut seed = 11u32;
        for i in (1..keys.len()).rev() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            keys.swap(i, seed as usize % (i + 1));
        }
    }
    for run in -1..5 {
        let path = std::path::Path::new(&args[2]).join(run.to_string());
        let disk = args[2] != "memory";
        let e = if disk {
            DBreezeEngine::open(&path)?
        } else {
            DBreezeEngine::memory()?
        };
        let mut t = e.get_transaction()?;
        let mut times = Vec::with_capacity(n as usize);
        let report = |op: &str, start: Phase, ops: i32, times: &mut Vec<u64>| {
            let elapsed = start.measure();
            if run >= 0 {
                if cfg!(measure_alloc) {
                    times.clear();
                } else {
                    times.sort_unstable();
                }
                let q = |x: usize| {
                    if times.is_empty() {
                        0
                    } else {
                        times[(times.len() - 1) * x / 100]
                    }
                };
                println!(
                    "rust,{n},{run},{op},{ops},{elapsed},{},{},{}",
                    q(50),
                    q(95),
                    q(99)
                );
            }
            times.clear();
        };
        let start = Phase::now();
        for &k in &keys {
            let before = Instant::now();
            t.insert("t", k, k)?;
            times.push(before.elapsed().as_nanos() as u64);
        }
        report("insert", start, n, &mut times);
        let start = Phase::now();
        t.commit()?;
        report("commit", start, 1, &mut times);
        let start = Phase::now();
        let mut sum = 0i64;
        for &k in &keys {
            let before = Instant::now();
            sum += t.select::<_, i32>("t", k)?.value()?.unwrap() as i64;
            times.push(before.elapsed().as_nanos() as u64);
        }
        report("select", start, n, &mut times);
        assert_eq!(sum, n as i64 * (n - 1) as i64 / 2);
        let start = Phase::now();
        let parallel = std::thread::scope(|s| -> Result<i64> {
            let width = keys.len().div_ceil(4);
            let jobs = (0..4)
                .map(|worker| {
                    let chunk = &keys
                        [(worker * width).min(keys.len())..((worker + 1) * width).min(keys.len())];
                    let engine = &e;
                    s.spawn(move || -> Result<i64> {
                        let tx = engine.get_transaction()?;
                        let mut sum = 0;
                        for k in chunk {
                            sum += tx.select::<_, i32>("t", *k)?.value()?.unwrap() as i64;
                        }
                        Ok(sum)
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter().map(|j| j.join().unwrap()).sum()
        })?;
        report("parallel4", start, n, &mut times);
        assert_eq!(parallel, sum);
        // Use the same warmed database and no per-call timers for both paths.
        // The reservation on the writer remains active through this phase.
        let read_all = |tx: &dbreeze::Transaction<'_>| -> Result<i64> {
            let mut total = 0i64;
            for &k in &keys {
                total += tx.select::<_, i32>("t", k)?.value()?.unwrap() as i64;
            }
            Ok(total)
        };
        let start = Phase::now();
        let other =
            std::thread::scope(|s| s.spawn(|| read_all(&e.get_transaction()?)).join().unwrap())?;
        report("reader1", start, n, &mut times);
        assert_eq!(other, sum);
        let start = Phase::now();
        let owner = read_all(&t)?;
        report("writer1", start, n, &mut times);
        assert_eq!(owner, sum);
        for (op, a, b, scan) in [
            (
                "range",
                n / 4,
                n / 2,
                Scan::default().start(n / 4, true)?.stop(n / 2, false)?,
            ),
            (
                "prefix",
                0,
                n.min(65536),
                Scan::default().prefix(&0i32.encode()?[..2])?,
            ),
            ("full", 0, n, Scan::default()),
        ] {
            let start = Phase::now();
            let mut s = 0i64;
            for r in t.scan::<i32, i32>("t", scan)? {
                s += r?.value()?.unwrap() as i64;
            }
            report(op, start, b - a, &mut times);
            assert_eq!(s, (b - a) as i64 * (a + b - 1) as i64 / 2);
        }
        let start = Phase::now();
        let changed = &keys[..changes as usize];
        for &k in changed {
            let before = Instant::now();
            t.insert("t", k, k + 1)?;
            times.push(before.elapsed().as_nanos() as u64);
        }
        report("update", start, changes, &mut times);
        let start = Phase::now();
        t.rollback();
        report("rollback", start, 1, &mut times);
        assert_eq!(t.select::<_, i32>("t", keys[0])?.value()?, Some(keys[0]));
        let start = Phase::now();
        for &k in changed {
            let before = Instant::now();
            assert!(t.remove_key("t", k)?);
            times.push(before.elapsed().as_nanos() as u64);
        }
        report("remove", start, changes, &mut times);
        t.commit()?;
        assert_eq!(t.count("t")?, (n - changes) as u64);
        drop(t);
        drop(e);
        if disk && run >= 0 && !cfg!(measure_alloc) {
            let bytes = std::fs::read_dir(path)?
                .map(|f| Ok(f?.metadata()?.len()))
                .sum::<Result<u64>>()?;
            println!("rust,{n},{run},files,1,{bytes},0,0,0");
        }
    }
    Ok(())
}
