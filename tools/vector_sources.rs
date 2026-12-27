use super::{DBreezeEngine, Params, Quant, Result, one, stored, two};
use dbreeze::{data_types::to_index, utils::FieldError};
use std::rc::Rc;

fn codec(mode: i32, bits: i32, size: i32) -> Params<f32> {
    let p = Params::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: size,
        ..Default::default()
    };
    p.turbo_quant.as_ref().unwrap().set(Quant {
        mode,
        bit_width: bits,
        random_seed: -14,
    });
    p
}

pub(super) fn settings(db: &DBreezeEngine) -> Result<()> {
    for bind in [false, true] {
        for size in [-1, 0, 1] {
            for mode in [-1, 0, 1, 2, 3] {
                for bits in [-1, 0, 1, 8, 9, 10] {
                    let mut tx = db.get_transaction()?;
                    let table = &format!("test{}_{size}_{mode}_{bits}", u8::from(bind));
                    let p = codec(mode, bits, size);
                    if bind {
                        tx.vectors_count_net8(table, Some(&p), false)?;
                    }
                    let mut values = [(1, vec![3f32, 4.])];
                    let good = codec(0, 6, 1);
                    let status = match tx.vectors_insert_net8(
                        table,
                        Some(&mut values),
                        Some(if bind { &good } else { &p }),
                    ) {
                        Ok(()) => "ok",
                        Err(e) => FieldError::from_io(&e).ok_or(e)?.exception_name(),
                    };
                    let [(.., v)] = values;
                    let draft = stored(&tx, table)?;
                    if status == "ok" {
                        tx.commit()?;
                    } else {
                        tx.rollback();
                    }
                    println!(
                        "settings {} {size} {mode} {bits} {status} {} {draft} {}",
                        u8::from(bind),
                        one(Some(v)),
                        stored(&tx, table)?
                    );
                }
            }
        }
    }
    Ok(())
}

fn point(axis: usize) -> Vec<f32> {
    let mut v = vec![0.; 8];
    v[axis] = 1.;
    v
}

pub(super) fn sources(db: &DBreezeEngine, action: &str) -> Result<()> {
    let write = |mode, axis, undo| -> Result<()> {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert_net8(
            "history",
            Some(&mut [(7, point(axis))]),
            Some(&codec(mode, 6, 32)),
        )?;
        let draft = stored(&tx, "history")?;
        if undo {
            tx.rollback();
        } else {
            tx.commit()?;
        }
        println!("write {mode} {axis} {draft} {}", stored(&tx, "history")?);
        Ok(())
    };
    let read = |step: &str| -> Result<()> {
        for mode in -1..3 {
            let mut tx = db.get_transaction()?;
            let p = (mode != -1).then(|| codec(mode, 6, 1));
            let value = tx
                .vectors_get_by_external_id_net8("history", &[7], p.as_ref(), false)?
                .next()
                .unwrap()?
                .1;
            let all = tx
                .vectors_get_all_net8("history", p.as_ref(), false)?
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(all.len(), 1);
            assert_eq!(value, all[0].1);
            let stats = tx.verify_vector_table("history")?;
            assert_eq!(stats.ids_with_multiple_payloads, 0);
            println!(
                "read {step} {mode} {} {}",
                one(value),
                stored(&tx, "history")?
            );
        }
        Ok(())
    };
    let sparse = || -> Result<()> {
        let mut tx = db.get_transaction()?;
        let ids = tx
            .vectors_get_all_net8("legacy", Some(&codec(0, 6, 1)), true)?
            .map(|r| r.map(|(id, _)| id.to_string()))
            .collect::<Result<Vec<_>>>()?;
        tx.verify_vector_table("legacy")?;
        println!("sparse {} {}", ids.join(","), stored(&tx, "legacy")?);
        Ok(())
    };
    match action {
        "source-seed" => {
            write(0, 0, false)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["legacy", "local", "double"])?;
            tx.vectors_insert_net8("local", Some(&mut [(1, point(0))]), Some(&codec(1, 6, 1)))?;
            tx.vectors_insert_net8("double", Some(&mut [(1, vec![1f64, 0.])]), None)?;
            tx.vectors_insert_net8("legacy", Some(&mut [(1, point(0))]), Some(&codec(0, 6, 1)))?;
            tx.commit()?;
            let mut bucket = tx
                .select::<_, Vec<u8>>("legacy", to_index(3, &[&0_i32])?)?
                .value()?
                .unwrap();
            let node = tx
                .select::<_, Vec<u8>>("legacy", to_index(2, &[&0_i32, &0_i32])?)?
                .value()?
                .unwrap();
            bucket[0] = 2;
            tx.remove_key("legacy", to_index(3, &[&0_i32])?)?;
            tx.remove_key("legacy", to_index(2, &[&0_i32, &0_i32])?)?;
            tx.insert("legacy", to_index(3, &[&1_i32])?, bucket)?;
            let key = to_index(2, &[&1_i32, &0_i32])?;
            tx.insert("legacy", key.clone(), node)?;
            tx.insert("legacy", to_index(4, &[&1_i64])?, key[1..].to_vec())?;
            tx.commit()?;
        }
        "source-edit" => {
            sparse()?;
            read("original")?;
            write(1, 1, false)?;
            read("mse")?;
            write(2, 2, false)?;
            read("product")?;
            write(0, 3, true)?;
            read("rollback")?;
            {
                let mut del = db.get_transaction()?;
                del.vectors_remove_net8("history", Some(&[7]), Some(&codec(0, 6, 1)))?;
                del.commit()?;
            }
            read("deleted")?;
            write(0, 3, false)?;
            read("replaced")?;
            write(2, 4, false)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["legacy", "local", "double"])?;
            for i in [2, 3] {
                tx.vectors_insert_net8(
                    "legacy",
                    Some(&mut [(i, point(i as usize))]),
                    Some(&codec(0, 6, 1)),
                )?;
            }
            let mut loader = codec(0, 6, 1);
            loader.turbo_quant = None;
            loader.get_item = Some(Rc::new(|_| Ok(Some(point(1)))));
            tx.vectors_insert_net8("local", Some(&mut [(1, point(1))]), Some(&loader))?;
            let double = Params::<f64> {
                quantity_of_logical_processors_to_compute: 1,
                get_item: Some(Rc::new(|_| Ok(Some(vec![0., 1.])))),
                ..Default::default()
            };
            tx.vectors_insert_net8("double", Some(&mut [(1, vec![0., 1.])]), Some(&double))?;
            tx.commit()?;
        }
        "source-read" => {
            sparse()?;
            read("reopened")?;
            let mut tx = db.get_transaction()?;
            let f = tx
                .vectors_get_all_net8::<f32>("local", None, true)?
                .next()
                .unwrap()?
                .1;
            let d = tx
                .vectors_get_all_net8::<f64>("double", None, true)?
                .next()
                .unwrap()?
                .1;
            println!(
                "external {} {} {} {}",
                one(f),
                two(d),
                stored(&tx, "local")?,
                stored(&tx, "double")?
            );
        }
        _ => panic!("invalid source action {action}"),
    }
    Ok(())
}
