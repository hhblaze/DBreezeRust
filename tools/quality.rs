//! Write independent row, coordinate and query observations for vector-quality.py.
use dbreeze::{
    DBreezeEngine, Result, Scan,
    utils::gunzip,
    vector::{Component, TurboQuantMode, TurboQuantParams, VectorTableParameters},
};
use std::fs::File;
use std::io::{BufWriter, Write};

const TABLE: &str = "quality";
const DIM: usize = 16;

fn run<T: Component + Sync>(args: &[String]) -> Result<()> {
    let (action, path, mode) = (&args[1], &args[2], &args[3]);
    let n: usize = args[4].parse().unwrap();
    let mut state = 11u32;
    let data: Vec<Vec<T>> = (0..2 * n + 100)
        .map(|_| {
            (0..DIM)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    T::from_f64((state >> 16) as f64 - 32768.)
                })
                .collect()
        })
        .collect();
    let engine = DBreezeEngine::open(path)?;
    let mut tx = engine.get_transaction()?;
    let quant = match mode.as_str() {
        "f32" | "f64" => TurboQuantParams::default(),
        s => TurboQuantParams {
            mode: if s.starts_with('m') {
                TurboQuantMode::Mse
            } else {
                TurboQuantMode::InnerProduct
            },
            bit_width: s[1..].parse().unwrap(),
            random_seed: 42,
        },
    };
    let params = VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        turbo_quant: quant,
        ..Default::default()
    };
    tx.set_vector_table_parameters(TABLE, params)?;
    if matches!(action.as_str(), "create" | "edit" | "edit-same") {
        let edit = action != "create";
        if edit {
            let remove = (0..n as i64).step_by(37).collect::<Vec<_>>();
            tx.vectors_remove(TABLE, &remove)?;
            tx.commit()?;
            if action == "edit" {
                drop(tx);
                tx = engine.get_transaction()?;
                tx.set_vector_table_parameters(TABLE, params)?;
            }
        }
        let items = (0..n)
            .step_by(if edit { 74 } else { 1 })
            .map(|id| {
                (
                    id as i64,
                    data[if edit { n + 100 + id } else { id }].clone(),
                )
            })
            .collect::<Vec<_>>();
        tx.vectors_insert(TABLE, &items)?;
        return tx.commit();
    }
    assert!(matches!(action.as_str(), "read" | "reread"));
    let file = |suffix: &str| File::create(format!("{}.{}", args[5], suffix)).map(BufWriter::new);
    let mut rows = file("rows")?;
    for row in tx.scan::<Vec<u8>, Vec<u8>>(TABLE, Scan::default())? {
        let row = row?;
        let mut v = row.value()?.unwrap();
        if row.key[0] == 5 {
            v = gunzip(&v, DIM * 8)?;
        }
        rows.write_all(&[u8::try_from(row.key.len()).unwrap()])?;
        rows.write_all(&row.key)?;
        rows.write_all(&(v.len() as u32).to_le_bytes())?;
        rows.write_all(&v)?;
    }
    rows.flush()?;
    let mut vectors = file("vectors")?;
    for deleted in [false, true] {
        vectors.write_all(&tx.vectors_count(TABLE, deleted)?.to_le_bytes())?;
    }
    for pair in tx.vectors_get_all::<T>(TABLE, true)? {
        let (id, values) = pair?;
        assert_eq!(values.len(), DIM);
        vectors.write_all(&id.to_le_bytes())?;
        vectors.write_all(&T::pack(&values))?;
    }
    vectors.flush()?;
    let mut hits = file("hits")?;
    let mut query = |i: usize, k: usize, live: bool| -> Result<()> {
        write!(hits, "{i} {k} {} ", u8::from(live))?;
        for (index, (id, d)) in tx
            .vectors_search_similar(TABLE, &data[i], k, live)?
            .into_iter()
            .enumerate()
        {
            if index > 0 {
                hits.write_all(b" ")?;
            }
            write!(hits, "{id}/")?;
            for byte in T::pack(&[d]).iter().rev() {
                write!(hits, "{byte:02X}")?;
            }
        }
        writeln!(hits)?;
        Ok(())
    };
    for i in 0..100 {
        let mut id = i * 97 % n;
        if action == "reread" && id.is_multiple_of(37) {
            id = if id.is_multiple_of(74) {
                n + 100 + id
            } else {
                id + 1
            };
        }
        query(id, 1, true)?;
        query(n + i, 1, true)?;
        query(n + i, 10, true)?;
    }
    for i in 0..16 {
        query(37 * i % n, 10, false)?;
    }
    hits.flush()
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args[3] == "f64" {
        run::<f64>(&args)
    } else {
        run::<f32>(&args)
    }
}
