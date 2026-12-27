//! Counterpart of the v1 SqliteComparisonSuite measured loops.
use dbreeze::{DBreezeEngine, Result, Scan};
use std::path::Path;
use std::time::{Duration, Instant};
use std::{fs, thread};

pub(crate) fn checksum(key: i64, v: &[u8]) -> u64 {
    let a = (key as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add((v.len() as u64).wrapping_mul(1442695040888963407));
    let b = (a ^ v[0] as u64).wrapping_mul(1099511628211) ^ v[v.len() / 2] as u64;
    b.wrapping_mul(1099511628211) ^ v[v.len() - 1] as u64
}

pub(crate) fn report(
    dir: &Path,
    label: &str,
    count: usize,
    time: Duration,
    sum: u64,
    returned: usize,
) -> Result<()> {
    let mut bytes = 0;
    for file in fs::read_dir(dir)? {
        let entry = file?;
        assert!(entry.file_type()?.is_file());
        bytes += entry.metadata()?.len();
    }
    println!(
        "{label},{count},{},{},{returned},{bytes}",
        time.as_nanos(),
        sum as i64
    );
    Ok(())
}

pub(crate) struct Input {
    pub(crate) random: Vec<i64>,
    values: Vec<u8>,
}
impl Input {
    pub(crate) fn load(folder: &Path, n: usize) -> Result<Self> {
        let mut bytes = fs::read(folder.join(format!("{n}.bin")))?;
        let values = bytes.split_off(n * 8);
        assert_eq!(values.len(), 2048 * 256);
        let random = bytes
            .chunks_exact(8)
            .map(|p| i64::from_le_bytes(p.try_into().unwrap()))
            .collect();
        Ok(Self { random, values })
    }
    pub(crate) fn value(&self, k: i64, updated: bool) -> &[u8] {
        let i = ((k as usize & 1023) + 1024 * usize::from(updated)) * 256;
        &self.values[i..i + 256]
    }
    fn write(&self, dir: &Path, label: &str, keys: &[i64]) -> Result<()> {
        let engine = DBreezeEngine::open(dir)?;
        let mut order = keys.to_vec();
        let update = label.starts_with("update");
        let delete = label.starts_with("delete");
        let batch = if label.starts_with("batch") {
            1000
        } else {
            keys.len()
        };
        let rks = matches!(label, "random_rks" | "update_rks" | "update_append");
        let append = label.ends_with("_append");
        let start = Instant::now();
        if label == "delete_sorted" {
            order.sort_unstable();
        }
        for chunk in order.chunks(batch) {
            let mut tx = engine.get_transaction()?;
            if append {
                tx.technical_set_table_overwrite_is_not_allowed("kv")?;
            }
            for (i, &k) in chunk.iter().enumerate() {
                if delete {
                    tx.remove_key("kv", k)?;
                } else if rks {
                    tx.insert_random_key_sorter("kv", k, self.value(k, update))?;
                    if (i + 1) % 100_000 == 0 {
                        tx.flush(Some("kv"))?;
                    }
                } else {
                    tx.insert("kv", k, self.value(k, update))?;
                }
            }
            tx.commit()?;
        }
        let elapsed = start.elapsed();
        let tx = engine.get_transaction()?;
        assert_eq!(
            tx.count("kv")? as usize,
            self.random.len() - if delete { keys.len() } else { 0 }
        );
        for &k in keys
            .iter()
            .step_by((keys.len() / 256).max(1))
            .chain(keys.last())
        {
            let row = tx.select::<i64, Vec<u8>>("kv", k)?;
            if delete {
                assert!(!row.exists())
            } else {
                assert_eq!(row.value()?.unwrap(), self.value(k, update));
            }
        }
        drop(tx);
        drop(engine);
        let sum = keys.iter().fold(0u64, |sum, &k| {
            sum.wrapping_add(if delete {
                k as u64 * 397
            } else {
                checksum(k, self.value(k, update))
            })
        });
        report(dir, label, keys.len(), elapsed, sum, keys.len())
    }
    fn prefix_fixture(&self, dir: &Path, groups: usize) -> Result<()> {
        let db = DBreezeEngine::open(dir)?;
        let mut tx = db.get_transaction()?;
        let width = self.random.len() / groups;
        for g in 0..groups {
            let mut key = [0u8; 12];
            key[..4].copy_from_slice(&(g as i32).to_be_bytes());
            for i in 0..width {
                key[4..].copy_from_slice(&(i as i64).to_be_bytes());
                tx.insert("prefix", key, self.value((g * width + i) as i64, false))?;
            }
        }
        tx.commit()
    }
    fn read(&self, dir: &Path, label: &str) -> Result<()> {
        let n = self.random.len();
        let points = n.min(250000);
        let groups = (n / 100).min(1000);
        if label == "prefix" {
            self.prefix_fixture(dir, groups)?;
        }
        let keys: Vec<_> = self.random[..points]
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                if label == "mixed" && i % 10 == 0 {
                    (n + i + 1) as i64
                } else {
                    k
                }
            })
            .collect();
        let db = DBreezeEngine::open(dir)?;
        let mut count = 0usize;
        let mut sum = 0u64;
        let start = Instant::now();
        {
            let mut tx = db.get_transaction()?;
            match label {
                "point" | "mixed" => {
                    for &k in &keys {
                        let row = tx.select::<i64, Vec<u8>>("kv", k)?;
                        if row.exists() {
                            count += 1;
                            sum = sum.wrapping_add(checksum(k, &row.value()?.unwrap()));
                        }
                    }
                }
                "forward" | "backward" => {
                    tx.values_lazy_loading_is_on = false;
                    let scan = if label == "forward" {
                        Scan::default()
                    } else {
                        Scan::default().backward()
                    };
                    for item in tx.scan::<i64, Vec<u8>>("kv", scan)? {
                        let row = item?;
                        assert_eq!(
                            row.key as usize,
                            if label == "forward" {
                                count
                            } else {
                                n - count - 1
                            }
                        );
                        sum = sum.wrapping_add(checksum(row.key, &row.value()?.unwrap()));
                        count += 1;
                    }
                }
                "ranges" => {
                    tx.values_lazy_loading_is_on = false;
                    let width = (n / 100).min(1000);
                    let ranges = n / width;
                    for i in 0..ranges {
                        let first = ((n - width) * i / (ranges - 1)) as i64;
                        let last = first + width as i64 - 1;
                        let scan = Scan::default().start(first, true)?.stop(last, true)?;
                        let mut expected = first;
                        for item in tx.scan::<i64, Vec<u8>>("kv", scan)? {
                            let row = item?;
                            assert_eq!(row.key, expected);
                            sum = sum.wrapping_add(checksum(row.key, &row.value()?.unwrap()));
                            expected += 1;
                            count += 1;
                        }
                        assert_eq!(expected, last + 1);
                    }
                }
                "prefix" => {
                    tx.values_lazy_loading_is_on = false;
                    for g in 0..groups {
                        let scan = Scan::default().prefix((g as i32).to_be_bytes())?;
                        for (i, row) in tx.scan::<Vec<u8>, Vec<u8>>("prefix", scan)?.enumerate() {
                            let row = row?;
                            assert_eq!(&row.key[..4], &(g as i32).to_be_bytes());
                            assert_eq!(&row.key[4..], &(i as i64).to_be_bytes());
                            sum = sum.wrapping_add(checksum(
                                ((g as i64) << 32) ^ i as i64,
                                &row.value()?.unwrap(),
                            ));
                            count += 1;
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        let elapsed = start.elapsed();
        drop(db);
        let ops = if matches!(label, "point" | "mixed") {
            points
        } else {
            n
        };
        assert_eq!(
            count,
            if label == "mixed" {
                points * 9 / 10
            } else {
                ops
            }
        );
        report(dir, label, ops, elapsed, sum, count)
    }
    fn workers(&self, dir: &Path, write: bool) -> Result<()> {
        let engine = DBreezeEngine::open(dir)?;
        let db = &engine;
        let workers = if write { 20 } else { 4 };
        let per = if write {
            self.random.len() / 100
        } else {
            self.random.len().min(100000)
        };
        let tables: Vec<_> = (0..workers).map(|i| format!("mt_{i:02}")).collect();
        if write {
            for table in &tables {
                {
                    let mut tx = db.get_transaction()?;
                    tx.insert(table, i64::MIN, self.value(0, false))?;
                    tx.commit()?;
                }
                let mut tx = db.get_transaction()?;
                tx.remove_key(table, i64::MIN)?;
                tx.commit()?;
            }
        }
        let ready = std::sync::Barrier::new(workers + 1);
        let gate = std::sync::Barrier::new(workers + 1);
        let (elapsed, mut sum) = thread::scope(|s| -> Result<_> {
            let mut threads = Vec::new();
            for (worker, table) in tables.iter().enumerate() {
                let (ready, gate) = (&ready, &gate);
                threads.push(s.spawn(move || -> Result<u64> {
                    ready.wait();
                    gate.wait();
                    let mut sum = 0u64;
                    if write {
                        for first in (0..per).step_by(50) {
                            let mut tx = db.get_transaction()?;
                            for k in first..first + 50 {
                                tx.insert(
                                    table,
                                    k as i64,
                                    self.value((worker * per + k) as i64, false),
                                )?;
                            }
                            tx.commit()?;
                        }
                    } else {
                        let tx = db.get_transaction()?;
                        for i in 0..per {
                            let key = self.random[(worker * per + i) % self.random.len()];
                            let row = tx.select::<i64, Vec<u8>>("kv", key)?;
                            assert!(row.exists());
                            sum = sum.wrapping_add(checksum(key, &row.value()?.unwrap()));
                        }
                    }
                    Ok(sum)
                }));
            }
            ready.wait();
            let start = Instant::now();
            gate.wait();
            let mut sum = 0u64;
            for t in threads {
                sum = sum.wrapping_add(t.join().unwrap()?);
            }
            Ok((start.elapsed(), sum))
        })?;
        if write {
            let tx = db.get_transaction()?;
            for (worker, table) in tables.iter().enumerate() {
                let mut count = 0;
                for item in tx.scan::<i64, Vec<u8>>(table, Scan::default().eager())? {
                    let row = item?;
                    assert_eq!(row.key, count as i64);
                    let v = row.value()?.unwrap();
                    assert_eq!(v, self.value((worker * per + count) as i64, false));
                    sum = sum.wrapping_add(checksum(((worker as i64) << 48) ^ row.key, &v));
                    count += 1;
                }
                assert_eq!(count, per);
            }
        }
        drop(engine);
        report(
            dir,
            if write { "parallel" } else { "read4" },
            workers * per,
            elapsed,
            sum,
            workers * per,
        )
    }
    pub(crate) fn run(&self, root: &Path, common_only: bool) -> Result<()> {
        let n = self.random.len();
        let main = root.join("seq");
        let seq: Vec<_> = (0..n as i64).collect();
        let inserts = if common_only {
            &["seq", "batch"][..]
        } else {
            &["seq", "batch", "batch_append"]
        };
        for &label in inserts {
            self.write(&root.join(label), label, &seq)?;
        }
        self.workers(&root.join("parallel"), true)?;
        let random_inserts = if common_only {
            &["random"][..]
        } else {
            &["random", "random_rks"]
        };
        for &label in random_inserts {
            self.write(&root.join(label), label, &self.random)?;
        }
        for label in ["point", "mixed", "forward", "backward", "ranges"] {
            self.read(&main, label)?;
        }
        self.workers(&main, false)?;
        self.read(&root.join("prefix"), "prefix")?;
        let edits = if common_only {
            &["update", "delete"][..]
        } else {
            &[
                "update",
                "update_rks",
                "update_append",
                "delete",
                "delete_sorted",
            ]
        };
        for &label in edits {
            let dir = root.join(label);
            fs::create_dir(&dir)?;
            for e in fs::read_dir(&main)? {
                let file = e?;
                fs::copy(file.path(), dir.join(file.file_name()))?;
            }
            self.write(
                &dir,
                label,
                &self.random[..if label.starts_with("update") {
                    n / 4
                } else {
                    n / 10
                }],
            )?;
        }
        Ok(())
    }
}
#[allow(dead_code)]
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    for n in [10_000, 1_000_000] {
        if n > 10000 && args.len() > 3 {
            break;
        }
        let home = Path::new(&args[1]).join(n.to_string());
        fs::create_dir(&home)?;
        Input::load(Path::new(&args[2]), n)?.run(&home, false)?;
    }
    Ok(())
}
