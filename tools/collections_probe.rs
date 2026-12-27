use dbreeze::{BlockAddress, DBreezeEngine, Result, Transaction};
fn show(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
const TABLES: [&str; 7] = ["dict", "set", "nested", "rows", "blocks", "clear", "unused"];
fn write(t: &mut Transaction<'_>, stage: u8) -> Result<()> {
    let map: &[(i32, &str)] = match stage {
        0 => &[(-2, "negative"), (2, "two"), (31, "end")],
        1 => &[(2, "new"), (4, "more")],
        _ => &[(2, "yes"), (9, "nine")],
    };
    let replace = stage == 2;
    for nested in [false, true] {
        let name = if nested { "nested" } else { "dict" };
        t.insert_dictionary(
            name,
            nested.then_some((&[19], 0)),
            map.iter().copied(),
            replace,
        )?;
        let name = if nested { "nested" } else { "set" };
        t.insert_hash_set(
            name,
            nested.then_some((&[19], 2)),
            map.iter().map(|e| e.0),
            replace,
        )?;
    }
    Ok(())
}
fn read(t: &Transaction<'_>) -> Result<()> {
    let map = t.select_dictionary::<i32, String>("dict", None)?;
    let set = t.select_hash_set::<i32>("set", None)?;
    assert_eq!(
        map,
        t.select_dictionary::<i32, String>("nested", Some((&[19], 0)))?
    );
    assert_eq!(set, t.select_hash_set::<i32>("nested", Some((&[19], 2)))?);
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
    let min = t.min::<i32, String>("dict")?.unwrap();
    let max = t.max::<i32, String>("dict")?.unwrap();
    println!(
        "bounds {} {} {} {}",
        min.key,
        min.value()?.unwrap(),
        max.key,
        max.value()?.unwrap()
    );
    Ok(())
}
fn rows(t: &mut Transaction<'_>) -> Result<()> {
    let n = "rows";
    let first = t.insert(n, 1, vec![1u8, 2, 3, 4])?;
    assert!(!first.was_updated);
    let skip = t.insert_or_skip(n, 1, vec![7u8], true)?;
    assert_eq!(first.pointer, skip.pointer);
    println!(
        "skip {} {} {}",
        show(skip.was_updated),
        skip.pointer.len(),
        hex(&t.select::<i32, Vec<u8>>(n, 1)?.value()?.unwrap())
    );
    assert!(t.insert_part(n, 1, vec![5u8, 6], 1)?.was_updated);
    assert!(!t.insert_part(n, 2, vec![0xAAu8], 3)?.was_updated);
    let moved = t.change_key(n, 1, 7)?;
    let second = t.change_key(n, 2, 8)?;
    let absent = t.change_key(n, -99, 10)?;
    println!(
        "moved {} {} {} {} {}",
        show(moved.is_some()),
        moved.unwrap().len(),
        second.unwrap().len(),
        show(absent.is_some()),
        absent.map_or(0, |p| p.len())
    );
    let removed = t.remove_returning(n, 8)?.unwrap().unwrap();
    println!("deleted {}", hex(&removed));
    let address = t.insert_data_block("blocks", vec![1u8, 2, 3, 4, 5])?;
    let next = t.update_data_block("blocks", address, vec![7u8, 8, 9])?;
    t.insert("blocks", 1, next)?;
    let fixed = t.insert_data_block_with_fixed_address("blocks", None, "block Я")?;
    let mut address = vec![0, 1];
    address.extend(fixed);
    t.insert("blocks", 2, address)?;
    t.insert("blocks", 3, Vec::<u8>::new())?;
    t.insert_null("blocks", 4)?;
    t.insert("clear", 1, 22)?;
    t.commit()?;
    let before = t.select::<_, Vec<u8>>(n, 7)?.link_to_value().unwrap();
    t.technical_set_table_overwrite_is_not_allowed(n)?;
    let after = t.insert(n, 7, vec![9u8; 4])?;
    assert!(after.was_updated);
    println!("append {}", show(before != after.pointer));
    t.remove_all_keys("clear")?;
    t.commit()
}
fn check_rows(t: &mut Transaction<'_>) -> Result<()> {
    for lazy in [true, false] {
        t.values_lazy_loading_is_on = lazy;
        let target = t.select::<_, Vec<u8>>("blocks", 2)?;
        assert_eq!(
            target
                .get_data_block_with_fixed_address::<String>(2)?
                .as_deref(),
            Some("block Я")
        );
        let point = t.select::<_, Vec<u8>>("rows", 7)?;
        let missing = t.select::<_, Vec<u8>>("rows", 90)?;
        let empty = t.select::<_, Vec<u8>>("blocks", 3)?;
        let nil = t.select::<_, Vec<u8>>("blocks", 4)?;
        let parts = [
            point.get_value_from(2)?,
            point.get_value_from(4)?,
            point.get_value_from(5)?,
            point.get_value_part(5, 0)?,
            point.get_value_part(u32::MAX as usize, 2)?,
            empty.get_value_from(1)?,
            nil.get_value_from(1)?,
            missing.get_value_from(1)?,
        ];
        let parts = parts
            .into_iter()
            .map(|bytes| bytes.map_or_else(|| String::from("null"), |b| format!("[{}]", hex(&b))))
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "parts {} {} {parts}",
            show(lazy),
            point.table_name.as_deref().unwrap_or("null")
        );
        assert_eq!(point.is_value_loaded(), !lazy);
    }
    let address = t.select::<_, BlockAddress>("blocks", 1)?.value()?.unwrap();
    let data = t.select_data_block("blocks", address)?;
    let row = t.select::<_, Vec<u8>>("rows", 7)?;
    let direct = t.select_direct::<i32, Vec<u8>>("rows", row.link_to_value().unwrap())?;
    assert_eq!(direct.key, 7);
    assert_eq!(direct.value()?, row.value()?);
    println!(
        "rows {} {} {} {}",
        t.count("rows")?,
        hex(&row.value()?.unwrap()),
        hex(&data),
        t.count("clear")?
    );
    Ok(())
}
fn recreate(mode: &str, path: &std::path::Path) -> Result<()> {
    let n = "reset";
    let memory = mode == "memory-reset";
    let db = if memory {
        DBreezeEngine::memory()?
    } else {
        DBreezeEngine::open(path)?
    };
    let mut tx = db.get_transaction()?;
    if mode == "create-reset" || memory {
        tx.insert(n, 1, vec![0u8; 32768])?;
        tx.insert_table(n, 2, 1)?.insert(17, "nested")?;
        tx.commit()?;
        if !memory {
            return Ok(());
        }
    }
    let file = db.scheme().get_table_path_from_table_name(n)?.unwrap();
    if mode == "apply-reset" || memory {
        assert_eq!(tx.count(n)?, 2);
        assert_eq!(
            tx.select_table(n, 2, 1)?.select::<String>(17)?.as_deref(),
            Some("nested")
        );
        tx.remove_all_keys(n)?;
        assert_eq!(tx.count(n)?, 0);
        tx.rollback();
        assert_eq!(tx.count(n)?, 2);
        tx.insert(n, 3, "draft")?;
        tx.remove_all_keys_with_recreation(n)?;
        assert_eq!(tx.count(n)?, 0);
        tx.insert(n, 4, "after")?;
        tx.rollback();
        assert_eq!(
            db.scheme().get_table_path_from_table_name(n)?.as_ref(),
            Some(&file)
        );
        assert_eq!(tx.count(n)?, 0);
        tx.insert(n, 5, "new")?;
        tx.commit()?;
        if !memory {
            return Ok(());
        }
    }
    assert_eq!(tx.count(n)?, 1);
    assert_eq!(
        tx.select::<i32, String>(n, 5)?.value()?.as_deref(),
        Some("new")
    );
    assert!(!tx.select::<i32, Vec<u8>>(n, 1)?.exists());
    assert_eq!(tx.select_table(n, 2, 1)?.count(), 0);
    if !memory {
        assert!(file.metadata()?.len() < 32768);
    }
    println!("reset 1 new");
    Ok(())
}
fn replacement(mode: &str, path: &std::path::Path) -> Result<()> {
    use dbreeze::TableSource;
    let external = path.join("donor");
    let source = external.join("10000001");
    if mode == "create-replace" {
        assert!(!path.exists());
        {
            let donor = DBreezeEngine::open(external)?;
            let mut tx = donor.get_transaction()?;
            tx.insert("archive", 3, "external")?;
            tx.commit()?;
            assert_eq!(
                donor.scheme().get_table_path_from_table_name("archive")?,
                Some(std::path::absolute(source)?)
            );
        }
        let db = DBreezeEngine::open(path)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["left", "right", "source"])?;
        tx.insert("left", 1, "before")?;
        tx.insert("right", 1, "before")?;
        tx.insert("source", 2, "internal")?;
        let block = tx.insert_data_block("source", vec![0u8, 1, 2, 255])?;
        tx.insert("source", 3, block)?;
        return tx.commit();
    }
    let engine = DBreezeEngine::open(path)?;
    let local = engine
        .scheme()
        .get_table_path_from_table_name("source")?
        .unwrap();
    if mode == "apply-replace" {
        {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&["right"])?;
            tx.restore_table_from_the_other_file("right", TableSource::File(&source))?;
            tx.rollback();
        }
        {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&["left", "source"])?;
            tx.restore_table_from_the_other_file("left", TableSource::Table("source"))?;
            tx.rollback();
        }
        return Ok(());
    }
    assert_eq!(mode, "check-replace");
    for file in [local, source] {
        assert!(
            !file.exists()
                && !file.with_extension("rol").exists()
                && !file.with_extension("rhp").exists()
        );
    }
    let read = engine.get_transaction()?;
    assert_eq!(read.count("left")?, 2);
    assert_eq!(read.count("right")?, 1);
    assert_eq!(
        read.select::<_, String>("left", 2)?.value()?.as_deref(),
        Some("internal")
    );
    assert_eq!(
        read.select::<_, String>("right", 3)?.value()?.as_deref(),
        Some("external")
    );
    let block = read.select_data_block(
        "left",
        read.select::<_, BlockAddress>("left", 3)?.value()?.unwrap(),
    )?;
    assert_eq!(block, [0, 1, 2, 255]);
    println!("replacement internal external {}", hex(&block));
    Ok(())
}
fn empty_set(engine: &DBreezeEngine, mode: &str) -> Result<()> {
    for (name, parent) in [("main-set", None), ("child-set", Some((&[1u8][..], 0)))] {
        let replace = |keys: &[&str], rollback: bool| -> Result<()> {
            let mut tx = engine.get_transaction()?;
            tx.insert_hash_set(name, parent, keys.iter().copied(), true)?;
            if rollback {
                tx.rollback();
            } else {
                tx.commit()?;
            }
            Ok(())
        };
        let check = |expected: &[&str]| -> Result<()> {
            for lazy in [true, false] {
                let mut tx = engine.get_transaction()?;
                tx.values_lazy_loading_is_on = lazy;
                let set = tx.select_hash_set_net8::<String>(name, parent)?;
                assert_eq!(set, expected.iter().map(|s| Some(s.to_string())).collect());
                let native = tx.select_hash_set::<String>(name, parent)?;
                assert_eq!(native, expected.iter().map(|s| s.to_string()).collect());
                let (count, row) = if let Some((key, slot)) = parent {
                    let child = tx.select_table(name, key, slot)?;
                    (child.count(), child.select_row::<_, Vec<u8>>("")?)
                } else {
                    (tx.count(name)? as usize, tx.select::<_, Vec<u8>>(name, "")?)
                };
                assert_eq!(count, expected.len());
                assert_eq!(row.exists(), expected.contains(&""));
                assert_eq!(row.value()?, None);
            }
            Ok(())
        };
        match mode {
            "seed-empty-set" => {
                replace(&["a", "A", "ab", "é"], false)?;
                replace(&[], false)?;
                replace(&["ab", "é", ""], false)?;
                check(&["ab", "é", ""])?;
            }
            "edit-empty-set" => {
                check(&["ab", "é", ""])?;
                replace(&[], false)?;
                check(&[])?;
                replace(&[""], false)?;
                replace(&[], true)?;
                check(&[""])?;
            }
            "clear-empty-set" => {
                check(&[""])?;
                replace(&[], false)?;
                check(&[])?;
            }
            "read-empty-set" => check(&[])?,
            _ => panic!("unknown set operation"),
        }
    }
    println!("{mode} ok");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    if mode.ends_with("-replace") {
        return replacement(mode, std::path::Path::new(&args[2]));
    }
    if mode.ends_with("-reset") {
        return recreate(mode, std::path::Path::new(&args[2]));
    }
    let engine = if mode == "memory" {
        DBreezeEngine::memory()?
    } else {
        DBreezeEngine::open(&args[2])?
    };
    if mode.ends_with("-empty-set") {
        return empty_set(&engine, mode);
    }
    let mut t = engine.get_transaction()?;
    assert!(
        t.managed_thread_id == std::thread::current().id()
            && t.created_udt > 0
            && t.values_lazy_loading_is_on
    );
    t.values_lazy_loading_is_on = false;
    if mode != "verify" {
        t.synchronize_tables(&TABLES)?;
    }
    if matches!(mode, "memory" | "create") {
        t.insert_dictionary::<i32, String>("unused", None, [], true)?;
        t.insert_hash_set::<i32>("unused", None, [], false)?;
        println!(
            "empty {}",
            show(engine.scheme().if_user_table_exists("unused")?)
        );
        write(&mut t, 0)?;
        t.commit()?;
        rows(&mut t)?;
        read(&t)?;
        check_rows(&mut t)?;
        if mode != "memory" {
            return Ok(());
        }
    }
    if matches!(mode, "memory" | "edit") {
        write(&mut t, 1)?;
        t.commit()?;
        read(&t)?;
        write(&mut t, 2)?;
        t.rollback();
        read(&t)?;
        let links = |t: &Transaction<'_>| -> Result<_> {
            Ok((
                t.select::<i32, String>("dict", 2)?.link_to_value().unwrap(),
                t.select_table("nested", 19u8, 0)?
                    .select_row::<i32, String>(2)?
                    .link_to_value()
                    .unwrap(),
            ))
        };
        let old = links(&t)?;
        write(&mut t, 2)?;
        t.commit()?;
        let new = links(&t)?;
        println!(
            "preserved {} {}",
            show(old.0 == new.0),
            show(old.1 == new.1)
        );
    }
    read(&t)?;
    check_rows(&mut t)
}
