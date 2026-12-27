//! The 13 common disk workloads from DBreeze_vs_SQLite_v1.
#[path = "../windows-148/core.rs"]
mod core;
mod sqlite;

use core::{Input, checksum, report};
use sqlite::Db;
use std::hint::black_box;
use std::io::{self, Result};
use std::path::Path;
use std::sync::Barrier;
use std::time::Instant;
use std::{fs, thread};

const KV: &str = "CREATE TABLE kv(k INTEGER PRIMARY KEY, v BLOB NOT NULL)";

fn open(dir: &Path, create: bool, busy_ms: i32) -> Result<Db> {
    if create {
        fs::create_dir(dir)?;
    }
    Db::open(&dir.join("database.sqlite"), create, busy_ms)
}

fn writes(input: &Input, dir: &Path, label: &str, keys: &[i64]) -> Result<()> {
    let update = label == "update";
    let delete = label == "delete";
    let fresh = !update && !delete;
    let db = open(dir, fresh, 5_000)?;
    let sql = match label {
        "update" => "UPDATE kv SET v=?2 WHERE k=?1",
        "delete" => "DELETE FROM kv WHERE k=?1",
        _ => {
            db.exec(KV)?;
            "INSERT INTO kv(k,v) VALUES(?1,?2)"
        }
    };
    let batch = if label == "batch" { 1_000 } else { keys.len() };
    let mut write = db.prepare(sql)?;
    let start = Instant::now();
    for chunk in keys.chunks(batch) {
        db.exec("BEGIN IMMEDIATE")?;
        for &key in chunk {
            write.bind_int(1, key)?;
            if !delete {
                write.bind_blob(2, input.value(key, update))?;
            }
            write.run_write()?;
        }
        db.exec("COMMIT")?;
    }
    let elapsed = start.elapsed();
    drop(write);
    drop(db);

    // Validate committed rows after closing and reopening the database.
    let db = open(dir, false, 5_000)?;
    assert_eq!(
        db.scalar("SELECT count(*) FROM kv")? as usize,
        input.random.len() - if delete { keys.len() } else { 0 }
    );
    let mut probe = db.prepare("SELECT v FROM kv WHERE k=?1")?;
    for &key in keys
        .iter()
        .step_by((keys.len() / 256).max(1))
        .chain(keys.last())
    {
        probe.bind_int(1, key)?;
        assert_eq!(probe.step()?, !delete);
        if !delete {
            assert_eq!(probe.blob(0), input.value(key, update));
        }
        probe.reset()?;
    }
    drop(probe);
    drop(db);
    let sum = keys.iter().fold(0u64, |sum, &key| {
        sum.wrapping_add(if delete {
            key as u64 * 397
        } else {
            checksum(key, input.value(key, update))
        })
    });
    report(dir, label, keys.len(), elapsed, sum, keys.len())
}

fn prefix_fixture(input: &Input, dir: &Path) -> Result<()> {
    let db = open(dir, true, 5_000)?;
    db.exec("CREATE TABLE prefix(g INTEGER, k INTEGER, v BLOB NOT NULL, PRIMARY KEY(g,k)) WITHOUT ROWID")?;
    let n = input.random.len();
    let groups = (n / 100).min(1_000);
    let width = n / groups;
    let mut cmd = db.prepare("INSERT INTO prefix VALUES(?1,?2,?3)")?;
    db.exec("BEGIN IMMEDIATE")?;
    for group in 0..groups {
        for key in 0..width {
            cmd.bind_int(1, group as i64)?;
            cmd.bind_int(2, key as i64)?;
            cmd.bind_blob(3, input.value((group * width + key) as i64, false))?;
            cmd.run_write()?;
        }
    }
    db.exec("COMMIT")
}

