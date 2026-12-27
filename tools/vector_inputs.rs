use super::{Bits, DBreezeEngine, Params, Quant, Result, Transaction, entries, hex, show_point};
use dbreeze::utils::FieldError;

pub(super) fn run(db: &DBreezeEngine, action: &str) -> Result<()> {
    for workers in [1, 3] {
        for mode in 0..=2 {
            inputs(
                db,
                action,
                &format!("inputF{mode}w{workers}"),
                workers,
                mode,
                f32::MAX,
            )?;
        }
        inputs(
            db,
            action,
            &format!("inputDw{workers}"),
            workers,
            0,
            f64::MAX,
        )?;
    }
    Ok(())
}

fn inputs<T: Bits>(
    db: &DBreezeEngine,
    action: &str,
    name: &str,
    workers: i32,
    mode: i32,
    max: T,
) -> Result<()> {
    let mut tx = db.get_transaction()?;
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: workers,
        bucket_size: 32,
        ..Default::default()
    };
    p.turbo_quant.as_ref().unwrap().set(Quant {
        mode,
        bit_width: 6,
        random_seed: -14,
    });
    let id = u32::MAX as i64;
    let point = |x, y| vec![T::from_f64(x as f64), T::from_f64(y as f64)];
    let extreme = || vec![max, T::from_f64(-max.as_f64())];
    let add = |t: &mut Transaction<'_>, mut items: Vec<(i64, Vec<T>)>| -> Result<()> {
        let before: Vec<_> = items.iter().map(|(_, v)| show_point(v)).collect();
        t.vectors_insert_net8(name, Some(&mut items), Some(&p))?;
        for ((_, v), expected) in items.iter().zip(before) {
            assert_eq!(show_point(v), expected);
        }
        Ok(())
    };
    let hits = |t: &mut Transaction<'_>, mut q: Option<Vec<T>>, k, live| -> Result<String> {
        let before = q.as_deref().map(show_point);
        let rows =
            t.vectors_search_similar_nullable_net8(name, q.as_deref_mut(), k, Some(&p), live);
        assert_eq!(q.as_deref().map(show_point), before);
        Ok(match rows {
            Ok(rows) => rows
                .into_iter()
                .map(|(i, d)| format!("{i}/{}", d.bits()))
                .collect::<Vec<_>>()
                .join(","),
            Err(e) => FieldError::from_io(&e)
                .ok_or(e)?
                .exception_name()
                .to_owned(),
        })
    };
    let report = |t: &mut Transaction<'_>, step: &str| -> Result<()> {
        let live = t.vectors_count_net8(name, Some(&p), false)?;
        let deleted = t.vectors_count_net8(name, Some(&p), true)?;
        let data = entries(t.vectors_get_all_net8(name, Some(&p), false)?)?;
        let found = hits(t, Some(point(3, 4)), 10, true)?;
        let all = hits(t, Some(point(3, 4)), 10, false)?;
        let first = hits(t, Some(point(3, 4)), 1, true)?;
        println!("{name} {step} {live}/{deleted} [{data}] [{found}] [{all}] [{first}]");
        Ok(())
    };
    let graph = |t: &Transaction<'_>| -> Result<()> {
        let mut raw = Vec::new();
        let stats = t.verify_vector_table(name)?;
        assert_eq!(
            (stats.ids_with_multiple_payloads, stats.ids_without_payload),
            (0, 0)
        );
        let physical = workers == 1 || action == "input-physical";
        for row in t.select_forward::<Vec<u8>, Vec<u8>>(name)? {
            let r = row?;
            if !physical && r.key[0] == 4 {
                raw.push(hex(&r.key));
            } else if r.key[0] != 5 && (physical || r.key[0] >= 4) {
                raw.push(format!(
                    "{}/{}",
                    hex(&r.key),
                    hex(r.value_bytes()?.unwrap())
                ));
            }
        }
        println!("{name} graph {} {}", stats.nodes, raw.join(","));
        Ok(())
    };
    match action {
        "input-physical" => graph(&tx)?,
        "input-seed" => {
            add(
                &mut tx,
                vec![
                    (id, point(5, 6)),
                    (i64::MIN, point(3, 1)),
                    (id, point(3, 4)),
                    (i64::MAX, point(-3, 4)),
                    (i64::MIN, point(4, -3)),
                ],
            )?;
            tx.commit()?;
            tx.commit()?;
            report(&mut tx, "seed")?;
            graph(&tx)?;
        }
        "input-edit" => {
            report(&mut tx, "initial")?;
            tx.vectors_remove_net8(name, Some(&[id]), Some(&p))?;
            report(&mut tx, "deleted")?;
            tx.rollback();
            report(&mut tx, "restored")?;
            add(&mut tx, vec![(id, point(4, 3)), (0, point(0, -2))])?;
            report(&mut tx, "draft")?;
            tx.rollback();
            report(&mut tx, "retry")?;
            let mut failures = Vec::new();
            let one = T::from_f64(1.);
            let mut batch: Vec<_> = (1..=1000).map(|i| (i, Some(point(3, 4)))).collect();
            for bad in [
                None,
                Some(vec![]),
                Some(vec![one]),
                Some(vec![one; 3]),
                Some(vec![T::from_f64(f64::NAN), one]),
                Some(vec![T::from_f64(f64::INFINITY), one]),
            ] {
                batch.push((id, bad.clone()));
                batch.push((id, Some(point(4, 3))));
                let before = entries(batch.iter().cloned().map(Ok))?;
                let e = tx
                    .vectors_insert_nullable_net8(name, Some(&mut batch), Some(&p))
                    .unwrap_err();
                failures.push(
                    FieldError::from_io(&e)
                        .ok_or(e)?
                        .exception_name()
                        .to_owned(),
                );
                assert_eq!(before, entries(batch.iter().cloned().map(Ok))?);
                batch.truncate(1000);
                failures.push(hits(&mut tx, bad, 2, true)?);
            }
            let e = add(&mut tx, vec![(id, vec![one])]).unwrap_err();
            failures.push(
                FieldError::from_io(&e)
                    .ok_or(e)?
                    .exception_name()
                    .to_owned(),
            );
            println!("{name} invalid {}", failures.join(","));
            report(&mut tx, "valid")?;
            add(&mut tx, vec![(id, point(1, 2)), (id, point(-4, -3))])?;
            add(&mut tx, vec![(0, extreme())])?;
            tx.commit()?;
            tx.commit()?;
            report(&mut tx, "updated")?;
            graph(&tx)?;
            tx.vectors_remove_net8(name, Some(&[0, i64::MAX]), Some(&p))?;
            add(&mut tx, vec![(i64::MIN, point(-1, 4))])?;
            tx.commit()?;
            add(&mut tx, vec![(13, point(1, 0))])?;
            tx.commit()?;
            tx.commit()?;
            report(&mut tx, "rewired")?;
            graph(&tx)?;
        }
        "input-read" => {
            report(&mut tx, "reopened")?;
            graph(&tx)?;
            println!(
                "{name} overflow {}",
                hits(&mut tx, Some(extreme()), 4, true)?
            );
        }
        _ => unreachable!(),
    }
    Ok(())
}
