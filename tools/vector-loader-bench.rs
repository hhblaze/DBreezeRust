use dbreeze::{DBreezeEngine, Result, Transaction, vector::VectorTableParameters};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

const N: usize = 10000;
const TABLE: &str = "external";
fn code(id: i64) -> i64 {
    ((id + 30) * 40503 + 27) & 65535
}
fn value(id: i64) -> Vec<f32> {
    (0..16)
        .map(|i| {
            if code(id) & (1 << i) != 0 {
                0.25
            } else {
                -0.25
            }
        })
        .collect()
}
fn query(id: i64) -> Vec<f32> {
    (0..16)
        .map(|i| ((1 << i) * if code(id) & (1 << i) != 0 { 1 } else { -1 }) as f32)
        .collect()
}
fn check(id: i64, v: &[f32]) {
    assert_eq!(v.len(), 16);
    let mut mask = 0;
    for (i, &x) in v.iter().enumerate() {
        assert_eq!(x.abs(), 0.25);
        mask |= i64::from(x > 0.) << i;
    }
    assert_eq!(mask, code(id));
}
fn setup(t: &mut Transaction<'_>, calls: Rc<Cell<usize>>) -> Result<()> {
    t.set_vector_table_parameters(
        TABLE,
        VectorTableParameters {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        },
    )?;
    t.set_vector_loader(TABLE, move |id| {
        calls.set(calls.get() + 1);
        Ok(value(id))
    });
    Ok(())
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

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let db = DBreezeEngine::open(&args[2])?;
    let calls = Rc::new(Cell::new(0));
    let mut t = db.get_transaction()?;
    setup(&mut t, calls.clone())?;
    if args[1] == "create" {
        let points = (0..N as i64).map(|i| (i, value(i))).collect::<Vec<_>>();
        t.vectors_insert(TABLE, &points)?;
        return t.commit();
    }
    assert_eq!(t.vectors_count(TABLE, false)?, N as u64);
    let queries = (0..100)
        .map(|i| query(i * 7919 % N as i64))
        .collect::<Vec<_>>();
    for trial in -1..5 {
        for op in ["scan", "point", "query"] {
            let count = if op == "query" { queries.len() } else { N };
            let mut latencies = vec![0u64; if op == "scan" { 0 } else { count }];
            let mut digest = 0u64;
            calls.set(0);
            let start_bytes = allocated();
            let start = Instant::now();
            let mut add = |v: u64| digest = digest.wrapping_mul(16777619) ^ v;
            if op == "scan" {
                let mut n = 0;
                for row in t.vectors_get_all::<f32>(TABLE, true)? {
                    let (id, v) = row?;
                    assert_eq!(id, n);
                    check(id, &v);
                    add(id as u64);
                    n += 1;
                }
                assert_eq!(n, N as i64);
            } else if op == "point" {
                for (i, elapsed) in latencies.iter_mut().enumerate() {
                    let id = (i * 7919 % N) as i64;
                    let since = Instant::now();
                    let found = t.vectors_get_by_external_id::<f32>(TABLE, &[id], true)?;
                    *elapsed = since.elapsed().as_nanos() as u64;
                    assert_eq!(found.len(), 1);
                    assert_eq!(found[0].0, id);
                    check(id, &found[0].1);
                    add(id as u64);
                }
            } else {
                for (q, elapsed) in queries.iter().zip(&mut latencies) {
                    let since = Instant::now();
                    let rows = t.vectors_search_similar(TABLE, q, 10, true)?;
                    *elapsed = since.elapsed().as_nanos() as u64;
                    assert_eq!(rows.len(), 10);
                    for (id, d) in rows {
                        add(id as u64);
                        add(d.to_bits() as u64);
                    }
                }
            }
            let ns = start.elapsed().as_nanos();
            let bytes = if start_bytes < 0 {
                -1
            } else {
                allocated() - start_bytes
            };
            if trial >= 0 {
                latencies.sort_unstable();
                let p = |i: usize| {
                    if latencies.is_empty() {
                        0
                    } else {
                        latencies[(count - 1) * i / 100]
                    }
                };
                println!(
                    "{trial},{op},{count},{ns},{},{},{},{},{digest:016X},{bytes}",
                    p(50),
                    p(95),
                    p(99),
                    calls.get()
                );
            }
        }
    }
    Ok(())
}
