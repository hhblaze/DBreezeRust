use dbreeze::{
    DBreezeEngine, NestedRead, NestedTable, Result, data_types::DbObject,
    exceptions::DBreezeException, utils::FieldError,
};
use std::time::{SystemTime, UNIX_EPOCH};
#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

// Only opt into the old slot arithmetic on an isolated historical database.
fn historical() -> bool {
    std::env::args().nth(1).as_deref() == Some("--history")
}

fn read_slot(slot: u32) -> u32 {
    if historical() { slot % (1 << 26) } else { slot }
}

fn open_parent<'a>(
    tx: &'a mut dbreeze::Transaction<'_>,
    table: &str,
    key: impl dbreeze::Key,
    slot: u32,
) -> Result<NestedTable<'a>> {
    if historical() {
        tx.insert_table_replay_net8(table, key, slot)
    } else {
        tx.insert_table_net8(table, key, slot)
    }
}

fn open_child<'a>(
    parent: &'a mut NestedTable<'_>,
    key: impl dbreeze::Key,
    slot: u32,
) -> Result<NestedTable<'a>> {
    if historical() {
        parent.get_table_replay_net8(key, slot)
    } else {
        parent.get_table_net8(key, slot)
    }
}

fn describe(view: Result<NestedRead<'_>>) -> Result<String> {
    match view {
        Ok(mut t) => {
            let before = t.values_lazy_loading_is_on;
            t.values_lazy_loading_is_on = !before;
            let info = format!(
                "{}{}:{}",
                u8::from(before),
                u8::from(t.values_lazy_loading_is_on),
                t.count()
            );
            t.close_table()?;
            Ok(info)
        }
        Err(e) if DBreezeException::from_io(&e).is_some() => Ok("DBreezeException".to_owned()),
        Err(e) => {
            if let Some(tag) = FieldError::from_io(&e) {
                Ok(tag.exception_name().into())
            } else {
                Err(e)
            }
        }
    }
}
fn object() -> DbObject {
    Box::new(())
}
fn slots(db: &DBreezeEngine, m: &str) -> Result<()> {
    let table = "slots";
    for lazy in [false, true] {
        let mut tx = db.get_transaction()?;
        tx.values_lazy_loading_is_on = lazy;
        let l = u8::from(lazy);
        for (k, key) in [None, Some(""), Some("p")].into_iter().enumerate() {
            println!(
                "absent {m} {l} {k} {}",
                describe(tx.select_table_net8("missing", key, 0))?
            );
        }
        println!(
            "absent {m} {l} 3 {}",
            describe(tx.select_table_net8("missing", object(), 0))?
        );
    }
    for lazy in [false, true] {
        let mut tx = db.get_transaction()?;
        tx.values_lazy_loading_is_on = lazy;
        let mut top = tx.insert_table_net8(table, "p", 0)?;
        let a = u8::from(top.values_lazy_loading_is_on);
        let mut second = top.get_table_net8("q", 1)?;
        let b = u8::from(second.values_lazy_loading_is_on);
        let mut third = second.get_table_net8("r", 2)?;
        let c = u8::from(third.values_lazy_loading_is_on);
        third.insert(1, 111)?;
        let cnt = third.count();
        third.close_table();
        let sub = second.count();
        second.close_table();
        println!(
            "open {m} {} {a}{b}{c} {} {sub} {cnt}",
            u8::from(lazy),
            top.count()
        );
        top.close_table();
        tx.commit()?;
    }
    for lazy in [false, true] {
        for active in [false, true] {
            let mut tx = db.get_transaction()?;
            tx.values_lazy_loading_is_on = lazy;
            if active {
                tx.insert(table, "active", 1)?;
            }
            let l = u8::from(lazy);
            let w = u8::from(active);
            for (k, slot) in [0, 1, 2, 7, 0x4000000, 0x4000001, 0x4000002, u32::MAX]
                .into_iter()
                .enumerate()
            {
                let slot = read_slot(slot);
                let first = tx.select_table_net8(table, "p", slot)?;
                let child = first.get_table_net8("q", 1)?;
                let a = describe(tx.select_table_net8(table, "p", slot))?;
                let b = describe(tx.select::<_, Vec<u8>>(table, [b'p'])?.get_table_net8(slot))?;
                let c = describe(first.get_table_net8("q", slot))?;
                let d = describe(child.get_table_net8("r", slot))?;
                let e = describe(first.get_table_net8("absent", slot))?;
                let f = describe(tx.select_table_net8(table, "absent", slot))?;
                println!("slot {m} {l} {w} {k} {a} {b} {c} {d} {e} {f}");
            }
            let row = tx.select_table_net8(table, "p", 0)?;
            let empty = tx.select_table_net8(table, "none", 0)?;
            let inputs = [
                tx.select_table_net8(table, None::<String>, 0),
                tx.select_table_net8(table, object(), 0),
                row.get_table_net8(None::<String>, 0),
                row.get_table_net8(object(), 0),
                empty.get_table_net8(None::<String>, 0),
                empty.get_table_net8(object(), 0),
            ];
            for (i, input) in inputs.into_iter().enumerate() {
                println!("invalid {m} {l} {w} {i} {}", describe(input)?);
            }
            tx.rollback();
        }
    }
    Ok(())
}
fn depth(db: &DBreezeEngine, m: &str) -> Result<()> {
    let table = "levels";
    for variant in 0..4 {
        let mut tx = db.get_transaction()?;
        tx.values_lazy_loading_is_on = variant & 1 != 0;
        let l = u8::from(tx.values_lazy_loading_is_on);
        let a = if variant & 2 != 0 { 0x4000000 } else { 0 };
        if !historical() && a != 0 {
            let first = describe_write(tx.insert_table_net8(table, "p", a))?;
            let mut p0 = tx.insert_table_net8(table, "p", 0)?;
            let middle = describe_write(p0.get_table_net8("q", a + 1))?;
            let mut q1 = p0.get_table_net8("q", 1)?;
            let last = describe_write(q1.get_table_net8("r", a + 2))?;
            let r2 = q1.get_table_net8("r", 2)?;
            let count = r2.count();
            r2.close_table();
            let children = q1.count();
            q1.close_table();
            println!(
                "add {m} {variant} {first} {middle} {last} {}/{children}/{count}",
                p0.count()
            );
            p0.close_table();
            tx.commit()?;
            continue;
        }
        let mut outer = open_parent(&mut tx, table, "p", a)?;
        let x = u8::from(outer.values_lazy_loading_is_on);
        let mut q = open_child(&mut outer, "q", a + 1)?;
        let y = u8::from(q.values_lazy_loading_is_on);
        let mut r = open_child(&mut q, "r", a + 2)?;
        let z = u8::from(r.values_lazy_loading_is_on);
        r.insert(variant, variant + 1)?;
        let n = r.count();
        r.close_table();
        let k = q.count();
        q.close_table();
        println!("add {m} {variant} {l}{x}{y}{z} {}/{k}/{n}", outer.count());
        outer.close_table();
        tx.commit()?;
    }
    for lazy in [false, true] {
        for active in [false, true] {
            let mut tx = db.get_transaction()?;
            tx.values_lazy_loading_is_on = lazy;
            if active {
                tx.insert(table, "active", 1)?;
            }
            let outer = tx.select_table_net8(table, "p", 0)?;
            let second = outer.get_table_net8("q", 1)?;
            for (i, slot) in [0, 1, 2, 7, 0x4000000, 0x4000001, 0x4000002, u32::MAX]
                .into_iter()
                .enumerate()
            {
                let slot = read_slot(slot);
                let q = describe(outer.get_table_net8("q", slot))?;
                let r = describe(second.get_table_net8("r", slot))?;
                let s = describe(outer.select_row::<_, Vec<u8>>("q")?.get_table_net8(slot))?;
                let t = describe(second.select_row::<_, Vec<u8>>("r")?.get_table_net8(slot))?;
                println!(
                    "depth {m} {} {} {i} {q} {r} {s} {t}",
                    u8::from(lazy),
                    u8::from(active)
                );
            }
            tx.rollback();
        }
    }
    for child in [false, true] {
        for lazy in [false, true] {
            for kind in 0..4 {
                let mut tx = db.get_transaction()?;
                tx.values_lazy_loading_is_on = lazy;
                let name = format!("input-{child}-{lazy}-{kind}");
                let value = if child {
                    let mut parent = tx.insert_table_net8(&name, 0, 0)?;
                    describe_write(match kind {
                        0 => open_child(&mut parent, None::<String>, 0),
                        1 => parent.get_table_net8(object(), 0),
                        2 => parent.get_table_net8("", 0),
                        _ => open_child(&mut parent, "Z", 0x4000000),
                    })?
                } else {
                    describe_write(match kind {
                        0 => open_parent(&mut tx, &name, None::<String>, 0),
                        1 => tx.insert_table_net8(&name, object(), 0),
                        2 => tx.insert_table_net8(&name, "", 0),
                        _ => open_parent(&mut tx, &name, "Z", 0x4000000),
                    })?
                };
                println!(
                    "writekey {m} {} {} {kind} {value}",
                    u8::from(child),
                    u8::from(lazy)
                );
                tx.rollback();
            }
        }
    }
    Ok(())
}
fn describe_write(result: Result<NestedTable<'_>>) -> Result<String> {
    match result {
        Ok(mut t) => {
            let before = t.values_lazy_loading_is_on;
            t.values_lazy_loading_is_on = !before;
            let info = format!(
                "{}{}:{}",
                u8::from(before),
                u8::from(t.values_lazy_loading_is_on),
                t.count()
            );
            t.close_table();
            Ok(info)
        }
        Err(e) => describe(Err(e)),
    }
}
fn failure(db: &DBreezeEngine, m: &str) -> Result<()> {
    for op in 0..4 {
        for child in [false, true] {
            let table = format!("fail-{op}-{child}");
            let label = format!("{m} {op} {}", u8::from(child));
            {
                let mut tx = db.get_transaction()?;
                tx.insert(&table, "x", 3)?;
                let mut sub = tx.insert_table_net8(&table, "p", 0)?;
                sub.insert(1, 111)?;
                sub.close_table();
                tx.commit()?;
            }
            {
                let mut tx = db.get_transaction()?;
                tx.insert(&table, "x", 5)?;
                let mut sub = tx.insert_table_net8(&table, "p", 0)?;
                sub.insert(2, 222)?;
                let result = if child {
                    let result = describe_write(match op {
                        0 => open_child(&mut sub, None::<String>, 0),
                        1 => sub.get_table_net8(object(), 0),
                        2 => sub.get_table_net8("", 0),
                        _ => sub.get_table_net8(3, 0),
                    })?;
                    sub.close_table();
                    result
                } else {
                    sub.close_table();
                    describe_write(match op {
                        0 => open_parent(&mut tx, &table, None::<String>, 0),
                        1 => tx.insert_table_net8(&table, object(), 0),
                        2 => tx.insert_table_net8(&table, "", 0),
                        _ => tx.insert_table_net8(&table, "z", 0),
                    })?
                };
                println!(
                    "fail {label} {result} {} {}",
                    tx.select::<_, i32>(&table, "x")?.value()?.unwrap(),
                    tx.select_table_net8(&table, "p", 0)?.count()
                );
                tx.commit()?;
            }
            let tx = db.get_transaction()?;
            let sub = tx.select_table_net8(&table, "p", 0)?;
            println!(
                "stored {label} {} {}",
                tx.select::<_, i32>(&table, "x")?.value()?.unwrap(),
                sub.count()
            );
        }
    }
    Ok(())
}
fn scope(db: &DBreezeEngine, m: &str) -> Result<()> {
    for op in 0..4 {
        for child in [false, true] {
            let table = format!("scope-{op}-{child}");
            let label = format!("{m} {op} {}", u8::from(child));
            {
                let mut tx = db.get_transaction()?;
                tx.insert(&table, "x", 3)?;
                let mut sub = tx.insert_table_net8(&table, "p", 0)?;
                sub.insert(1, 111)?;
                sub.insert(3, 333)?;
                sub.close_table();
                tx.insert_table_net8(&table, "p", 1)?.insert(5, 555)?;
                tx.commit()?;
            }
            let check = |tx: &dbreeze::Transaction<'_>| -> Result<String> {
                let sub = tx.select_table_net8(&table, "p", 0)?;
                let peer = tx.select_table_net8(&table, "p", 1)?;
                let value = |k| sub.select::<i32>(k).map(Option::unwrap_or_default);
                Ok(format!(
                    "{} {} {} {} {} {}",
                    tx.select::<_, i32>(&table, "x")?.value()?.unwrap(),
                    sub.count(),
                    value(1)?,
                    value(2)?,
                    value(3)?,
                    peer.select::<i32>(5)?.unwrap()
                ))
            };
            {
                let mut tx = db.get_transaction()?;
                tx.insert(&table, "x", 5)?;
                tx.insert_table_net8(&table, "p", 1)?.insert(5, 556)?;
                let mut sub = tx.insert_table_net8(&table, "p", 0)?;
                if op == 3 {
                    sub.technical_set_table_overwrite_is_not_allowed();
                }
                sub.insert(1, 112)?;
                if op > 0 {
                    sub.insert(2, 222)?;
                }
                if op > 1 {
                    sub.remove_key(3)?;
                }
                let err = if child {
                    let err = describe_write(open_child(&mut sub, None::<String>, 0))?;
                    drop(sub);
                    err
                } else {
                    drop(sub);
                    describe_write(open_parent(&mut tx, &table, None::<String>, 0))?
                };
                println!("scope {label} {err} {}", check(&tx)?);
                tx.commit()?;
            }
            let tx = db.get_transaction()?;
            println!("result {label} {}", check(&tx)?);
        }
    }
    Ok(())
}
fn handles(db: &DBreezeEngine, m: &str) -> Result<()> {
    let table = "leases";
    let mut next = 0;
    for route in 0..3 {
        for flag in 0..2 {
            for close in 0..5 {
                for finish in 0..4 {
                    next += 1;
                    let id = next;
                    let p = {
                        let mut tx = db.get_transaction()?;
                        let mut top = tx.insert_table_net8(table, id, 0)?;
                        let p = if route == 2 {
                            let mut t = top.get_table_net8(1, 1)?;
                            let p = t.insert_or_skip(1, 12, false)?.pointer;
                            t.close_table();
                            p
                        } else {
                            top.insert_or_skip(1, 12, false)?.pointer
                        };
                        top.close_table();
                        tx.commit()?;
                        p
                    };
                    let mut read = {
                        let tx = db.get_transaction()?;
                        let r = match route {
                            0 => tx.select_table_net8(table, id, 0)?,
                            1 => tx.select::<_, Vec<u8>>(table, id)?.get_table_net8(0)?,
                            _ => tx.select_table_net8(table, id, 0)?.get_table_net8(1, 1)?,
                        };
                        if flag == 0 {
                            let error = r
                                .technical_set_table_overwrite_is_not_allowed()
                                .unwrap_err();
                            assert_eq!(
                                DBreezeException::from_io(&error).unwrap().code,
                                dbreeze::exceptions::DBreezeErrorCode::ReadOnlyNestedTable
                            );
                        }
                        match close {
                            1 => {
                                r.close_table()?;
                                None
                            }
                            2 => {
                                drop(r.into_handle()?);
                                None
                            }
                            _ => r.into_handle()?,
                        }
                    };
                    let (first, writer) = {
                        let mut tx = db.get_transaction()?;
                        let mut top = tx.insert_table_net8(table, id, 0)?;
                        let mut change = |mut t: NestedTable<'_>| -> Result<_> {
                            if flag == 1 {
                                t.technical_set_table_overwrite_is_not_allowed();
                            }
                            if close == 3 {
                                drop(read.take());
                            }
                            let q = t.insert_or_skip(1, 13, false)?.pointer;
                            let handle = if finish < 2 {
                                t.close_table();
                                None
                            } else {
                                Some(t.into_handle())
                            };
                            Ok((u8::from(p == q), handle))
                        };
                        let pair = if route == 2 {
                            let result = change(top.get_table_net8(1, 1)?)?;
                            drop(top);
                            result
                        } else {
                            change(top)?
                        };
                        if finish % 2 == 0 {
                            tx.commit()?;
                        } else {
                            tx.rollback();
                        }
                        pair
                    };
                    if close == 4 {
                        drop(read.take());
                    }
                    let mut tx = db.get_transaction()?;
                    let mut top = tx.insert_table_net8(table, id, 0)?;
                    let check = |t: &mut NestedTable<'_>| -> Result<()> {
                        let row = t.select_row::<_, i32>(1)?;
                        let value = row.value()?.unwrap();
                        let addr = row.link_to_value().unwrap();
                        let last = t.insert_or_skip(1, 14, false)?.pointer;
                        println!(
                            "lease {m} {route} {flag} {close} {finish} {first} {value} {}",
                            u8::from(addr == last)
                        );
                        Ok(())
                    };
                    if route == 2 {
                        check(&mut top.get_table_net8(1, 1)?)?;
                    } else {
                        check(&mut top)?;
                    }
                    drop(top);
                    tx.rollback();
                    drop((writer, read));
                }
            }
        }
    }
    Ok(())
}
fn persisted(path: &str, write: bool) -> Result<()> {
    let db = DBreezeEngine::open(path)?;
    for table in ["root", "child"] {
        // Intentionally commit after an invalid GetTable call in this
        // isolated compatibility fixture. Never do this in application code.
        if write {
            let mut tx = db.get_transaction()?;
            tx.insert(table, "x", 3)?;
            let mut sub = tx.insert_table_net8(table, "p", 0)?;
            sub.insert(1, 111)?;
            sub.insert(3, 333)?;
            sub.close_table();
            tx.commit()?;
            tx.insert(table, "x", 5)?;
            let mut sub = tx.insert_table_net8(table, "p", 0)?;
            sub.insert(1, 112)?;
            sub.insert(2, 222)?;
            let err = if table == "child" {
                let err = describe_write(open_child(&mut sub, None::<String>, 0))?;
                drop(sub);
                err
            } else {
                drop(sub);
                describe_write(open_parent(&mut tx, table, None::<String>, 0))?
            };
            assert_eq!(
                err,
                if historical() {
                    "NullReferenceException"
                } else {
                    "DBreezeException"
                }
            );
            tx.commit()?;
        }
        let tx = db.get_transaction()?;
        let sub = tx.select_table_net8(table, "p", 0)?;
        let mut rows = Vec::new();
        for k in 1..=3 {
            let row = sub.select_row::<_, i32>(k)?;
            if row.exists() {
                rows.push(format!("{}={}", row.key, row.value()?.unwrap()));
            }
        }
        let scan = sub
            .scan::<i32, i32>(dbreeze::Scan::default())
            .try_fold(0, |n, row| row.map(|_| n + 1));
        let present = if sub.select_row::<_, i32>(2)?.exists() {
            "True"
        } else {
            "False"
        };
        println!(
            "{table} {} {} {present} {}",
            tx.select::<_, i32>(table, "x")?.value()?.unwrap(),
            sub.count(),
            rows.join(",")
        );
        if !historical() {
            sub.validate()?;
            assert_eq!(scan?, 3);
            assert_eq!(sub.count(), 3);
            assert_eq!(rows, ["1=112", "2=222", "3=333"]);
        } else if table == "child" {
            assert_eq!(
                sub.validate().unwrap_err().to_string(),
                "too many trie records"
            );
            assert_eq!(scan.unwrap_err().to_string(), "too many trie records");
        } else {
            sub.validate()?;
            assert_eq!(scan?, 2);
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args().skip(if historical() { 2 } else { 1 });
    if let Some(path) = args.next() {
        return persisted(&path, args.next().as_deref() == Some("write"));
    }
    let folder = format!(
        ".artifacts/nested-members/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (m, path) in [
        ("m", "memory".into()),
        ("d", format!("{folder}/d")),
        ("r", format!("remote={folder}/r")),
    ] {
        let db = scan_store::open(&path)?;
        slots(&db, m)?;
        depth(&db, m)?;
        failure(&db, m)?;
        scope(&db, m)?;
        handles(&db, m)?;
    }
    Ok(())
}