fn reads(input: &Input, dir: &Path, label: &str) -> Result<()> {
    let n = input.random.len();
    let points = n.min(250_000);
    let db = open(dir, false, 5_000)?;
    let sql = match label {
        "point" | "mixed" => "SELECT v FROM kv WHERE k=?1",
        "forward" => "SELECT k,v FROM kv ORDER BY k",
        "backward" => "SELECT k,v FROM kv ORDER BY k DESC",
        "ranges" => "SELECT k,v FROM kv WHERE k BETWEEN ?1 AND ?2 ORDER BY k",
        "prefix" => "SELECT k,v FROM prefix WHERE g=?1 ORDER BY k",
        _ => unreachable!(),
    };
    let mut cmd = db.prepare(sql)?;
    let mut sum = 0u64;
    let mut returned = 0;
    let start = Instant::now();
    db.exec("BEGIN")?;
    match label {
        "point" | "mixed" => {
            for (i, &hit) in input.random[..points].iter().enumerate() {
                let expected = label == "point" || i % 10 != 0;
                let key = if expected { hit } else { (n + i + 1) as i64 };
                cmd.bind_int(1, key)?;
                assert_eq!(cmd.step()?, expected);
                if expected {
                    sum = sum.wrapping_add(checksum(key, black_box(&cmd.blob(0))));
                    returned += 1;
                }
                cmd.reset()?;
            }
        }
        "forward" | "backward" => {
            while cmd.step()? {
                let key = cmd.integer(0);
                let expected = if label == "forward" {
                    returned
                } else {
                    n - returned - 1
                };
                assert_eq!(key, expected as i64);
                sum = sum.wrapping_add(checksum(key, black_box(&cmd.blob(1))));
                returned += 1;
            }
        }
        "ranges" => {
            let width = (n / 100).min(1_000);
            let ranges = n / width;
            for i in 0..ranges {
                let first = ((n - width) * i / (ranges - 1)) as i64;
                let last = first + width as i64 - 1;
                cmd.bind_int(1, first)?;
                cmd.bind_int(2, last)?;
                for key in first..=last {
                    assert!(cmd.step()?);
                    assert_eq!(cmd.integer(0), key);
                    sum = sum.wrapping_add(checksum(key, black_box(&cmd.blob(1))));
                    returned += 1;
                }
                assert!(!cmd.step()?);
                cmd.reset()?;
            }
        }
        "prefix" => {
            let groups = (n / 100).min(1_000);
            for group in 0..groups as i64 {
                cmd.bind_int(1, group)?;
                for key in 0..(n / groups) as i64 {
                    assert!(cmd.step()?);
                    assert_eq!(cmd.integer(0), key);
                    sum = sum.wrapping_add(checksum((group << 32) ^ key, black_box(&cmd.blob(1))));
                    returned += 1;
                }
                assert!(!cmd.step()?);
                cmd.reset()?;
            }
        }
        _ => unreachable!(),
    }
    cmd.reset()?;
    db.exec("ROLLBACK")?;
    let elapsed = start.elapsed();
    drop(cmd);
    drop(db);
    let operations = if matches!(label, "point" | "mixed") {
        points
    } else {
        n
    };
    assert_eq!(
        returned,
        if label == "mixed" {
            points * 9 / 10
        } else {
            operations
        }
    );
    report(dir, label, operations, elapsed, sum, returned)
}

