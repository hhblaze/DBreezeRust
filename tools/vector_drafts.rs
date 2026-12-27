use super::{Bits, DBreezeEngine, Params, Quant, Result, Transaction, entries, hex};
use dbreeze::data_types::to_index;

pub(super) fn clear(db: &DBreezeEngine, action: &str) -> Result<()> {
    for recreate in [false, true] {
        clear_precision::<f32>(db, action, recreate, 1)?;
        clear_precision::<f64>(db, action, recreate, 0)?;
    }
    Ok(())
}

fn clear_precision<T: Bits>(
    db: &DBreezeEngine,
    action: &str,
    recreate: bool,
    single: u8,
) -> Result<()> {
    let params = || Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 32,
        ..Default::default()
    };
    let p = params();
    let f = Params::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 32,
        ..Default::default()
    };
    let d = Params::<f64> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 32,
        ..Default::default()
    };
    let point = || vec![T::from_f64(1.), T::from_f64(0.)];
    for step in [
        "pending",
        "searched",
        "committed",
        "fresh",
        "again",
        "rollback",
        "iterator",
    ] {
        let name = &format!("v{}{single}{step}", u8::from(recreate));
        let keep = &format!("keep{name}");
        let add = |tx: &mut Transaction<'_>, id| {
            tx.vectors_insert_net8(name, Some(&mut [(id, point())]), Some(&p))
        };
        let search = |tx: &mut Transaction<'_>| -> Result<Vec<i64>> {
            Ok(tx
                .vectors_search_similar_net8(name, &mut point(), 10, Some(&p), true)?
                .into_iter()
                .map(|r| r.0)
                .collect())
        };
        let mut tx = db.get_transaction()?;
        if action == "draft-clear-write" {
            if step == "fresh" {
                add(&mut tx, 1)?;
                tx.commit()?;
                drop(tx);
                tx = db.get_transaction()?;
            }
            tx.synchronize_tables(&[name, keep])?;
            if step != "fresh" {
                add(&mut tx, 1)?;
            }
            if matches!(step, "committed" | "rollback") {
                tx.commit()?;
            }
            if step == "rollback" {
                add(&mut tx, 2)?;
            }
            if step == "searched" {
                assert_eq!(search(&mut tx)?, [1]);
            }
            if step == "iterator" {
                // In Rust this iterator borrows the transaction exclusively.
                // End it at the last possible point before another mutation.
                assert_eq!(
                    tx.vectors_search_similar_iter_net8(name, &mut point(), 10, Some(&p), true)
                        .next()
                        .unwrap()?
                        .0,
                    1
                );
            }
            tx.vectors_insert_net8(keep, Some(&mut [(9, vec![0., 1.])]), Some(&f))?;
            tx.remove_all_keys_net8(Some(name), recreate)?;
            assert_eq!(tx.count(name)?, 0);
            if step == "again" {
                add(&mut tx, 3)?;
            }
            if step == "rollback" {
                tx.rollback();
            }
            tx.commit()?;
            tx.commit()?;
        } else {
            assert_eq!(action, "draft-clear-read");
        }
        let expected = match step {
            "again" => vec![3],
            "rollback" if !recreate => vec![1],
            _ => vec![],
        };
        let keys = tx
            .select_forward::<Vec<u8>, Vec<u8>>(name)?
            .map(|r| r.map(|row| hex(&row.key)))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(tx.count(name)? as usize, keys.len(), "{name}");
        assert_eq!(keys.is_empty(), expected.is_empty(), "{name}");
        assert_eq!(
            tx.vectors_count_net8(name, Some(&f), false)? as usize,
            expected.len(),
            "{name}"
        );
        assert_eq!(
            tx.vectors_count_net8(name, Some(&d), false)? as usize,
            expected.len(),
            "{name}"
        );
        assert_eq!(tx.vectors_count_net8(name, Some(&d), true)?, 0);
        let all = tx
            .vectors_get_all_net8(name, Some(&p), true)?
            .map(|row| row.map(|v| v.0))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(all, expected, "{name}");
        assert_eq!(search(&mut tx)?, expected, "{name}");
        tx.verify_vector_table(name)?;
        if step != "rollback" {
            let ids = tx.vectors_search_similar_net8(keep, &mut [0., 1.], 10, Some(&f), true)?;
            assert_eq!(ids.len(), 1);
            assert_eq!(ids[0].0, 9);
        }
        println!("{name} [{}] {expected:?}", keys.join(","));
    }
    Ok(())
}

pub(super) fn transfer(db: &DBreezeEngine, action: &str) -> Result<()> {
    for original in [true, false] {
        for incoming in [true, false] {
            for step in ["cold", "count", "search", "commit"] {
                for end in ["none", "commit", "rollback"] {
                    transfer_case(db, action, original, incoming, step, end)?;
                }
            }
        }
    }
    Ok(())
}

