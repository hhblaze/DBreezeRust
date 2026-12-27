use dbreeze::{BlockAddress, DBreezeEngine, NestedRead, NestedTable, Result, Scan, Transaction};
const NAME: &str = "nested-range";
fn show(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
fn ranges(t: &NestedRead<'_>) -> Result<()> {
    let min = t.min::<String, i32>()?.unwrap();
    let max = t.max::<String, i32>()?.unwrap();
    println!(
        "bounds {} {}={} {}={}",
        t.count(),
        min.key,
        min.value()?.unwrap(),
        max.key,
        max.value()?.unwrap()
    );
    println!(
        "read {} {}",
        t.select::<i32>("car")?.unwrap(),
        t.committed()?.select::<i32>("car")?.unwrap()
    );
    for (backward, start, stop) in [(false, "b", "d"), (true, "d", "b")] {
        let scan = || {
            if backward {
                Scan::default().backward()
            } else {
                Scan::default()
            }
        };
        for scoped in [
            scan(),
            scan().start(start, false)?,
            scan().start(start, true)?.stop(stop, false)?.leading(2),
            scan().skip(2),
            scan().start(start, false)?.skip(2),
            scan().prefix("ca")?,
            scan().closest_prefix("caz")?,
        ] {
            for query in [scoped.clone(), scoped.with_read_visibility_scope()] {
                let output = t
                    .scan::<String, i32>(query)
                    .map(|row| {
                        let r = row?;
                        Ok(format!("{}={}", r.key, r.value()?.unwrap()))
                    })
                    .collect::<Result<Vec<_>>>()?;
                println!("range {}", output.join("|"));
            }
        }
    }
    Ok(())
}
fn write_collections(mut root: NestedTable<'_>, replace: bool) -> Result<()> {
    let map = if replace {
        [(2, "TWO"), (3, "three")]
    } else {
        [(1, "one"), (2, "two")]
    };
    for parent in [8, 9] {
        root.get_table(parent, 0)?.insert_dictionary(map, replace)?;
        root.get_table(parent, 2)?
            .insert_hash_set(map.map(|pair| pair.0), replace)?;
    }
    Ok(())
}
fn collections(root: NestedRead<'_>) -> Result<()> {
    let map = root.get_table(8, 0)?.select_dictionary::<i32, String>()?;
    let set = root.get_table(8, 2)?.select_hash_set::<i32>()?;
    assert_eq!(
        map,
        root.get_table(9, 0)?.select_dictionary::<i32, String>()?
    );
    assert_eq!(set, root.get_table(9, 2)?.select_hash_set::<i32>()?);
    let mut keys: Vec<_> = set.into_iter().collect();
    keys.sort_unstable();
    println!(
        "collections {} {}",
        map.into_iter()
            .map(|(key, value)| format!("{key}={}", value.unwrap()))
            .collect::<Vec<_>>()
            .join("|"),
        keys.iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join("|")
    );
    Ok(())
}
fn rows(mut t: NestedTable<'_>) -> Result<()> {
    let first = t.insert_or_skip(1, vec![1u8, 2, 3, 4], false)?;
    let second = t.insert_or_skip(2, vec![2u8, 3, 4], false)?;
    assert!(!first.was_updated && !second.was_updated);
    let skip = t.insert_or_skip(1, vec![7u8], true)?;
    assert!(skip.was_updated && first.pointer == skip.pointer);
    let part = t.insert_part(1, vec![5u8, 6], 1)?;
    let bytes = t
        .select_direct::<i32, Vec<u8>>(part.pointer)?
        .value()?
        .unwrap();
    println!("partial {} {}", show(part.was_updated), hex(&bytes));
    assert!(!t.insert_part(3, vec![0xAAu8], 3)?.was_updated);
    let moved = t.change_key(1, 7)?;
    let second = t.change_key(3, 8)?;
    let absent = t.change_key(-99, 10)?;
    println!(
        "moved {} {} {} {} {}",
        show(moved.is_some()),
        moved.unwrap().len(),
        second.unwrap().len(),
        show(absent.is_some()),
        absent.map_or(0, |p| p.len())
    );
    let removed = t.remove_returning(8)?.unwrap().unwrap();
    assert!(t.remove_key(2)?);
    println!("deleted {}", hex(&removed));
    let address = t.insert_data_block(None, vec![1u8, 2, 3, 4, 5])?;
    let next = t.insert_data_block(Some(address), vec![7u8, 8, 9])?;
    t.insert(11, next)
}
fn read(tx: &Transaction<'_>) -> Result<()> {
    let mut t = tx.select_table(NAME, 42u8, 0)?;
    t.values_lazy_loading_is_on = false;
    ranges(&t)?;
    t.values_lazy_loading_is_on = true;
    ranges(&t)?;
    collections(tx.select_table(NAME, 42u8, 1)?)?;
    let rows = tx.select_table(NAME, 42u8, 2)?;
    let data = rows.select_data_block(rows.select::<BlockAddress>(11)?.unwrap())?;
    let row = rows.select_row::<_, Vec<u8>>(7)?;
    let direct = rows.select_direct::<i32, Vec<u8>>(row.link_to_value().unwrap())?;
    assert_eq!(direct.key, 7);
    assert_eq!(row.value()?, direct.value()?);
    println!(
        "readback {} {} {} {}",
        rows.count(),
        hex(&direct.value()?.unwrap()),
        hex(&data),
        tx.select_table(NAME, 42u8, 3)?.count()
    );
    Ok(())
}
fn live_rows(engine: &DBreezeEngine, grow: bool, mode: &str) -> Result<()> {
    {
        let mut tx = engine.get_transaction()?;
        let mut seed = tx.insert_table(NAME, 42u8, 0)?;
        for (k, v) in [(1, "a"), (2, "b"), (7, "c")] {
            seed.insert(k, v)?;
        }
        tx.insert_table(NAME, 42u8, 1)?
            .get_table(12, 0)?
            .insert(5, "five")?;
        tx.commit()?;
    }
    let reader = engine.get_transaction()?;
    let parent = reader.select::<_, Vec<u8>>(NAME, 42u8)?;
    let view = |slot| reader.select_table(NAME, 42u8, slot);
    let child = view(0)?;
    let same = view(0)?;
    if mode.contains("-twice") {
        assert!(same.select_row::<_, String>(1)?.exists());
    }
    if mode.contains("-other") {
        assert!(!same.select_row::<_, String>(-1)?.exists());
    }
    let cold = view(0)?;
    let counted = view(0)?;
    let scanned = view(0)?;
    let missing = view(2)?;
    let deep_parent = view(1)?;
    let deep_row = deep_parent.select_row::<_, Vec<u8>>(12)?;
    let deep = deep_parent.get_table(12, 0)?;
    let lazy = child.select_row::<_, String>(1)?;
    let moved = child.select_row::<_, String>(7)?;
    let direct = child.select_direct::<i32, String>(lazy.link_to_value().unwrap())?;
    let rows = child
        .scan::<i32, String>(Scan::default())
        .collect::<Result<Vec<_>>>()?;
    let loaded = child.select_row::<_, String>(1)?;
    loaded.value()?;
    let min = child.min::<i32, String>()?.unwrap();
    let max = child.max::<i32, String>()?.unwrap();
    println!(
        "before {} {} {} {}",
        counted.count(),
        scanned
            .scan::<i32, String>(Scan::default())
            .collect::<Result<Vec<_>>>()?
            .len(),
        missing.count(),
        deep.select::<String>(5)?.unwrap()
    );
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut tx = engine.get_transaction()?;
            let mut sub = tx.insert_table(NAME, 42u8, 0)?;
            sub.insert(1, "x")?;
            sub.remove_key(2)?;
            for (k, v) in [(3, "d"), (7, "longer"), (8, "e"), (-1, "f")] {
                sub.insert(k, v)?;
            }
            let mut parent = tx.insert_table(NAME, 42u8, 1)?;
            let mut leaf = parent.get_table(12, 0)?;
            leaf.insert(5, "next")?;
            leaf.insert(6, "six")?;
            if grow {
                tx.insert_table(NAME, 42u8, 2)?.insert(14, "created")?;
            }
            tx.commit()
        })
        .join()
        .unwrap()
    })?;
    fn contents<'a>(
        rows: impl Iterator<Item = Result<dbreeze::Row<'a, i32, String>>>,
    ) -> Result<String> {
        Ok(rows
            .map(|r| {
                let row = r?;
                Ok(format!("{}={}", row.key, row.value()?.unwrap()))
            })
            .collect::<Result<Vec<_>>>()?
            .join(","))
    }
    fn value(t: &NestedRead<'_>, k: i32) -> Result<String> {
        Ok(t.select::<String>(k)?.unwrap_or_else(|| "-".into()))
    }
    fn point(t: &NestedRead<'_>) -> Result<String> {
        Ok([-1, 1, 2, 3, 7, 8]
            .into_iter()
            .map(|k| value(t, k))
            .collect::<Result<Vec<_>>>()?
            .join(","))
    }
    println!(
        "held {} moved {} direct {} scan {} loaded {} bounds {} {}",
        lazy.value()?.unwrap(),
        moved.value()?.unwrap(),
        direct.value()?.unwrap(),
        contents(rows.into_iter().map(Ok))?,
        loaded.value()?.unwrap(),
        min.value()?.unwrap(),
        max.value()?.unwrap()
    );
    fn display(label: &str, t: &NestedRead<'_>) -> Result<()> {
        println!(
            "{label} count {} values {} scoped {} bounds {} {} scan {} reverse {}",
            t.try_count()?,
            point(t)?,
            point(&t.committed()?)?,
            t.min::<i32, String>()?.unwrap().key,
            t.max::<i32, String>()?.unwrap().key,
            contents(t.scan(Scan::default()))?,
            contents(t.scan(Scan::default().backward().with_read_visibility_scope()))?
        );
        Ok(())
    }
    if mode.contains("-fresh") {
        assert!(cold.select_row::<_, String>(1)?.exists());
    }
    if mode.contains("-same") {
        println!(
            "same {}",
            [1, 2, 3, 7, 8, -1, 1, 2, 3, 7, 8]
                .into_iter()
                .map(|k| value(&child, k))
                .collect::<Result<Vec<_>>>()?
                .join(",")
        );
    }
    display("child", &child)?;
    display("cold", &cold)?;
    display("counted", &counted)?;
    display("scanned", &scanned)?;
    display("fresh", &view(0)?)?;
    display("parent", &parent.get_table(0)?)?;
    println!(
        "created {} {} {} new={}",
        missing.count(),
        value(&missing, 14)?,
        contents(missing.scan(Scan::default()))?,
        view(2)?.count()
    );
    println!(
        "deep {} {} {} {} {}",
        deep.count(),
        value(&deep, 6)?,
        contents(deep.scan(Scan::default()))?,
        deep_row.get_table(0)?.count(),
        deep_parent.get_table(12, 0)?.count()
    );
    Ok(())
}
fn bulk(engine: &DBreezeEngine, mode: &str) -> Result<()> {
    const WITNESS: &str = "nested-witness";
    let paired = mode.starts_with("bulk-pair-");
    let mode = mode.replace("bulk-pair-", "bulk-");
    assert!(matches!(
        mode.as_str(),
        "bulk-create" | "bulk-base" | "bulk-edit" | "bulk-verify"
    ));
    const N: i32 = 4096;
    let key = |i: i32| (i * 7919) % N;
    let value = |i: i32, edited: bool| {
        if edited && i % 3 == 0 {
            if i % 2 == 0 {
                String::from("x")
            } else {
                format!("{}{i}", "w".repeat(96))
            }
        } else {
            format!("value-{i}")
        }
    };
    if mode == "bulk-create" {
        let mut seed = engine.get_transaction()?;
        if paired {
            seed.synchronize_tables(&[NAME, WITNESS])?;
        }
        let mut parent = seed.insert_table(NAME, 42u8, 0)?;
        let mut items = parent.get_table(12, 3)?;
        for i in 0..N {
            items.insert(key(i), value(i, false))?;
        }
        parent.get_table(12, 1)?.insert(9, "sibling")?;
        seed.insert_table(NAME, 42u8, 31)?.insert(7, 77)?;
        if paired {
            seed.insert_table(WITNESS, 5, 0)?.insert(10, 0)?;
        }
        seed.commit()?;
    }
    if mode == "bulk-edit" {
        let mut writer = engine.get_transaction()?;
        if paired {
            writer.synchronize_tables(&[NAME, WITNESS])?;
        }
        let mut parent = writer.insert_table(NAME, 42u8, 0)?;
        let mut items = parent.get_table(12, 3)?;
        items.remove_key(0)?;
        items.insert(-1, "undone")?;
        writer.rollback();
        assert_eq!(
            writer
                .select_table(NAME, 42u8, 0)?
                .get_table(12, 3)?
                .select::<String>(0)?,
            Some(value(0, false))
        );
        let mut parent = writer.insert_table(NAME, 42u8, 0)?;
        let mut items = parent.get_table(12, 3)?;
        for i in 0..N {
            let k = key(i);
            if i % 7 == 0 {
                assert!(items.remove_key(k)?);
                continue;
            }
            if i % 3 == 0 {
                items.insert(k, value(i, true))?;
            }
            if i % 17 == 0 {
                assert!(items.change_key(k, k + N)?.is_some());
            }
        }
        parent.get_table(12, 48)?.insert(-1, 23)?;
        if paired {
            writer.insert_table(WITNESS, 5, 0)?.insert(10, 1)?;
        }
        writer.commit()?;
    }
    let tx = engine.get_transaction()?;
    let edited = matches!(mode.as_str(), "bulk-edit" | "bulk-verify");
    if paired {
        let other = tx.select_table(WITNESS, 5, 0)?;
        assert_eq!(other.try_count()?, 1);
        assert_eq!(other.select::<i32>(10)?, Some(i32::from(edited)));
    }
    let expected = (0..N)
        .filter(|i| !edited || i % 7 != 0)
        .map(|i| {
            (
                key(i) + if edited && i % 17 == 0 { N } else { 0 },
                value(i, edited),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let parent = tx.select_table(NAME, 42u8, 0)?;
    let view = parent.get_table(12, 3)?;
    assert_eq!(view.try_count()?, expected.len());
    assert_eq!(tx.select_table(NAME, 42u8, 31)?.select::<i32>(7)?, Some(77));
    assert_eq!(
        parent.get_table(12, 1)?.select::<String>(9)?.as_deref(),
        Some("sibling")
    );
    if edited {
        assert_eq!(parent.get_table(12, 48)?.select::<i32>(-1)?, Some(23));
    } else if paired {
        assert_eq!(parent.get_table(12, 48)?.try_count()?, 0);
    }
    let mut total = 0;
    let mut rows = view.scan::<i32, String>(Scan::default());
    for (i, (&key, value)) in expected.iter().enumerate() {
        let row = rows.next().unwrap()?;
        assert_eq!(row.key, key);
        assert_eq!(row.value()?.as_ref(), Some(value));
        if i % 127 == 0 {
            assert_eq!(view.select::<String>(key)?.as_ref(), Some(value));
            assert_eq!(
                view.select_direct::<i32, String>(row.link_to_value().unwrap())?
                    .value()?
                    .as_ref(),
                Some(value)
            );
        }
        total += value.len();
    }
    assert!(rows.next().is_none());
    let reverse = view
        .scan::<i32, String>(Scan::default().backward())
        .map(|r| r.map(|r| r.key))
        .collect::<Result<Vec<_>>>()?;
    assert!(reverse.into_iter().eq(expected.keys().rev().copied()));
    println!(
        "bulk {} {} {} {total}",
        view.try_count()?,
        view.min::<i32, String>()?.unwrap().key,
        view.max::<i32, String>()?.unwrap().key
    );
    Ok(())
}
fn recreate_parents(db: &DBreezeEngine, mode: &str) -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::{sync::mpsc::channel, time::Duration};
    fn read(t: &NestedRead<'_>) -> Result<String> {
        match t.try_count() {
            Ok(count) => Ok(format!(
                "{count}/{}/{}/{}",
                t.select::<i32>(1)?.unwrap_or_default(),
                t.select::<i32>(2)?.unwrap_or_default(),
                t.select::<i32>(-1)?.unwrap_or_default()
            )),
            Err(e) if FieldError::from_io(&e) == Some(FieldError::InvalidOperation) => {
                Ok("stale".into())
            }
            Err(e) => Err(e),
        }
    }
    for rollback in [false, true] {
        for held in [false, true] {
            for op in [
                "delete",
                "clear",
                "twice",
                "twice-closed",
                "replace",
                "expand",
            ] {
                let table = format!("unlink-{}-{}-{op}", show(rollback), show(held));
                let name = table.as_str();
                if matches!(mode, "unlink-seed" | "unlink-memory") {
                    let mut seed = db.get_transaction()?;
                    seed.insert_table(name, 4, 0)?.insert(1, 111)?;
                    seed.insert_table(name, 4, 1)?.insert(1, 112)?;
                    seed.commit()?;
                    if mode == "unlink-seed" {
                        continue;
                    }
                }
                if matches!(mode, "unlink-edit" | "unlink-memory") {
                    let mut tx = db.get_transaction()?;
                    let original = if held {
                        Some(tx.insert_table(name, 4, 0)?.into_handle())
                    } else {
                        None
                    };
                    let extra = if op == "expand" {
                        let mut t = tx.insert_table(name, 4, 2)?;
                        t.insert(2, 224)?;
                        Some(t.into_handle())
                    } else {
                        match op {
                            "clear" => tx.remove_all_keys(name)?,
                            "replace" => {
                                tx.insert(name, 4, Vec::<u8>::new())?;
                            }
                            _ => assert!(tx.remove_key(name, 4)?),
                        }
                        None
                    };
                    let temporary = if matches!(op, "twice" | "twice-closed") {
                        let mut t = tx.insert_table(name, 4, 0)?;
                        t.insert(9, 99)?;
                        let handle = if op == "twice" {
                            Some(t.into_handle())
                        } else {
                            t.close_table();
                            None
                        };
                        assert!(tx.remove_key(name, 4)?);
                        handle
                    } else {
                        None
                    };
                    let mut next = tx.insert_table(name, 4, 0)?;
                    next.insert(2, 222)?;
                    let next = next.into_handle();
                    std::thread::scope(|s| -> Result<()> {
                        let (opened, ready) = channel();
                        let (finish, finished) = channel();
                        let reader = s.spawn(move || -> Result<()> {
                            let r = db.get_transaction()?;
                            let low = r.select_table(name, 4, 0)?;
                            let high = r.select_table(name, 4, 1)?;
                            let row = r.select::<_, Vec<u8>>(name, 4)?.get_table(0)?;
                            let report = |phase: &str| -> Result<()> {
                                println!(
                                    "{name} {phase} {} {} {}",
                                    read(&low)?,
                                    read(&high)?,
                                    read(&row)?
                                );
                                Ok(())
                            };
                            report("before")?;
                            opened.send(()).unwrap();
                            finished.recv_timeout(Duration::from_secs(15)).unwrap();
                            report("after")?;
                            println!("{name} fresh {}", read(&r.select_table(name, 4, 0)?)?);
                            Ok(())
                        });
                        ready.recv_timeout(Duration::from_secs(15)).unwrap();
                        let result = (|| {
                            if rollback {
                                tx.rollback();
                                tx.insert_table(name, 4, 0)?.insert(-1, 99)?;
                            }
                            tx.commit()
                        })();
                        finish.send(()).unwrap();
                        reader.join().unwrap()?;
                        result
                    })?;
                    drop((next, temporary, extra, original));
                }
                let check = db.get_transaction()?;
                println!(
                    "{table} reopen {} {} {} {}",
                    check.select::<_, Vec<u8>>(name, 4)?.value()?.unwrap().len(),
                    read(&check.select_table(name, 4, 0)?)?,
                    read(&check.select_table(name, 4, 1)?)?,
                    read(&check.select_table(name, 4, 2)?)?
                );
            }
        }
    }
    Ok(())
}

fn rename_parents(db: &DBreezeEngine, mode: &str) -> Result<()> {
    for rollback in [false, true] {
        for variant in ["cold", "held", "edit"] {
            for target in ["b", "prefix", ""] {
                let table = format!("swap-{}-{variant}-{target}", show(rollback));
                let name = table.as_str();
                if matches!(mode, "rename-seed" | "rename-memory") {
                    let mut seed = db.get_transaction()?;
                    for slot in [0, 3] {
                        seed.insert_table(name, "from", slot)?
                            .insert(1, 11 + slot as i32)?;
                        seed.insert_table(name, target, slot)?
                            .insert(1, 22 + slot as i32)?;
                    }
                    seed.insert(name, "prefix-more", 33)?;
                    seed.commit()?;
                    if mode == "rename-seed" {
                        continue;
                    }
                }
                if matches!(mode, "rename-edit" | "rename-memory") {
                    let mut tx = db.get_transaction()?;
                    let mut open = |key: &str, value: i32| -> Result<_> {
                        if variant == "cold" {
                            return Ok(None);
                        }
                        let mut view = tx.insert_table(name, key, 0)?;
                        if variant == "edit" {
                            view.insert(2, value)?;
                        }
                        Ok(Some(view.into_handle()))
                    };
                    let source = open("from", 111)?;
                    let dest = open(target, 222)?;
                    let address = tx.change_key(name, "from", target)?.unwrap();
                    assert_eq!(
                        Some(address),
                        tx.select::<_, Vec<u8>>(name, target)?.link_to_value()
                    );
                    std::thread::scope(|s| -> Result<()> {
                        use std::sync::mpsc::channel;
                        let (opened, ready) = channel();
                        let (finish, finished) = channel();
                        let reader = s.spawn(move || -> Result<()> {
                            let r = db.get_transaction()?;
                            let a = r.select_table(name, "from", 0)?;
                            let b = r.select_table(name, target, 0)?;
                            fn read(t: &NestedRead<'_>) -> Result<String> {
                                use dbreeze::utils::FieldError;
                                match t.select::<i32>(1) {
                                    Ok(v) => Ok(v.unwrap_or_default().to_string()),
                                    Err(e)
                                        if FieldError::from_io(&e)
                                            == Some(FieldError::InvalidOperation) =>
                                    {
                                        Ok("stale".into())
                                    }
                                    Err(e) => Err(e),
                                }
                            }
                            let row_a = r.select::<_, Vec<u8>>(name, "from")?.get_table(0)?;
                            let row_b = r.select::<_, Vec<u8>>(name, target)?.get_table(0)?;
                            let late_a = r.select_table(name, "from", 3)?;
                            let late_b = r.select_table(name, target, 3)?;
                            let print = |phase: &str| -> Result<()> {
                                println!(
                                    "{name} {phase} {} {} {} {} {} {}",
                                    read(&a)?,
                                    read(&b)?,
                                    read(&row_a)?,
                                    read(&row_b)?,
                                    read(&late_a)?,
                                    read(&late_b)?
                                );
                                Ok(())
                            };
                            print("before")?;
                            opened.send(()).unwrap();
                            finished
                                .recv_timeout(std::time::Duration::from_secs(15))
                                .unwrap();
                            print("after")?;
                            Ok(())
                        });
                        ready
                            .recv_timeout(std::time::Duration::from_secs(15))
                            .unwrap();
                        let result = if rollback {
                            tx.rollback();
                            Ok(())
                        } else {
                            tx.commit()
                        };
                        finish.send(()).unwrap();
                        reader.join().unwrap()?;
                        result
                    })?;
                    tx.insert_table(name, if rollback { "from" } else { target }, 0)?
                        .insert(3, 13)?;
                    if rollback {
                        tx.insert_table(name, target, 0)?.insert(3, 23)?;
                    }
                    tx.commit()?;
                    drop((source, dest));
                }
                let check = db.get_transaction()?;
                for key in ["from", target] {
                    for slot in [0, 3] {
                        let row = check.select_table(name, key, slot)?;
                        let get = |i: i32| -> Result<i32> {
                            Ok(row.select::<i32>(i)?.unwrap_or_default())
                        };
                        println!(
                            "{table} {key} {slot} {} {} {} {} {} {}",
                            show(check.select::<_, Vec<u8>>(name, key)?.exists()),
                            get(1)?,
                            get(2)?,
                            get(3)?,
                            get(4)?,
                            check
                                .select::<_, i32>(name, "prefix-more")?
                                .value()?
                                .unwrap()
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let memory = mode.ends_with("memory");
    let db = if memory {
        DBreezeEngine::memory()?
    } else {
        DBreezeEngine::open(&args[2])?
    };
    if mode.starts_with("unlink-") {
        return recreate_parents(&db, mode);
    }
    if mode.starts_with("rename-") {
        return rename_parents(&db, mode);
    }
    if mode.starts_with("live-") {
        return live_rows(&db, mode.contains("grow"), mode);
    }
    if mode.starts_with("bulk-") {
        return bulk(&db, mode);
    }
    if mode.starts_with("slot-") {
        if mode == "slot-existing" {
            let mut seed = db.get_transaction()?;
            seed.insert_table(NAME, 1u8, 0)?.insert(3u8, 33i32)?;
            seed.commit()?;
        }
        if mode == "slot-prior" {
            let mut prior = db.get_transaction()?;
            prior.insert_table(NAME, 1u8, 0)?.insert(1u8, 11i32)?;
            prior.rollback();
        }
        if mode != "slot-read" {
            let mut owner = db.get_transaction()?;
            if matches!(mode, "slot-existing" | "slot-first") {
                owner.insert_table(NAME, 1u8, 0)?.insert(1u8, 11i32)?;
                owner.rollback();
            }
            owner.insert_table(NAME, 1u8, 0)?.insert(2u8, 22i32)?;
            owner.commit()?;
        }
        let tx = db.get_transaction()?;
        let mut rows = Vec::new();
        for row in tx
            .select_table(NAME, 1u8, 0)?
            .scan::<u8, i32>(Scan::default())
        {
            let row = row?;
            rows.push(format!("{}={}", row.key, row.value()?.unwrap()));
        }
        println!("top {} rows={}", tx.count(NAME)?, rows.join(","));
        return Ok(());
    }
    let mut tx = db.get_transaction()?;
    if mode == "create" || memory {
        let mut t = tx.insert_table(NAME, 42u8, 0)?;
        for (i, key) in [
            "a", "abc", "abd", "b", "c", "ca", "car", "cat", "d", "e", "f", "f2", "z",
        ]
        .into_iter()
        .enumerate()
        {
            t.insert(key, i as i32 + 1)?;
        }
        write_collections(tx.insert_table(NAME, 42u8, 1)?, false)?;
        rows(tx.insert_table(NAME, 42u8, 2)?)?;
        let mut clear = tx.insert_table(NAME, 42u8, 3)?;
        clear.insert(1, 10)?;
        clear.insert(2, 20)?;
        tx.commit()?;
        read(&tx)?;
        if !memory {
            return Ok(());
        }
    }
    if mode == "edit" || memory {
        for undo in [true, false] {
            let mut t = tx.insert_table(NAME, 42u8, 0)?;
            t.insert("car", 700)?;
            t.insert("cap", 500)?;
            t.remove_key("abc")?;
            if undo {
                ranges(&t.as_read())?;
            }
            write_collections(tx.insert_table(NAME, 42u8, 1)?, true)?;
            if !undo {
                let mut rows = tx.insert_table(NAME, 42u8, 2)?;
                let before = rows.select_row::<_, Vec<u8>>(7)?.link_to_value().unwrap();
                rows.technical_set_table_overwrite_is_not_allowed();
                let after = rows.insert_or_skip(7, vec![9u8; 4], false)?;
                assert!(after.was_updated);
                println!("append {}", show(before != after.pointer));
            }
            tx.insert_table(NAME, 42u8, 3)?.remove_all_keys()?;
            if undo {
                tx.rollback();
                read(&tx)?;
            } else {
                tx.commit()?;
            }
        }
    }
    read(&tx)
}