fn parallel(input: &Input, dir: &Path, write: bool) -> Result<()> {
    let workers = if write { 20 } else { 4 };
    let n = input.random.len();
    let per = if write { n / 100 } else { n.min(100_000) };
    let busy_ms = if write { 60_000 } else { 5_000 };
    let keeper = open(dir, write, busy_ms)?;
    if write {
        for worker in 0..workers {
            keeper.exec(&format!(
                "CREATE TABLE mt_{worker:02}(k INTEGER PRIMARY KEY, v BLOB NOT NULL)"
            ))?;
        }
    }
    let ready = Barrier::new(workers + 1);
    let gate = Barrier::new(workers + 1);
    let (elapsed, mut sum) = thread::scope(|scope| -> Result<_> {
        let mut threads = Vec::new();
        for worker in 0..workers {
            let (ready, gate) = (&ready, &gate);
            threads.push(scope.spawn(move || -> Result<u64> {
                let db = open(dir, false, busy_ms);
                let sql = if write {
                    format!("INSERT INTO mt_{worker:02} VALUES(?1,?2)")
                } else {
                    "SELECT v FROM kv WHERE k=?1".into()
                };
                let statement = db.as_ref().map(|db| db.prepare(&sql));
                ready.wait();
                gate.wait();
                let mut cmd = statement.map_err(|err| io::Error::other(err.to_string()))??;
                let db = db.as_ref().unwrap();
                let mut sum = 0u64;
                if write {
                    for first in (0..per).step_by(50) {
                        db.exec("BEGIN IMMEDIATE")?;
                        for key in first..first + 50 {
                            cmd.bind_int(1, key as i64)?;
                            cmd.bind_blob(2, input.value((worker * per + key) as i64, false))?;
                            cmd.run_write()?;
                        }
                        db.exec("COMMIT")?;
                    }
                } else {
                    db.exec("BEGIN")?;
                    for i in 0..per {
                        let key = input.random[(worker * per + i) % n];
                        cmd.bind_int(1, key)?;
                        assert!(cmd.step()?);
                        sum = sum.wrapping_add(checksum(key, black_box(&cmd.blob(0))));
                        cmd.reset()?;
                    }
                    db.exec("ROLLBACK")?;
                }
                Ok(sum)
            }));
        }
        ready.wait();
        let start = Instant::now();
        gate.wait();
        let mut sum = 0u64;
        for handle in threads {
            sum = sum.wrapping_add(handle.join().expect("SQLite worker panicked")?);
        }
        Ok((start.elapsed(), sum))
    })?;
    drop(keeper);
    if write {
        let db = open(dir, false, busy_ms)?;
        for worker in 0..workers {
            let mut rows = db.prepare(&format!("SELECT k,v FROM mt_{worker:02} ORDER BY k"))?;
            for key in 0..per {
                assert!(rows.step()?);
                assert_eq!(rows.integer(0), key as i64);
                let value = rows.blob(1);
                assert_eq!(value, input.value((worker * per + key) as i64, false));
                sum = sum.wrapping_add(checksum(((worker as i64) << 48) ^ key as i64, &value));
            }
            assert!(!rows.step()?);
        }
    }
    let label = if write { "parallel" } else { "read4" };
    report(dir, label, workers * per, elapsed, sum, workers * per)
}

fn run_sqlite(input: &Input, root: &Path) -> Result<()> {
    let main = root.join("seq");
    let n = input.random.len();
    let sequential: Vec<_> = (0..n as i64).collect();
    writes(input, &main, "seq", &sequential)?;
    writes(input, &root.join("batch"), "batch", &sequential)?;
    parallel(input, &root.join("parallel"), true)?;
    writes(input, &root.join("random"), "random", &input.random)?;
    for label in ["point", "mixed", "forward", "backward", "ranges"] {
        reads(input, &main, label)?;
    }
    parallel(input, &main, false)?;
    let prefix = root.join("prefix");
    prefix_fixture(input, &prefix)?;
    reads(input, &prefix, "prefix")?;
    for (label, count) in [("update", n / 4), ("delete", n / 10)] {
        let target = root.join(label);
        fs::create_dir(&target)?;
        fs::copy(main.join("database.sqlite"), target.join("database.sqlite"))?;
        writes(input, &target, label, &input.random[..count])?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--identity") {
        sqlite::identity();
        return Ok(());
    }
    assert_eq!(
        args.len(),
        5,
        "usage: bench <rust|sqlite> <output> <inputs> <smoke|full>"
    );
    let counts = match args[4].as_str() {
        "smoke" => &[10_000][..],
        "full" => &[10_000, 1_000_000][..],
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected smoke or full",
            ));
        }
    };
    for &count in counts {
        let input = Input::load(Path::new(&args[3]), count)?;
        let root = Path::new(&args[2]).join(count.to_string());
        fs::create_dir(&root)?;
        match args[1].as_str() {
            "rust" => input.run(&root, true)?,
            "sqlite" => run_sqlite(&input, &root)?,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected rust or sqlite",
                ));
            }
        }
    }
    Ok(())
}
