use dbreeze::{
    DBreezeEngine, Result,
    vector::{TurboQuantMode, TurboQuantParams, VectorTableParameters},
};
fn options(prefix: u8, bit_width: u8, random_seed: i32) -> VectorTableParameters {
    VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        turbo_quant: TurboQuantParams {
            mode: match prefix {
                6 => TurboQuantMode::Mse,
                7 => TurboQuantMode::InnerProduct,
                _ => TurboQuantMode::None,
            },
            bit_width,
            random_seed,
        },
        ..Default::default()
    }
}
fn point(i: usize) -> Vec<f32> {
    let mut result = vec![0.; 8];
    result[i] = 1.;
    result
}
fn set(
    db: &DBreezeEngine,
    table: &str,
    settings: VectorTableParameters,
    id: i64,
    axis: usize,
    rollback: bool,
) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.set_vector_table_parameters(table, settings)?;
    tx.vectors_insert(table, &[(id, point(axis))])?;
    if rollback {
        tx.rollback();
    } else {
        tx.commit()?;
    }
    Ok(())
}
fn hex(data: &Option<Vec<f32>>) -> String {
    match data {
        None => "null".into(),
        Some(v) => v.iter().map(|x| format!("{:08X}", x.to_bits())).collect(),
    }
}
pub fn run(db: &DBreezeEngine, mode: &str) -> Result<()> {
    if mode == "seed" || mode == "edit" {
        let widths = if mode == "seed" {
            set(db, "history", options(5, 4, 42), 7, 0, false)?;
            set(db, "mix7", options(7, 9, 42), 9, 7, false)?;
            1..=4
        } else {
            set(db, "history", options(6, 5, 42), 7, 1, false)?;
            set(db, "mix7", options(7, 9, 42), 10, 6, false)?;
            set(db, "history", options(7, 6, 42), 7, 2, false)?;
            5..=8
        };
        for prefix in [6, 7] {
            for width in widths.clone() {
                set(
                    db,
                    &format!("mix{prefix}"),
                    options(prefix, width, 42),
                    width.into(),
                    (width - 1) as usize,
                    false,
                )?;
            }
        }
        return Ok(());
    }
    if mode == "undo" || mode == "reset" {
        return set(db, "history", options(5, 4, 42), 7, 3, mode == "undo");
    }
    assert_eq!(mode, "read");
    for table in ["history", "mix6", "mix7"] {
        {
            let tx = db.get_transaction()?;
            let stats = tx.verify_vector_table(table)?;
            assert_eq!(stats.ids_without_payload, 0);
            assert_eq!(stats.ids_with_multiple_payloads, 0);
            for row in tx.select_forward::<Vec<u8>, Vec<u8>>(table)? {
                let row = row?;
                let body = super::hex(row.value_bytes()?.unwrap());
                println!("{table} {} {body}", super::hex(&row.key));
            }
        }
        for (prefix, width, seed) in [
            (5, 4, 42),
            (6, 2, 42),
            (6, 8, 42),
            (6, 8, -14),
            (7, 1, 42),
            (7, 6, 42),
            (7, 6, -14),
        ] {
            let mut t = db.get_transaction()?;
            t.set_vector_table_parameters(table, options(prefix, width, seed))?;
            let rows = t
                .vectors_get_all_nullable::<f32>(table, true)?
                .collect::<Result<Vec<_>>>()?;
            let ids = rows.iter().map(|x| x.0).collect::<Vec<_>>();
            let direct = t
                .vectors_get_by_external_id_nullable::<f32>(table, &ids, true)?
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(rows, direct);
            let all = rows
                .iter()
                .map(|(id, v)| format!("{id}/{}", hex(v)))
                .collect::<Vec<_>>();
            println!(
                "read {table} {prefix} {width} {seed} {} {} {}",
                t.vectors_count(table, false)?,
                t.vectors_count(table, true)?,
                all.join(",")
            );
            if rows.iter().any(|r| r.1.is_none()) {
                continue;
            }
            for axis in 0..4 {
                let hits = t.vectors_search_similar(table, &point(axis), 20, true)?;
                println!(
                    "axis {axis} {}",
                    hits.into_iter()
                        .map(|(id, d)| format!("{id}/{:08X}", d.to_bits()))
                        .collect::<Vec<_>>()
                        .join(",")
                );
            }
        }
    }
    Ok(())
}
