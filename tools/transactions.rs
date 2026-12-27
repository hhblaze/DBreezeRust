use dbreeze::{Configuration, DBreezeEngine, Result, Scan, Transaction, user_tables::*};
use std::sync::Barrier;
use std::thread;
fn flag(v: bool) -> &'static str {
    if v { "True" } else { "False" }
}
fn patterns() {
    let probes = [
        "",
        "users",
        "users/alice",
        "users/",
        "users/alice/a",
        "users/alice/b",
        "users/*",
        "users/#/a",
        "users/#/b",
        "users/$",
        "users/*/more",
        "a#",
        "a#/",
        "a#x",
        "a#/b#/c",
        "a#/b#/d",
        "a1/b22/c",
        "a1/b22/d",
        "a#/b$",
        "a#/b*",
        "a$foo",
        "a/",
        "a/*",
        "a*",
        "a",
        "*",
        "$",
        "#/a",
        "*/#",
        "t@",
        "α/猫",
        "α/#/😀",
        "α/猫/😀",
        "α/$",
        "a\\b",
        "a^",
        "~",
        "´",
    ];
    let mut valid = Vec::new();
    for name in probes {
        let real = user_table_name_is_ok(name).is_ok();
        let pattern = user_table_pattern_is_ok(name);
        if let Ok(p) = pattern.as_ref() {
            valid.push(*p)
        }
        println!("pattern {name} {} {}", flag(real), pattern.unwrap_or("!"));
    }
    for group in valid.chunks(5) {
        let contains: String = valid
            .iter()
            .map(|name| {
                if table_names_contains(group, name) {
                    '1'
                } else {
                    '0'
                }
            })
            .collect();
        let overlap: String = valid
            .chunks(3)
            .map(|other| {
                if table_names_intersect(group, other) {
                    '1'
                } else {
                    '0'
                }
            })
            .collect();
        println!("groups {contains} {overlap}");
    }
    for a in &valid {
        let bits: String = valid
            .iter()
            .map(|b| if patterns_intersect(a, b) { '1' } else { '0' })
            .collect();
        println!("intersect {a} {bits}");
    }
}
fn open(path: &str, notify: bool) -> Result<DBreezeEngine> {
    DBreezeEngine::with_config(Configuration {
        folder: (path != "memory").then(|| path.into()),
        notify_ahead_when_write_table_possible_deadlock: notify,
        ..Default::default()
    })
}
fn reservations(path: &str) -> Result<()> {
    let e = open(path, true)?;
    for (label, names) in [("empty", &[][..]), ("bad", &["a#"][..])] {
        let mut t = e.get_transaction()?;
        println!(
            "{label} {} {}",
            flag(t.synchronize_tables(names).is_ok()),
            flag(t.synchronize_tables(&["t"]).is_ok())
        );
    }
    {
        let mut t = e.get_transaction()?;
        t.synchronize_tables(&["a#/b#/c", "family$trailing", "users/*more"])?;
        t.insert("a1/b2/c", 1, 1)?;
        t.insert("family1", 1, 2)?;
        t.insert("users/1/child", 1, 3)?;
        t.commit()?;
        println!(
            "reserved {} {} {} {}",
            t.count("a1/b2/c")?,
            t.count("family1")?,
            t.count("users/1/child")?,
            flag(t.synchronize_tables(&["x"]).is_ok())
        );
    }
    {
        let mut t = e.get_transaction()?;
        t.insert("first", 1, 1)?;
        t.commit()?;
        t.insert("first", 1, 2)?;
        let extension = t.insert("second", 1, 3).is_ok();
        println!(
            "extension {} commit {}",
            flag(extension),
            flag(t.commit().is_ok())
        );
    }
    for (mode, label) in [
        (dbreeze::LockMode::Shared, "SHARED"),
        (dbreeze::LockMode::Exclusive, "EXCLUSIVE"),
    ] {
        let t = e.get_transaction_with_lock(mode, &["first", "second"])?;
        println!(
            "locked {label} {} {}",
            t.select::<_, i32>("first", 1)?.value()?.unwrap(),
            t.count("second")?
        );
    }
    let t = e.get_transaction()?;
    println!(
        "rollback {} {}",
        t.select::<_, i32>("first", 1)?.value()?.unwrap(),
        t.count("second")?
    );
    Ok(())
}
fn visibility(path: &str) -> Result<()> {
    let e = open(path, true)?;
    let mut w = e.get_transaction()?;
    w.insert("vis", 1, 1)?;
    w.commit()?;
    w.insert("vis", 1, 2)?;
    w.insert("vis", 2, 3)?;
    for generate in [false, true] {
        for dirty in [false, true] {
            let read = |t: &mut Transaction<'_>, name: &str| -> Result<()> {
                t.read_visibility_scope_modifier_generate_new_table_for_read = generate;
                t.read_visibility_scope_modifier_dirty_read = dirty;
                let plain = t.select::<_, i32>("vis", 1)?.value()?.unwrap();
                let scoped = t
                    .select_with_read_visibility_scope::<_, i32>("vis", 1)?
                    .value()?
                    .unwrap();
                let mut sum = 0;
                for row in
                    t.scan::<i32, i32>("vis", Scan::default().with_read_visibility_scope())?
                {
                    sum += row?.value()?.unwrap()
                }
                println!(
                    "visibility {name} {} {} {plain} {scoped} {sum}",
                    flag(generate),
                    flag(dirty)
                );
                Ok(())
            };
            read(&mut w, "own")?;
            thread::scope(|s| {
                s.spawn(|| read(&mut e.get_transaction()?, "other"))
                    .join()
                    .unwrap()
            })?;
        }
    }
    w.rollback();
    Ok(())
}
fn repeat(path: &str) -> Result<()> {
    let e = open(path, true)?;
    {
        let mut seed = e.get_transaction()?;
        seed.synchronize_tables(&["warm/a", "warm/b"])?;
        seed.insert("warm/a", 1, 111)?;
        seed.insert("warm/b", 1, 222)?;
        seed.commit()?;
    }
    let t = e.get_transaction()?;
    let read = |label: &str| -> Result<()> {
        let a = t.select::<_, i32>("warm/a", 1)?;
        let b = t.select::<_, i32>("warm/b", 1)?;
        println!(
            "repeat {label} {} {} {} {} {} {}",
            flag(a.exists()),
            a.value()?.unwrap_or_default(),
            flag(b.exists()),
            b.value()?.unwrap_or_default(),
            t.count("warm/a")?,
            t.count("warm/b")?
        );
        Ok(())
    };
    read("seed")?;
    let old_a = t.select::<_, i32>("warm/a", 1)?;
    let old_b = t.select::<_, i32>("warm/b", 1)?;
    let loaded = t.select::<_, i32>("warm/b", 1)?;
    loaded.value()?;
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut w = e.get_transaction()?;
            w.synchronize_tables(&["warm/a", "warm/b"])?;
            w.insert("warm/a", 1, 333)?;
            w.insert("warm/b", 1, 444)?;
            w.insert("warm/b", 2, 123)?;
            w.commit()?;
            w.insert("warm/a", 1, 555)?;
            w.remove_key("warm/b", 1)?;
            w.rollback();
            Ok(())
        })
        .join()
        .unwrap()
    })?;
    read("commit")?;
    let retained = |name: &str| -> Result<()> {
        println!(
            "repeat {name} {} {} {}",
            old_a.value()?.unwrap(),
            old_b.value()?.unwrap(),
            loaded.value()?.unwrap()
        );
        Ok(())
    };
    retained("retained")?;
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut w = e.get_transaction()?;
            w.synchronize_tables(&["warm/a", "warm/b"])?;
            w.remove_key("warm/a", 1)?;
            w.insert("warm/b", 1, 666)?;
            w.commit()
        })
        .join()
        .unwrap()
    })?;
    read("remove")?;
    retained("cached")
}