fn transfer_case(
    db: &DBreezeEngine,
    action: &str,
    original: bool,
    incoming: bool,
    step: &str,
    end: &str,
) -> Result<()> {
    let target = &*format!("v{}{}{step}{end}", u8::from(original), u8::from(incoming));
    let donor = &*format!("b{target}");
    let keep = &*format!("c{target}");
    let f = Params::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 32,
        ..Default::default()
    };
    let d = Params::<f64> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 32,
        ..Default::default()
    };
    let add = |t: &mut Transaction<'_>, name: &str, single: bool, id: i64| {
        if single {
            t.vectors_insert_net8(name, Some(&mut [(id, vec![1., id as f32])]), Some(&f))
        } else {
            t.vectors_insert_net8(name, Some(&mut [(id, vec![1., id as f64])]), Some(&d))
        }
    };
    let seed = |t: &mut Transaction<'_>| -> Result<()> {
        t.synchronize_tables(&[target, donor, keep])?;
        add(t, target, original, 11)?;
        add(t, donor, incoming, 22)?;
        if action != "transfer-init" || step != "commit" {
            add(t, donor, incoming, 23)?;
        }
        add(t, keep, true, 33)?;
        t.commit()
    };
    let check =
        |t: &mut Transaction<'_>, name: &str, single: bool, expected: &[i64]| -> Result<()> {
            if single {
                check_transfer::<f32>(t, name, &f, expected)?;
            } else {
                check_transfer::<f64>(t, name, &d, expected)?;
            }
            assert_eq!(
                t.vectors_count_net8(name, Some(&f), false)?,
                expected.len() as i64,
                "{name}"
            );
            assert_eq!(
                t.vectors_count_net8(name, Some(&d), false)?,
                expected.len() as i64,
                "{name}"
            );
            assert_eq!(t.vectors_count_net8(name, Some(&d), true)?, 0, "{name}");
            Ok(())
        };
    if action == "transfer-init" || (action == "transfer-write" && step != "commit") {
        seed(&mut db.get_transaction()?)?;
        if action == "transfer-init" {
            println!("{target}");
            return Ok(());
        }
    }
    let mut tx = db.get_transaction()?;
    if matches!(action, "transfer-write" | "transfer-change") {
        if step == "commit" && action == "transfer-write" {
            seed(&mut tx)?;
        } else {
            tx.synchronize_tables(&[target, donor, keep])?;
            if step == "commit" {
                add(&mut tx, donor, incoming, 23)?;
                tx.commit()?;
            }
        }
        if step == "count" {
            assert_eq!(tx.vectors_count_net8(target, Some(&d), false)?, 1);
            assert_eq!(tx.vectors_count_net8(donor, Some(&f), false)?, 2);
        }
        if step == "search" {
            check(&mut tx, target, original, &[11])?;
            check(&mut tx, donor, incoming, &[22, 23])?;
        }
        add(&mut tx, keep, true, 34)?;
        tx.restore_table_from_the_other_file_net8(Some(target), Some(donor), true)?;
        check(&mut tx, target, incoming, &[22, 23])?;
        check(&mut tx, donor, original, &[])?;
        check(&mut tx, keep, true, &[33, 34])?;
        if end != "none" {
            add(&mut tx, target, incoming, 44)?;
            add(&mut tx, donor, original, 55)?;
        }
        if end == "rollback" {
            tx.rollback();
        } else {
            tx.commit()?;
        }
    } else {
        assert_eq!(action, "transfer-read");
    }
    check(
        &mut tx,
        target,
        incoming,
        if end == "commit" {
            &[22, 23, 44]
        } else {
            &[22, 23]
        },
    )?;
    check(
        &mut tx,
        donor,
        original,
        if end == "commit" { &[55] } else { &[] },
    )?;
    check(
        &mut tx,
        keep,
        true,
        if end == "rollback" { &[33] } else { &[33, 34] },
    )?;
    for name in [target, donor, keep] {
        tx.verify_vector_table(name)?;
    }
    println!(
        "{target} [{}] [{}] [{}]",
        super::raw_rows(&tx, target)?,
        super::raw_rows(&tx, donor)?,
        super::raw_rows(&tx, keep)?
    );
    Ok(())
}

fn check_transfer<T: Bits>(
    tx: &mut Transaction<'_>,
    name: &str,
    params: &Params<T>,
    expected: &[i64],
) -> Result<()> {
    let mut all = tx
        .vectors_get_all_net8(name, Some(params), true)?
        .map(|row| row.map(|r| r.0))
        .collect::<Result<Vec<_>>>()?;
    let mut hits = tx
        .vectors_search_similar_net8(
            name,
            &mut [T::from_f64(1.), T::from_f64(0.)],
            10,
            Some(params),
            true,
        )?
        .into_iter()
        .map(|r| r.0)
        .collect::<Vec<_>>();
    all.sort_unstable();
    hits.sort_unstable();
    assert_eq!(all, expected, "enumeration {name}");
    assert_eq!(hits, expected, "search {name}");
    Ok(())
}

