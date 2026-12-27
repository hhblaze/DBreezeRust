use dbreeze::{DBreezeEngine, Result, Scan, Transaction, vector::VectorTableParameters};
use std::time::Instant;

fn main() -> Result<()> {
    for measured in [false, true] {
        trial(measured)?;
    }
    Ok(())
}

fn read(v: &[u8]) -> i64 {
    1 + v[0] as i64 * 257 + v[255] as i64
}

fn points(tx: &Transaction<'_>, keys: &[i32], n: usize, mixed: bool) -> Result<i64> {
    let mut sum = 0;
    for (i, &k) in keys.iter().enumerate() {
        let key = if mixed && i % 10 == 0 {
            (n + i) as i64
        } else {
            k as i64
        };
        let row = tx.select::<i64, Vec<u8>>("kv", key)?;
        if row.exists() {
            sum += read(&row.value()?.unwrap());
        }
    }
    Ok(sum)
}

fn trial(measured: bool) -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let home = std::path::Path::new(&args[1]).join(if measured { "measure" } else { "warmup" });
    std::fs::create_dir_all(&home)?;
    let db = if args[2] == "disk" {
        DBreezeEngine::open(home)?
    } else {
        DBreezeEngine::memory()?
    };
    let raw = std::fs::read(&args[3])?;
    let mut input = raw.chunks_exact(4).map(|s| <[u8; 4]>::try_from(s).unwrap());
    let total = i32::from_le_bytes(input.next().unwrap()) as usize;
    let n = if measured { total } else { 4000 };
    let keys: Vec<_> = input
        .by_ref()
        .take(total)
        .map(i32::from_le_bytes)
        .filter(|k| *k < n as i32)
        .collect();
    assert_eq!(keys.len(), n);
    let report = |key: &str, count: usize, start: Instant, sum: i64| {
        let ns = start.elapsed().as_nanos();
        if measured {
            println!("{key},{count},{ns},{sum}");
        }
    };
    if args[4] == "rows" {
        let data: Vec<Vec<u8>> = (0..4096)
            .map(|k| {
                (0..256)
                    .map(|j| (k * 31 + j * 17 + (k >> 8)) as u8)
                    .collect()
            })
            .collect();
        let val = |k: i32| data[k as usize & 4095].as_slice();
        let expected = keys.iter().map(|&k| read(val(k))).sum::<i64>();
        for shuffled in [false, true] {
            let table = if shuffled { "kv" } else { "seq" };
            let mut tx = db.get_transaction()?;
            let start = Instant::now();
            for (i, &key) in keys.iter().enumerate() {
                let k = if shuffled { key } else { i as i32 };
                tx.insert(table, k as i64, val(k))?;
            }
            tx.commit()?;
            report(if shuffled { "random" } else { "seq" }, n, start, 0);
            assert_eq!(tx.count(table)?, n as u64);
        }
        {
            let mut tx = db.get_transaction()?;
            let traverse = |tx: &Transaction<'_>, scan| -> Result<i64> {
                let mut sum = 0;
                for row in tx.scan::<i64, Vec<u8>>("kv", scan)? {
                    sum += read(&row?.value()?.unwrap());
                }
                Ok(sum)
            };
            assert_eq!(traverse(&tx, Scan::default())?, expected);
            for mixed in [false, true] {
                let start = Instant::now();
                let sum = points(&tx, &keys, n, mixed)?;
                report(if mixed { "mixed" } else { "point" }, n, start, sum);
                assert_eq!(
                    sum,
                    keys.iter()
                        .enumerate()
                        .filter(|(i, _)| !mixed || i % 10 != 0)
                        .map(|(_, &k)| read(val(k)))
                        .sum::<i64>()
                );
            }
            tx.values_lazy_loading_is_on = false;
            for reverse in [false, true] {
                let start = Instant::now();
                let sum = traverse(
                    &tx,
                    if reverse {
                        Scan::default().backward()
                    } else {
                        Scan::default()
                    },
                )?;
                report(if reverse { "backward" } else { "forward" }, n, start, sum);
                assert_eq!(sum, expected);
            }
            for width in [32, 1000, 256] {
                let start = Instant::now();
                let mut sum = 0;
                for j in 0..n / width {
                    if width == 256 {
                        let prefix = [128, 0, 0, 0, 0, (j >> 8) as u8, j as u8];
                        for row in
                            tx.scan::<Vec<u8>, Vec<u8>>("kv", Scan::default().prefix(&prefix)?)?
                        {
                            sum += read(&row?.value()?.unwrap());
                        }
                    } else {
                        let first = (j * 7919 % (n / width) * width) as i64;
                        sum += traverse(
                            &tx,
                            Scan::default()
                                .start(first, true)?
                                .stop(first + width as i64, false)?,
                        )?;
                    }
                }
                report(
                    match width {
                        32 => "range32",
                        1000 => "range1000",
                        _ => "prefix",
                    },
                    n / width,
                    start,
                    sum,
                );
                assert_eq!(
                    sum,
                    (0..n / width * width)
                        .map(|k| read(val(k as i32)))
                        .sum::<i64>()
                );
            }
        }
        for write in [false, true] {
            let names = ["shard0", "shard1", "shard2", "shard3"];
            let start = Instant::now();
            let sum = std::thread::scope(|s| -> Result<i64> {
                let jobs = names
                    .iter()
                    .enumerate()
                    .map(|(i, &name)| {
                        let db = &db;
                        let slice = &keys[i * n / 4..(i + 1) * n / 4];
                        s.spawn(move || -> Result<i64> {
                            let mut tx = db.get_transaction()?;
                            if !write {
                                return points(&tx, slice, n, false);
                            }
                            for &k in slice {
                                tx.insert(name, k as i64, val(k))?;
                            }
                            tx.commit()?;
                            Ok(0)
                        })
                    })
                    .collect::<Vec<_>>();
                jobs.into_iter().map(|j| j.join().unwrap()).sum()
            })?;
            report(if write { "write4" } else { "read4" }, n, start, sum);
            if write {
                let tx = db.get_transaction()?;
                let mut actual = 0;
                for name in names {
                    for r in tx.select_forward::<i64, Vec<u8>>(name)? {
                        actual += read(&r?.value()?.unwrap());
                    }
                }
                assert_eq!(actual, expected);
            } else {
                assert_eq!(sum, expected);
            }
        }
        {
            let mut tx = db.get_transaction()?;
            let start = Instant::now();
            for &k in &keys[..n / 4] {
                tx.insert("kv", k as i64, val(k + 1))?;
            }
            tx.commit()?;
            report("update", n / 4, start, 0);
            for &k in &keys[..n / 4] {
                assert_eq!(
                    tx.select::<_, Vec<u8>>("kv", k as i64)?.value()?.unwrap(),
                    val(k + 1)
                );
            }
            let start = Instant::now();
            for &k in &keys[..n / 10] {
                tx.remove_key("kv", k as i64)?;
            }
            tx.commit()?;
            report("delete", n / 10, start, 0);
            assert_eq!(tx.count("kv")?, (n - n / 10) as u64);
            for &k in &keys[..n / 10] {
                assert!(!tx.select::<_, Vec<u8>>("kv", k as i64)?.exists());
            }
        }
        let m = n / 4;
        {
            let mut tx = db.get_transaction()?;
            let start = Instant::now();
            let mut parent = tx.insert_table("nested", 42u8, 0)?;
            let mut child = parent.get_table(12, 3)?;
            for i in 0..m {
                let k = (i * 7919 % m) as i32;
                child.insert(k, k ^ 0x55aa55aa)?;
            }
            tx.commit()?;
            report("nested_insert", m, start, 0);
        }
        {
            let tx = db.get_transaction()?;
            let mut child = tx.select_table("nested", 42u8, 0)?.get_table(12, 3)?;
            assert_eq!(child.count(), m);
            let goal = (0..m).map(|i| (i as i32 ^ 0x55aa55aa) as i64).sum::<i64>();
            let start = Instant::now();
            let mut sum = 0;
            for i in 0..m {
                sum += child.select::<i32>((i * 7907 % m) as i32)?.unwrap() as i64;
            }
            report("nested_select", m, start, sum);
            assert_eq!(sum, goal);
            child.values_lazy_loading_is_on = false;
            let start = Instant::now();
            let mut sum = 0;
            for row in child.scan::<i32, i32>(Scan::default()) {
                sum += row?.value()?.unwrap() as i64;
            }
            report("nested_scan", m, start, sum);
            assert_eq!(sum, goal);
        }
        return Ok(());
    }
    let size = if measured { 10000 } else { 1000 };
    let queries = if measured { 200 } else { 20 };
    let docs: Vec<_> = (0..size)
        .map(|i| {
            (
                (i as i32).to_be_bytes(),
                format!("code{:03}end", i % 100),
                format!("tag{:03}", i % 100),
            )
        })
        .collect();
    let tokens: Vec<_> = (0..100)
        .map(|i| (format!("de{i:03}e"), format!("tag{i:03}")))
        .collect();
    {
        let mut tx = db.get_transaction()?;
        let start = Instant::now();
        for (id, word, tag) in &docs {
            tx.text_insert("words", id, word, tag)?;
        }
        tx.commit()?;
        report("text_insert", size, start, 0);
    }
    {
        let tx = db.get_transaction()?;
        for sub in [false, true] {
            let mut sum = 0;
            let start = Instant::now();
            for j in 0..queries {
                let (part, tag) = &tokens[j % 100];
                let hits = tx.text_search(
                    "words",
                    if sub { part } else { "" },
                    if sub { "" } else { tag },
                    false,
                )?;
                let mut count = 0;
                for id in hits.document_ids() {
                    sum += i32::from_be_bytes(id.try_into().unwrap()) as i64;
                    count += 1;
                }
                assert_eq!(count, size / 100);
            }
            report(if sub { "substring" } else { "exact" }, queries, start, sum);
        }
    }
    let mut vector = || {
        input
            .by_ref()
            .take(32)
            .map(f32::from_le_bytes)
            .collect::<Vec<_>>()
    };
    let items = (0..size).map(|i| (i as i64, vector())).collect::<Vec<_>>();
    let query = (0..queries).map(|_| vector()).collect::<Vec<_>>();
    let params = || VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    {
        let mut tx = db.get_transaction()?;
        tx.set_vector_table_parameters("vectors", params())?;
        let start = Instant::now();
        tx.vectors_insert("vectors", &items)?;
        tx.commit()?;
        report("vector_insert", size, start, 0);
    }
    {
        let mut tx = db.get_transaction()?;
        tx.set_vector_table_parameters("vectors", params())?;
        let mut ids = Vec::with_capacity(queries * 10);
        let start = Instant::now();
        for q in &query {
            let found = tx.vectors_search_similar("vectors", q, 10, true)?;
            assert_eq!(found.len(), 10);
            ids.extend(found.into_iter().map(|e| e.0));
        }
        report("knn", queries, start, 0);
        if measured {
            println!(
                "IDs {}",
                ids.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }
    Ok(())
}
