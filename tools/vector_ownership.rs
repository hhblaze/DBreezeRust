//! V2-003. Independent writer, raw address check and graph verification.
use dbreeze::{
    DBreezeEngine, Result,
    utils::BytesProcessing,
    vector::{Component, Net8VectorTableParameters as Params},
};

fn exercise<T: Component + Sync>(
    db: &DBreezeEngine,
    precision: &str,
    action: &str,
    count: usize,
) -> Result<()> {
    for mode in ["one", "direct", "split", "same"] {
        for n in 0..count {
            let name = format!("{precision}-{mode}-{n}");
            let params = Params::<T> {
                quantity_of_logical_processors_to_compute: if mode == "one" { 1 } else { 2 },
                bucket_size: 32,
                ..Default::default()
            };
            let point = |x, y| vec![T::from_f64(x), T::from_f64(y)];
            let search = |tx: &mut dbreeze::Transaction<'_>| -> Result<()> {
                let hits = tx.vectors_search_similar_net8(
                    &name,
                    &mut point(3., 4.),
                    1,
                    Some(&params),
                    true,
                )?;
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].0, 1);
                Ok(())
            };
            if action == "write" {
                {
                    let mut tx = db.get_transaction()?;
                    tx.vectors_insert_net8(&name, Some(&mut [(1, point(3., 4.))]), Some(&params))?;
                    tx.commit()?;
                }
                if mode == "split" {
                    search(&mut db.get_transaction()?)?;
                }
                let mut tx = db.get_transaction()?;
                if matches!(mode, "one" | "same") {
                    search(&mut tx)?;
                }
                tx.vectors_insert_net8(
                    &name,
                    Some(&mut [(2, point(4., 3.)), (3, point(0., -2.))]),
                    Some(&params),
                )?;
                tx.commit()?;
                continue;
            }

            let mut tx = db.get_transaction()?;
            let mut raw = vec![];
            let mut unique = std::collections::BTreeSet::new();
            for row in tx.select_forward::<Vec<u8>, Vec<u8>>(&name)? {
                let row = row?;
                if row.key[0] == 4 {
                    let address = row.value()?.unwrap();
                    raw.push(format!(
                        "{}={}",
                        BytesProcessing::to_hex(&row.key),
                        BytesProcessing::to_hex(&address)
                    ));
                    unique.insert(address);
                }
            }
            assert_eq!(raw.len(), 3);
            let graph = tx.verify_vector_table(&name);
            let ids = tx
                .vectors_get_all_net8(&name, Some(&params), false)
                .and_then(|rows| rows.map(|row| row.map(|r| r.0)).collect::<Result<Vec<_>>>());
            let state = if unique.len() == 3 {
                graph?;
                assert_eq!(ids?, [1, 2, 3]);
                "valid"
            } else {
                assert!(graph.is_err() && ids.is_err(), "unexpected success {name}");
                "alias"
            };
            println!("{name} {state} {}", raw.join(" "));
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, path, count] = args.as_slice() else {
        panic!("expected action path count")
    };
    assert!(matches!(action.as_str(), "write" | "read"));
    assert_eq!(std::path::Path::new(path).exists(), action == "read");
    let count = count.parse().unwrap();
    let db = DBreezeEngine::open(path)?;
    exercise::<f32>(&db, "f32", action, count)?;
    exercise::<f64>(&db, "f64", action, count)
}
