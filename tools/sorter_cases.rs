use dbreeze::{
    DBreezeEngine, RandomKeySorter, Result, Transaction,
    storage::StorageBuffer,
    utils::{BytesProcessing, FieldError},
};
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

fn hex(data: Option<&[u8]>) -> String {
    data.map_or_else(
        || "-".into(),
        |x| format!("x{}", BytesProcessing::to_hex(x)),
    )
}

fn errors(label: &str, mut s: RandomKeySorter<'_, '_>) -> Result<()> {
    println!(
        "limit {label} {}",
        s.automatic_flush_limit_quantity_per_table()
    );
    let observe = |op: &str, r: Result<()>| -> Result<()> {
        let name = match r {
            Ok(()) => "ok",
            Err(e) => {
                if let Some(field) = FieldError::from_io(&e) {
                    field.exception_name()
                } else {
                    return Err(e);
                }
            }
        };
        println!("invalid {label} {op} {name}");
        Ok(())
    };
    observe("insert", s.insert("t", 1, 2))?;
    observe("remove", s.remove("t", 1))?;
    observe("insert-null", s.insert("t", None::<String>, 1))?;
    observe("remove-null", s.remove("t", None::<String>))?;
    observe(
        "insert-table",
        s.insert_net8(None, 1, Some(&StorageBuffer::new(vec![1]))),
    )?;
    observe("remove-table", s.remove_net8(None, 1))?;
    observe("flush-null", s.flush_table_net8(None))?;
    observe("flush-table", s.flush_table_net8(Some("t")))?;
    observe("flush-all", s.flush(None))
}

fn state(tx: &Transaction<'_>, name: &str) -> Result<String> {
    let mut data = Vec::new();
    for x in tx.select_forward::<Vec<u8>, Vec<u8>>(name)? {
        let x = x?;
        data.push(format!("{}={}", hex(Some(&x.key)), hex(x.value_bytes()?)));
    }
    Ok(data.join(","))
}

