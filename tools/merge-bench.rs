use dbreeze::{DBreezeEngine, Result, Scan, Transaction};
use std::time::Instant;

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
fn run(
    tx: &Transaction<'_>,
    names: &[&str],
    n: i32,
    trial: i32,
    backward: bool,
    samples: &mut Vec<u64>,
) -> Result<()> {
    let tables = names.len() as i32;
    let last = n / tables - 1;
    let mut i = 0;
    samples.clear();
    let clock = Timer::start();
    let scan = if backward {
        Scan::default()
            .backward()
            .start(last, true)?
            .stop(0, true)?
    } else {
        Scan::default().start(0, true)?.stop(last, true)?
    };
    let mut rows = tx.multi_scan::<i32, i32>(names, scan)?;
    while i < n {
        let start = (i % 97 == 0).then(Instant::now);
        let row = rows.next().unwrap()?;
        let source = i % tables;
        let key = if backward {
            last - i / tables
        } else {
            i / tables
        };
        assert_eq!(row.key, key);
        assert_eq!(row.table_name.as_deref(), Some(names[source as usize]));
        assert_eq!(row.value()?, Some(key * tables + source));
        if let Some(start) = start {
            samples.push(start.elapsed().as_nanos() as u64);
        }
        i += 1;
    }
    assert!(rows.next().is_none());
    clock.finish(
        trial,
        n,
        if backward { "backward" } else { "forward" },
        n,
        samples,
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let n: i32 = args[3].parse().unwrap();
    let tables: i32 = args[4].parse().unwrap();
    assert!(tables > 0 && n >= tables && n % tables == 0);
    let list = (0..tables)
        .map(|i| format!("source/{i:03}"))
        .collect::<Vec<_>>();
    let names = list.iter().map(String::as_str).collect::<Vec<_>>();
    let db = DBreezeEngine::open(&args[2])?;
    if args[1] == "seed" {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["source/*"])?;
        for (i, &name) in names.iter().enumerate() {
            for k in 0..n / tables {
                t.insert(name, k, k * tables + i as i32)?;
            }
        }
        t.commit()?;
        return Ok(());
    }
    assert_eq!(args[1], "read");
    let tx = db.get_transaction()?;
    let mut samples = Vec::with_capacity((n as usize).div_ceil(97));
    for trial in -1..5 {
        for backward in [false, true] {
            run(&tx, &names, n, trial, backward, &mut samples)?;
        }
    }
    Ok(())
}