fn moved(path: &str) -> Result<()> {
    const TABLE: &str = "hot-pointers";
    let e = open(path, true)?;
    {
        let mut seed = e.get_transaction()?;
        for i in 0..10 {
            match i {
                7 => seed.insert_null(TABLE, i)?,
                8 => seed.insert(TABLE, i, Vec::<u8>::new())?.pointer,
                _ => seed.insert(TABLE, i, vec![i as u8 + 1; 12])?.pointer,
            };
        }
        seed.commit()?;
    }
    let t = e.get_transaction()?;
    let select = || {
        (0..10)
            .map(|i| t.select::<_, Vec<u8>>(TABLE, i))
            .collect::<Result<Vec<_>>>()
    };
    let old = select()?;
    let direct = old
        .iter()
        .map(|r| t.select_direct::<i32, Vec<u8>>(TABLE, r.link_to_value().unwrap()))
        .collect::<Result<Vec<_>>>()?;
    let scanned = t
        .select_forward::<i32, Vec<u8>>(TABLE)?
        .collect::<Result<Vec<_>>>()?;
    let partial = select()?;
    for r in &partial {
        r.get_value_part(3, 5)?;
    }
    let loaded = select()?;
    for r in &loaded {
        r.value_bytes()?;
    }
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut w = e.get_transaction()?;
            for i in 0..10 {
                let n = match i {
                    1 => 8,
                    2 => 9,
                    3 => 13,
                    4 => 0,
                    7 | 8 => 4,
                    9 => 17,
                    _ => 12,
                };
                match i {
                    5 => {
                        w.insert_null(TABLE, i)?;
                    }
                    6 => {
                        w.remove_key(TABLE, i)?;
                    }
                    _ => {
                        w.insert(TABLE, i, vec![i as u8 + 32; n])?;
                    }
                }
            }
            w.commit()
        })
        .join()
        .unwrap()
    })?;
    fn hex(bytes: Option<&[u8]>) -> String {
        match bytes {
            Some([]) => "empty".into(),
            Some(b) => dbreeze::utils::BytesProcessing::to_hex(b).to_ascii_uppercase(),
            None => "null".into(),
        }
    }
    for i in 0..10 {
        let fresh = t.select::<_, Vec<u8>>(TABLE, i as i32)?;
        let same = fresh.exists() && fresh.link_to_value() == old[i].link_to_value();
        println!(
            "moved {i} {} {} {} {} {} {} {} {}",
            flag(same),
            hex(fresh.value_bytes()?),
            hex(old[i].value_bytes()?),
            hex(direct[i].value_bytes()?),
            hex(scanned[i].value_bytes()?),
            hex(partial[i].get_value_part(3, 5)?.as_deref()),
            hex(partial[i].value_bytes()?),
            hex(loaded[i].value_bytes()?)
        );
    }
    Ok(())
}