fn batch(db: &DBreezeEngine, medium: &str, route: i32, limit: i32, mode: i32) -> Result<()> {
    let id = format!("{medium} {route} {limit} {mode}");
    let a = format!("a_{route}_{limit}_{mode}");
    let b = format!("b_{route}_{limit}_{mode}");
    {
        let mut tx = db.get_transaction()?;
        *tx.random_key_sorter()
            .automatic_flush_limit_quantity_per_table() = limit;
        let emit = |tx: &mut Transaction<'_>, stage: &str| -> Result<()> {
            let flag = |n: &str| -> Result<&'static str> {
                Ok(if db.scheme().if_user_table_exists(n)? {
                    "True"
                } else {
                    "False"
                })
            };
            let limit = *tx
                .random_key_sorter()
                .automatic_flush_limit_quantity_per_table();
            println!(
                "batch{route} {id} {stage} {limit} {} {} [{}] [{}]",
                flag(&a)?,
                flag(&b)?,
                state(tx, &a)?,
                state(tx, &b)?
            );
            Ok(())
        };
        let add = |tx: &mut Transaction<'_>, n: &str, k: &[u8], v: Option<&StorageBuffer>| {
            if route == 0 {
                tx.random_key_sorter().insert_net8(Some(n), k, v)
            } else {
                tx.insert_random_key_sorter_net8(Some(n), k, v)
            }
        };
        let remove = |tx: &mut Transaction<'_>, n: &str, k: &[u8]| {
            if route == 0 {
                tx.random_key_sorter().remove(n, k)
            } else {
                tx.remove_random_key_sorter(n, k)
            }
        };
        let mut key = [255, 7];
        let value = StorageBuffer::new(vec![10, 20, 30]);
        add(&mut tx, &b, &key, Some(&value))?;
        add(&mut tx, &a, &key, Some(&value))?;
        key[0] = 1;
        value.overwrite(0, &[11])?;
        add(&mut tx, &a, &key, Some(&StorageBuffer::new(vec![4])))?;
        add(&mut tx, &a, &[3], Some(&StorageBuffer::new(vec![5])))?;
        remove(&mut tx, &a, &[3])?;
        add(&mut tx, &a, &[9], Some(&StorageBuffer::new(vec![3])))?;
        add(&mut tx, &a, &[9], Some(&StorageBuffer::new(vec![])))?;
        add(&mut tx, &b, &[9], Some(&StorageBuffer::new(vec![2])))?;
        remove(&mut tx, &b, &[9])?;
        add(&mut tx, &b, &[9], None)?;
        emit(&mut tx, "queue")?;
        tx.synchronize_tables(&[&a, &b])?;
        tx.random_key_sorter().flush(Some("absent"))?;
        emit(&mut tx, "missing")?;
        if mode < 2 {
            tx.random_key_sorter().flush(Some(&a))?;
        }
        if mode == 2 {
            tx.random_key_sorter().flush(None)?;
        }
        emit(&mut tx, "first")?;
        value.overwrite(1, &[21])?;
        key[1] = 9;
        std::hint::black_box(key);
        emit(&mut tx, "change")?;
        add(&mut tx, &a, &[3], Some(&StorageBuffer::new(vec![22])))?;
        remove(&mut tx, &a, &[1, 7])?;
        remove(&mut tx, &b, &[3])?;
        if mode == 0 || mode == 2 {
            tx.flush(None)?;
        }
        value.overwrite(2, &[31])?;
        emit(&mut tx, "second")?;
        if mode == 1 || mode == 3 {
            tx.rollback()
        } else {
            tx.commit()?
        }
        emit(&mut tx, "finish")?;
        value.overwrite(0, &[44])?;
        emit(&mut tx, "late")?;
        add(&mut tx, &b, &[5], Some(&value))?;
        add(&mut tx, &a, &[5], Some(&value))?;
        tx.commit()?;
        emit(&mut tx, "again")?;
        remove(&mut tx, &a, &[5])?;
        add(&mut tx, &b, &[5], None)?;
        tx.random_key_sorter().flush(Some(&b))?;
        tx.rollback();
        emit(&mut tx, "rollback")?;
    }
    let mut t = db.get_transaction()?;
    let limit = *t
        .random_key_sorter()
        .automatic_flush_limit_quantity_per_table();
    println!(
        "repeat{route} {id} {limit} {} {} {} {}",
        t.count(&a)?,
        t.count(&b)?,
        hex(t.select::<_, Vec<u8>>(&a, [5u8])?.value_bytes()?),
        hex(t.select::<_, Vec<u8>>(&b, [5u8])?.value_bytes()?)
    );
    Ok(())
}

fn field_result(r: Result<()>) -> Result<&'static str> {
    match r {
        Ok(()) => Ok("ok"),
        Err(e) => {
            if let Some(field) = FieldError::from_io(&e) {
                Ok(field.exception_name())
            } else if dbreeze::exceptions::DBreezeException::from_io(&e).is_some_and(|x| {
                x.code == dbreeze::exceptions::DBreezeErrorCode::TransactionWrongThread
            }) {
                Ok("DBreezeException")
            } else {
                Err(e)
            }
        }
    }
}

fn changed_id(db: &DBreezeEngine, medium: &str) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.managed_thread_id_net8 = -1;
    let observe = |op: &str, r: Result<()>| -> Result<()> {
        println!("owner {medium} {op} {}", field_result(r)?);
        Ok(())
    };
    {
        let mut s = tx.random_key_sorter();
        observe("insert", s.insert("o", 1, 2))?;
        observe("remove", s.remove("o", 1))?;
        observe("insert-null", s.insert_net8(None, None::<String>, None))?;
        observe("remove-null", s.remove_net8(None, None::<String>))?;
        observe("flush", s.flush(None))?;
        observe("flush-null", s.flush_table_net8(None))?;
        observe("flush-absent", s.flush(Some("absent")))?;
    }
    observe("tx-insert", tx.insert_random_key_sorter("o", 1, 2))?;
    observe("tx-remove", tx.remove_random_key_sorter("o", 1))?;
    Ok(())
}

