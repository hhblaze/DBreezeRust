//! Exact graph rows plus bitwise distances from the same search queries as NeighborProbe.
use dbreeze::{
    DBreezeEngine, Result, Transaction,
    vector::{Component, Net8VectorTableParameters as Params},
};
fn inputs<T: Component>(i: i32, n: usize) -> Vec<T> {
    let mut state = i as u32 + 11;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            T::from_f64(((state >> 16) as i32 - 32768) as f64)
        })
        .collect()
}
fn run<T: Component + Sync>(
    t: &mut Transaction<'_>,
    action: &str,
    name: &str,
    width: usize,
    kind: &str,
    heuristic: i32,
) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: if kind == "later" { 1 } else { 1000 },
        neighbour_selection: heuristic,
        ..Default::default()
    };
    let axis = || {
        let mut v = vec![T::from_f64(0.); width];
        v[0] = T::from_f64(1.);
        v
    };
    let count = t.vectors_count_net8(name, Some(&p), false)?;
    if action == "seed" {
        assert_eq!(count, 0);
        if kind == "later" {
            t.vectors_insert_net8(name, Some(&mut [(-150, axis())]), Some(&p))?;
        }
        let mut rows: Vec<_> = match kind {
            "cluster" => (1..=31)
                .map(|i| {
                    (
                        i,
                        vec![T::from_f64(1.), T::from_f64((i as f32 * 0.01) as f64)],
                    )
                })
                .chain([(32, vec![T::from_f64(0.), T::from_f64(-1.)])])
                .collect(),
            "equal" => (0..72).map(|i| (i, axis())).collect(),
            _ => (0..257)
                .map(|i| (i as i64 - 10, inputs::<T>(i, width)))
                .collect(),
        };
        t.vectors_insert_net8(name, Some(&mut rows), Some(&p))?;
        t.commit()?;
    } else if action == "append" {
        assert!(count >= 32);
        let mut rows = if kind == "cluster" {
            vec![(33, axis())]
        } else {
            (301..309)
                .map(|i| (i as i64, inputs::<T>(i, width)))
                .collect()
        };
        t.vectors_insert_net8(name, Some(&mut rows), Some(&p))?;
        t.commit()?;
    } else {
        assert_eq!(action, "read");
    }
    let stats = t.verify_vector_table(name)?;
    assert_eq!(stats.nodes, stats.ids);
    assert_eq!(stats.deleted, 0);
    for row in t.select_forward::<Vec<u8>, Vec<u8>>(name)? {
        use std::fmt::Write;
        let r = row?;
        if r.key[0] > 4 {
            break;
        }
        let mut out = String::new();
        for b in &r.key {
            write!(out, "{b:02X}").unwrap();
        }
        out.push('/');
        for b in r.value_bytes()?.unwrap() {
            write!(out, "{b:02X}").unwrap();
        }
        println!("{name} {out}");
    }
    for mut q in [axis(), inputs::<T>(33, width), inputs::<T>(193, width)] {
        let hits = t.vectors_search_similar_net8(name, &mut q, 10, Some(&p), true)?;
        println!(
            "{name} hits {}",
            hits.into_iter()
                .map(|(i, d)| format!("{i}/{:016X}", d.as_f64().to_bits()))
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let db = DBreezeEngine::open(&args[2])?;
    for heuristic in 0..=1 {
        for kind in ["cluster", "equal", "first", "later"] {
            let cluster = kind == "cluster";
            run::<f32>(
                &mut db.get_transaction()?,
                &args[1],
                &format!("{kind}{heuristic}F"),
                if cluster { 2 } else { 7 },
                kind,
                heuristic,
            )?;
            run::<f64>(
                &mut db.get_transaction()?,
                &args[1],
                &format!("{kind}{heuristic}D"),
                if cluster { 2 } else { 3 },
                kind,
                heuristic,
            )?;
        }
    }
    Ok(())
}