pub(super) fn run(db: &DBreezeEngine) -> Result<()> {
    for size in [1, 32] {
        for mode in 0..=2 {
            drafts::<f32>(db, &format!("draftF{mode}b{size}"), mode, size)?;
        }
        drafts::<f64>(db, &format!("draftDb{size}"), 0, size)?;
    }
    Ok(())
}

fn drafts<T: Bits>(db: &DBreezeEngine, name: &str, mode: i32, size: i32) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: size,
        ..Default::default()
    };
    p.turbo_quant.as_ref().unwrap().set(Quant {
        mode,
        bit_width: 6,
        random_seed: -14,
    });
    let point = |x, y| vec![T::from_f64(x as f64), T::from_f64(y as f64)];
    let state = |tx: &mut Transaction<'_>, step: &str| -> Result<()> {
        let n = tx.vectors_count_net8(name, Some(&p), false)?;
        let d = tx.vectors_count_net8(name, Some(&p), true)?;
        let all = entries(tx.vectors_get_all_net8(name, Some(&p), false)?)?;
        let selected =
            entries(tx.vectors_get_by_external_id_net8(name, &[1, 2, 3, 4], Some(&p), true)?)?;
        let mut rows = Vec::new();
        for row in tx.select_forward::<Vec<u8>, Vec<u8>>(name)? {
            let r = row?;
            let mut item = hex(&r.key);
            if r.key[0] != 5 {
                item.push('/');
                item.push_str(&hex(r.value_bytes()?.unwrap()));
            }
            rows.push(item);
        }
        let first = tx
            .select::<_, Vec<u8>>(name, to_index(2, &[&0i32, &0i32])?)?
            .exists();
        let header = tx
            .select::<_, Vec<u8>>(name, to_index(3, &[&0i32])?)?
            .exists();
        println!(
            "{name} {step} {n}/{d} [{all}] [{selected}] {} {}{} {}",
            tx.count(name)?,
            u8::from(first),
            u8::from(header),
            rows.join(",")
        );
        Ok(())
    };
    let mut tx = db.get_transaction()?;
    let add = |t: &mut Transaction<'_>, id, x, y| {
        t.vectors_insert_net8(name, Some(&mut [(id, point(x, y))]), Some(&p))
    };
    tx.vectors_insert_net8(
        name,
        Some(&mut [(1, point(1, 0)), (2, point(0, 1))]),
        Some(&p),
    )?;
    state(&mut tx, "insert")?;
    tx.flush(None)?;
    state(&mut tx, "sorter")?;
    add(&mut tx, 1, -1, 0)?;
    state(&mut tx, "replace")?;
    assert!(
        tx.vectors_search_similar_net8(name, &mut [], 10, Some(&p), true)
            .is_err()
    );
    state(&mut tx, "empty")?;
    drop(tx.vectors_search_similar_iter_net8(name, &mut point(1, 0), 10, Some(&p), true));
    state(&mut tx, "created")?;
    for (take, step) in [(1, "first"), (2, "last")] {
        assert_eq!(
            tx.vectors_search_similar_iter_net8(name, &mut point(1, 0), 10, Some(&p), true)
                .take(take)
                .collect::<Result<Vec<_>>>()?
                .len(),
            take
        );
        state(&mut tx, step)?;
    }
    add(&mut tx, 1, 2, 1)?;
    state(&mut tx, "before-error")?;
    assert!(
        tx.vectors_search_similar_net8(name, &mut [T::from_f64(1.)], 10, Some(&p), true)
            .is_err()
    );
    state(&mut tx, "failed")?;
    add(&mut tx, 1, -1, 0)?;
    state(&mut tx, "before-full")?;
    assert_eq!(
        tx.vectors_search_similar_net8(name, &mut point(1, 0), 10, Some(&p), true)?
            .len(),
        2
    );
    state(&mut tx, "exhausted")?;
    add(&mut tx, 3, 3, 4)?;
    state(&mut tx, "append")?;
    tx.vectors_remove_net8(name, Some(&[]), Some(&p))?;
    state(&mut tx, "empty-remove")?;
    add(&mut tx, 4, 4, 3)?;
    tx.vectors_remove_net8(name, Some(&[2]), Some(&p))?;
    state(&mut tx, "remove")?;
    tx.commit()?;
    state(&mut tx, "commit")?;
    add(&mut tx, 3, -3, 4)?;
    state(&mut tx, "again")?;
    tx.rollback();
    state(&mut tx, "rollback")?;
    add(&mut tx, 4, -4, 3)?;
    state(&mut tx, "retry")?;
    tx.commit()?;
    state(&mut tx, "committed")
}