fn field(db: &DBreezeEngine, medium: &str, source: i32, finish: i32, flush: bool) -> Result<()> {
    let other = DBreezeEngine::memory()?;
    let mut donor = other.get_transaction()?;
    let label = format!("{medium} {source} {finish} {}", u8::from(flush));
    let name = format!("s{source}{finish}{}", u8::from(flush));
    let snapshot = |t: &Transaction<'_>| -> Result<String> {
        t.select_forward::<i32, i32>(&name)?
            .map(|x| {
                let x = x?;
                Ok(format!("{}={}", x.key, x.value()?.unwrap()))
            })
            .collect::<Result<Vec<_>>>()
            .map(|v| v.join(","))
    };
    let mut records = Vec::new();
    let mut show = |op: &str, result: &str| records.push((op.to_owned(), result.to_owned()));
    {
        let mut tx = db.get_transaction()?;
        tx.insert(&name, 1, 11)?;
        tx.insert_random_key_sorter(&name, 2, 22)?;
        donor.insert_random_key_sorter(&name, 3, 33)?;
        let mut assigned = tx.with_random_key_sorter_net8(None);
        let value = match source {
            0 => None,
            1 => Some(RandomKeySorter::detached()),
            _ => Some(donor.random_key_sorter()),
        };
        assert!(assigned.set_random_key_sorter(value).is_none());
        let original = *assigned
            .original_sorter()
            .automatic_flush_limit_quantity_per_table();
        let limit = assigned
            .random_key_sorter()
            .map(|sorter| {
                *sorter.automatic_flush_limit_quantity_per_table() = -7;
                sorter
                    .automatic_flush_limit_quantity_per_table()
                    .to_string()
            })
            .unwrap_or_default();
        show("limits", &format!("{original} {limit}"));
        show(
            "insert",
            field_result(assigned.insert_random_key_sorter(&name, 4, 44))?,
        );
        show(
            "remove",
            field_result(assigned.remove_random_key_sorter(&name, 3))?,
        );
        show(
            "direct",
            field_result(
                assigned
                    .random_key_sorter()
                    .ok_or_else(|| std::io::Error::from(FieldError::NullReference))
                    .and_then(|s| s.insert(&name, 5, 55)),
            )?,
        );
        if flush {
            show(
                "flush",
                field_result(
                    assigned
                        .random_key_sorter()
                        .ok_or_else(|| std::io::Error::from(FieldError::NullReference))
                        .and_then(|s| s.flush(Some(&name))),
                )?,
            );
        }
        if finish == 2 {
            show("dispose", field_result(assigned.dispose())?);
        } else {
            show(
                "finish",
                field_result(if finish == 0 {
                    assigned.commit()
                } else {
                    assigned.rollback_net8()
                })?,
            );
            show("local", &snapshot(assigned.transaction())?);
            let mut tx = assigned.restore();
            show("restore", field_result(tx.commit())?);
        }
    }
    let donor_limit = *donor
        .random_key_sorter()
        .automatic_flush_limit_quantity_per_table();
    show("donor", &snapshot(&donor)?);
    donor.commit()?;
    show("saved", &snapshot(&donor)?);
    let check = db.get_transaction()?;
    show("reopen", &snapshot(&check)?);
    records[0].1.push_str(&format!(" {donor_limit}"));
    for (op, result) in records {
        println!("field {label} {op} [{result}]");
    }
    Ok(())
}

fn main() -> Result<()> {
    errors("detached", RandomKeySorter::detached())?;
    let base = format!(
        ".artifacts/test/sorter-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (mode, path) in [
        ("m", "memory".to_owned()),
        ("d", base.clone()),
        ("r", format!("remote={base}/remote")),
    ] {
        let db = scan_store::open(&path)?;
        {
            let mut t = db.get_transaction()?;
            errors(mode, t.random_key_sorter())?;
        }
        changed_id(&db, mode)?;
        for source in 0..3 {
            for finish in 0..3 {
                for flush in [false, true] {
                    field(&db, mode, source, finish, flush)?;
                }
            }
        }
        for route in 0..2 {
            for limit in [-1, 0, 1, 1_000_000] {
                for i in 0..4 {
                    batch(&db, mode, route, limit, i)?;
                }
            }
        }
    }
    Ok(())
}
