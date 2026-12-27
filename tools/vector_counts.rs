use super::{Bits, DBreezeEngine, Params, Result, Transaction, lifetimes, scan_store};
use dbreeze::{data_types::to_index, utils::FieldError};

pub(super) fn run(action: &str, path: &str) -> Result<()> {
    let db = scan_store::open(path)?;
    if action.starts_with("draft-clear-") {
        return super::vector_drafts::clear(&db, action);
    }
    if action.starts_with("transfer-") {
        return super::vector_drafts::transfer(&db, action);
    }
    if action == "drafts" {
        return super::vector_drafts::run(&db);
    }
    if action == "settings" {
        return super::vector_sources::settings(&db);
    }
    if action.starts_with("input-") {
        return super::vector_inputs::run(&db, action);
    }
    if action.starts_with("source-") {
        return super::vector_sources::sources(&db, action);
    }
    for size in [1, 2, 32] {
        if action == "life" {
            lifetimes::<f32, f64>(&db, "shared", "f", size)?;
            lifetimes::<f64, f32>(&db, "shared", "d", size)?;
            continue;
        }
        shared::<f32, f64>(&db, action, &format!("f{size}"), size)?;
        shared::<f64, f32>(&db, action, &format!("d{size}"), size)?;
    }
    Ok(())
}

fn shared<T: Bits, U: Bits>(db: &DBreezeEngine, action: &str, name: &str, size: i32) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: size,
        ..Default::default()
    };
    let other = Params::<U> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: size,
        ..Default::default()
    };
    let mut t = db.get_transaction()?;
    let add = |t: &mut Transaction<'_>, id| {
        t.vectors_insert_net8(
            name,
            Some(&mut [(id, vec![T::from_f64(1.), T::from_f64(id as f64)])]),
            Some(&p),
        )
    };
    let report = |t: &mut Transaction<'_>, step: &str| -> Result<()> {
        let n = t.vectors_count_net8(name, Some(&p), false)?;
        let d = t.vectors_count_net8(name, Some(&p), true)?;
        assert_eq!(n, t.vectors_count_net8(name, Some(&other), false)?);
        assert_eq!(d, t.vectors_count_net8(name, Some(&other), true)?);
        let ids = t
            .vectors_get_all_net8(name, Some(&p), true)?
            .map(|r| r.map(|(id, _)| id.to_string()))
            .collect::<Result<Vec<_>>>()?;
        let stats = t.verify_vector_table(name)?;
        assert_eq!(n, ids.len() as i64);
        assert_eq!(stats.nodes, (n + d) as u64);
        assert_eq!(stats.deleted, d as u64);
        assert_eq!(stats.ids, if stats.nodes == 4 { 4 } else { 5 });
        println!("shared {name} {step} {n}/{d} {}", ids.join(","));
        Ok(())
    };
    match action {
        "seed" => {
            for id in 1..=4 {
                add(&mut t, id)?;
            }
            t.commit()?;
            report(&mut t, "seed")?;
        }
        "edit" => {
            t.vectors_count_net8(name, Some(&other), false)?;
            report(&mut t, "before")?;
            for i in 0..2 {
                t.vectors_remove_net8(name, Some(&[1, 1]), Some(&p))?;
                report(&mut t, "first")?;
                t.vectors_remove_net8(name, Some(&[3, 3]), Some(&other))?;
                report(&mut t, "second")?;
                if i == 0 {
                    t.rollback_net8()?;
                    t.rollback_net8()?;
                    report(&mut t, "rollback")?;
                } else {
                    t.commit()?;
                    t.commit()?;
                    report(&mut t, "commit")?;
                }
            }
            add(&mut t, 1)?;
            add(&mut t, 5)?;
            report(&mut t, "replaced")?;
            t.vectors_remove_net8(name, Some(&[5]), Some(&other))?;
            for i in 0..2 {
                let mut rejected = [(6, vec![U::from_f64(1.), U::from_f64(6.)])];
                let err = t
                    .vectors_insert_net8(name, Some(&mut rejected), Some(&other))
                    .unwrap_err();
                assert_eq!(
                    FieldError::from_io(&err),
                    Some(FieldError::InvalidOperation)
                );
                assert_eq!(rejected[0].1[1].bits(), U::from_f64(6.).bits());
                report(&mut t, &format!("rejected{i}"))?;
                t.commit()?;
            }
        }
        "read" => report(&mut t, "reopen")?,
        "invalid" => {
            t.synchronize_tables(&[name, "side"])?;
            let owner = t
                .select::<_, Vec<u8>>(name, to_index(4, &[&2_i64])?)?
                .value()?
                .unwrap();
            let address = |b: i32, i: i32| -> Result<Option<Vec<u8>>> {
                Ok(Some(to_index(2, &[&b, &i])?[1..].to_vec()))
            };
            for bad in [
                Some(owner.clone()),
                None,
                Some(owner[..7].to_vec()),
                Some([&owner[..], &[0]].concat()),
                address(-1, 0)?,
                address(99, 0)?,
                address(0, -1)?,
                address(0, 99)?,
            ] {
                let key = to_index(4, &[&6_i64])?;
                if let Some(bad) = bad {
                    t.insert(name, key, bad)?;
                } else {
                    t.insert_null(name, key)?;
                }
                t.insert("side", 1_i32, 1_i32)?;
                assert!(
                    t.vectors_get_by_external_id_net8(name, &[6], Some(&p), false)?
                        .collect::<Result<Vec<_>>>()
                        .is_err()
                );
                assert!(
                    t.vectors_get_all_net8(name, Some(&p), true)?
                        .collect::<Result<Vec<_>>>()
                        .is_err()
                );
                let e = t
                    .vectors_remove_net8(name, Some(&[1, 6, 2]), Some(&other))
                    .unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
                for e in [
                    t.commit().unwrap_err(),
                    t.vectors_count_net8(name, Some(&p), false).unwrap_err(),
                ] {
                    assert_eq!(FieldError::from_io(&e), Some(FieldError::InvalidOperation));
                }
                t.rollback_net8()?;
                assert!(!t.select::<_, i32>("side", 1_i32)?.exists());
                report(&mut t, "restored")?;
            }
            for bad in [owner, address(4 / size, 4 % size)?.unwrap()] {
                t.insert(name, to_index(4, &[&6_i64])?, bad)?;
                let error = add(&mut t, 6).unwrap_err();
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
                assert_eq!(
                    FieldError::from_io(&t.commit().unwrap_err()),
                    Some(FieldError::InvalidOperation)
                );
                t.rollback_net8()?;
                report(&mut t, "replacement-rollback")?;
            }
        }
        _ => panic!("unknown counts action {action}"),
    }
    Ok(())
}