fn cycle(path: &str, n: i32) -> Result<()> {
    let e = open(path, false)?;
    let barrier = Barrier::new(n as usize);
    let worker = |i: i32| -> Result<i32> {
        let mut t = e.get_transaction()?;
        t.insert(&format!("cycle{n}/{i}"), i, i)?;
        barrier.wait();
        match t.insert(&format!("cycle{n}/{}", (i + 1) % n), n + i, i) {
            Ok(_) => {
                t.commit()?;
                Ok(0)
            }
            Err(e) if e.kind() == std::io::ErrorKind::Deadlock => {
                assert!(t.is_terminated());
                Ok(1)
            }
            Err(e) => Err(e),
        }
    };
    let aborted = thread::scope(|s| {
        let jobs: Vec<_> = (0..n).map(|i| s.spawn(move || worker(i))).collect();
        jobs.into_iter()
            .map(|j| j.join().unwrap())
            .sum::<Result<i32>>()
    })?;
    let t = e.get_transaction()?;
    let mut count = 0;
    for i in 0..n {
        count += t.count(&format!("cycle{n}/{i}"))?
    }
    println!("cycle {n} {aborted} {count}");
    Ok(())
}
fn owner_files(path: &str, phase: &str) -> Result<()> {
    fn write(tx: &mut Transaction<'_>, name: &str, id: i32) -> Result<()> {
        tx.insert(name, id, 11 * id)?;
        tx.insert_table(name, 3u8, 0)?.insert(id, 101 * id)?;
        tx.insert("tail", id, -id)?;
        Ok(())
    }
    let db = open(path, true)?;
    if phase == "seed" {
        let mut seed = db.get_transaction()?;
        seed.synchronize_tables(&["hand*", "tail"])?;
        write(&mut seed, "handoff", 1)?;
        seed.commit()?;
        write(&mut seed, "handoff", 4)?;
        return Ok(());
    }

    let changed = phase == "changed";
    let name = if changed { "saved" } else { "handoff" };
    {
        let read = db.get_transaction()?;
        let rows: i32 = if changed { 2 } else { 1 };
        assert!(
            !db.scheme()
                .if_user_table_exists(if changed { "handoff" } else { "saved" })?
        );
        assert!(!db.scheme().if_user_table_exists("unreserved")?);
        assert_eq!(read.count(name)?, rows as u64 + 1);
        assert_eq!(read.count("tail")?, rows as u64);
        let child = read.select_table(name, 3u8, 0)?;
        for id in 1..=rows {
            assert_eq!(read.select::<_, i32>(name, id)?.value()?, Some(11 * id));
            assert_eq!(child.select::<i32>(id)?, Some(101 * id));
            assert_eq!(read.select::<_, i32>("tail", id)?.value()?, Some(-id));
        }
        assert_eq!(child.select::<i32>(4)?, None);
        assert_eq!(child.select::<i32>(2)?.is_some(), changed);
    }
    if matches!(phase, "initial" | "changed") {
        return Ok(());
    }
    assert_eq!(phase, "edit");
    let mut old = db.get_transaction()?;
    old.synchronize_tables(&["handoff", "tail"])?;
    write(&mut old, "handoff", 4)?;
    assert!(old.insert("unreserved", 1, 1).is_err());
    assert!(old.is_terminated());
    db.scheme().rename_table("handoff", "saved")?;
    let mut next = db.get_transaction()?;
    next.synchronize_tables(&["saved", "tail"])?;
    write(&mut next, "saved", 2)?;
    assert!(old.commit().is_err());
    assert!(old.rollback_net8().is_err());
    drop(old);
    assert_eq!(
        db.scheme().delete_table("saved").unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(
        db.scheme()
            .rename_table("tail", "saved")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    next.commit()
}

fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    // A failed lock implementation must not block the regression suite forever.
    thread::spawn(|| {
        thread::sleep(std::time::Duration::from_secs(30));
        std::process::exit(124)
    });
    if let Some(phase) = std::env::args().nth(2) {
        return owner_files(&path, &phase);
    }
    patterns();
    reservations(&path)?;
    visibility(&path)?;
    repeat(&path)?;
    moved(&path)?;
    cycle(&path, 2)?;
    cycle(&path, 3)
}
