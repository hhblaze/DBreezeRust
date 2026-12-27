//! First, repeated and post-commit point lookups. A fresh engine does not flush the OS file cache.
use dbreeze::{CacheOptions, Configuration, DBreezeEngine, Result, Transaction};
use std::path::Path;
use std::time::Instant;

#[cfg(measure_alloc)]
use bench_alloc::allocated;
#[cfg(not(measure_alloc))]
fn allocated() -> usize {
    0
}

const MAIN: &str = "read-main";
const CHILD: &str = "read-child";
const COUNT: i32 = 65536;
const SLOTS: i32 = 128;

fn open(path: &Path, mode: &str) -> Result<DBreezeEngine> {
    let mut options = CacheOptions::default();
    match mode {
        "no-pages" => options.page_slots = 0,
        "no-nodes" => options.node_slots = 0,
        "memory" | "mask" | "disk" => {}
        _ => panic!("invalid point-read mode"),
    }
    let mut c = Configuration {
        folder: (mode != "memory").then(|| path.to_owned()),
        ..Default::default()
    };
    if mode == "mask" {
        c.alternative_locations.push(("read-*".into(), None));
    }
    DBreezeEngine::with_cache(c, options)
}

fn publish(db: &DBreezeEngine, revision: i32) -> Result<()> {
    {
        let mut t = db.get_transaction()?;
        if revision == 0 {
            for i in 0..COUNT {
                t.insert(MAIN, i, i)?;
            }
        } else {
            t.insert(MAIN, 0, COUNT)?;
        }
        t.commit()?;
    }
    let mut t = db.get_transaction()?;
    for parent in 0..SLOTS {
        t.insert_table(CHILD, parent, 0)?
            .insert(1, parent + revision)?;
    }
    t.commit()
}

fn read(t: &Transaction<'_>, nested: bool, key: i32) -> Result<i32> {
    let value = if nested {
        t.select_table(CHILD, key, 0)?.select::<i32>(1)?
    } else {
        t.select::<_, i32>(MAIN, key)?.value()?
    };
    Ok(value.expect("missing point"))
}

fn verify(path: &Path, mode: &str) -> Result<()> {
    let db = open(path, mode)?;
    let t = db.get_transaction()?;
    if mode == "mask" || mode == "memory" {
        assert_eq!((t.count(MAIN)?, t.count(CHILD)?), (0, 0));
    } else {
        assert_eq!(
            (t.count(MAIN)?, t.count(CHILD)?),
            (COUNT as u64, SLOTS as u64)
        );
        for key in 0..COUNT {
            assert_eq!(read(&t, false, key)?, if key == 0 { COUNT } else { key });
        }
        for key in 0..SLOTS {
            assert_eq!(read(&t, true, key)?, key + 1);
        }
    }
    Ok(())
}

fn pass(path: &Path, mode: &str, pass: i32) -> Result<()> {
    let mut db = open(path, mode)?;
    publish(&db, 0)?;
    if mode != "memory" && mode != "mask" {
        drop(db);
        db = open(path, mode)?;
    }
    for phase in ["first", "repeat", "same", "updated"] {
        if phase == "updated" {
            publish(&db, 1)?;
        }
        let t = db.get_transaction()?;
        for nested in [false, true] {
            let count = if nested { SLOTS } else { COUNT };
            let kind = if nested { "nested" } else { "main" };
            let mut timings = vec![0u64; count as usize];
            let mut sum = 0i64;
            let before = allocated();
            let start = Instant::now();
            for i in 0..count {
                let key = if phase == "same" { 0 } else { i * 7919 % count };
                let tick = Instant::now();
                let result = read(&t, nested, key)?;
                timings[i as usize] = tick.elapsed().as_nanos() as u64;
                sum += i64::from(result);
            }
            let ns = start.elapsed().as_nanos();
            let bytes = allocated() - before;
            let expected = match phase {
                "same" => 0,
                "updated" => i64::from(count) * (i64::from(count) + 1) / 2,
                _ => i64::from(count) * (i64::from(count) - 1) / 2,
            };
            assert_eq!(sum, expected);
            timings.sort_unstable();
            let q = |p: usize| timings[(count as usize - 1) * p / 100];
            let usage = db.cache_usage()?;
            println!(
                "{pass},{phase},{kind},{count},{ns},{},{},{},{bytes},{sum},{},{}",
                q(50),
                q(95),
                q(99),
                usage.pages,
                usage.nodes
            );
        }
    }
    drop(db);
    if mode == "mask" || mode == "memory" {
        verify(path, mode)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    for trial in 0..=5 {
        let path = Path::new(&args[1]).join(trial.to_string());
        if args[2] == "verify" {
            verify(&path, "disk")?;
        } else {
            pass(&path, &args[2], trial)?;
        }
    }
    Ok(())
}
