use dbreeze::{Configuration, DBreezeEngine, LockMode, Result, Scan, Transaction, user_tables::*};
use std::{
    sync::{Arc, Barrier, mpsc},
    thread,
    time::Duration,
};

#[test]
fn stale_writer_cannot_finish_or_modify_its_successor() -> Result<()> {
    for disk in [false, true] {
        for commit in [false, true] {
            for rename in [false, true] {
                let path = std::path::PathBuf::from(".artifacts/test").join(format!(
                    "stale-owner-{}-{}-{commit}-{rename}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                let mut db = if disk {
                    DBreezeEngine::open(&path)?
                } else {
                    DBreezeEngine::memory()?
                };
                let table = if rename { "saved" } else { "orders" };
                {
                    let mut old = db.get_transaction()?;
                    old.insert("orders", 1, 11)?;
                    old.commit()?;
                    old.insert("orders", 2, 22)?;
                    assert_eq!(old.select::<_, i32>("orders", 1)?.value()?, Some(11));
                    assert!(old.insert("unreserved", 1, 11).is_err());
                    assert!(old.is_terminated());
                    if rename {
                        db.scheme().rename_table("orders", table)?;
                    }
                    let mut current = db.get_transaction()?;
                    current.insert(table, 3, 33)?;
                    assert!(old.insert(table, 4, 44).is_err());
                    assert!(old.insert("other", 4, 44).is_err());
                    assert!(old.select::<_, i32>("orders", 1).is_err());
                    assert!(old.select::<_, i32>(table, 3).is_err());
                    assert!(old.insert_random_key_sorter(table, 4, 44).is_err());
                    assert!(old.synchronize_tables(&["other"]).is_err());
                    assert!(old.commit().is_err());
                    assert!(old.rollback_net8().is_err());
                    old.rollback();
                    drop(old);
                    assert!(db.get_transaction().is_err());
                    if commit {
                        current.commit()?;
                    } else {
                        current.rollback();
                    }
                }
                if disk {
                    drop(db);
                    db = DBreezeEngine::open(&path)?;
                }
                let read = db.get_transaction()?;
                assert_eq!(read.count(table)?, if commit { 2 } else { 1 });
                assert_eq!(read.select::<_, i32>(table, 1)?.value()?, Some(11));
                assert_eq!(
                    read.select::<_, i32>(table, 3)?.value()?,
                    commit.then_some(33)
                );
                if rename {
                    assert!(!db.scheme().if_user_table_exists("orders")?);
                }
                assert!(!db.scheme().if_user_table_exists("other")?);
            }
        }
    }
    Ok(())
}

fn enable_dirty(t: &mut Transaction<'_>) {
    t.read_visibility_scope_modifier_generate_new_table_for_read = true;
    t.read_visibility_scope_modifier_dirty_read = true;
}

#[test]
fn writer_point_reads_refresh_across_commit_rollback_and_reopen() -> Result<()> {
    for (disk, memory_rule) in [(true, false), (false, false), (true, true), (false, true)] {
        let path = std::path::PathBuf::from(".artifacts/test").join(format!(
            "point-writer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = DBreezeEngine::with_config(Configuration {
            folder: disk.then(|| path.clone()),
            alternative_locations: if memory_rule {
                vec![("*".into(), None)]
            } else {
                Vec::new()
            },
            ..Default::default()
        })?;
        for lazy in [true, false] {
            let name = if lazy { "lazy" } else { "eager" };
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&[name, "side"])?;
            tx.values_lazy_loading_is_on = lazy;
            for key in 0i32..2048 {
                tx.insert(name, key, key + 1)?;
            }
            tx.insert("side", name, "ready")?;
            tx.commit()?;
            for i in 0i32..2048 {
                let key = i * 701 % 2048;
                let row = tx.select::<_, i32>(name, key)?;
                assert_eq!(row.is_value_loaded(), !lazy);
                assert_eq!(row.value()?, Some(key + 1));
            }
            tx.insert(name, 23, 99)?;
            tx.remove_key(name, 42)?;
            assert_eq!(tx.select::<_, i32>(name, 23)?.value()?, Some(99));
            assert!(!tx.select::<_, i32>(name, 42)?.exists());
            for key in [23, 42] {
                assert_eq!(
                    tx.select_with_read_visibility_scope::<_, i32>(name, key)?
                        .value()?,
                    Some(key + 1)
                );
            }
            tx.rollback();
            assert_eq!(tx.select::<_, i32>(name, 23)?.value()?, Some(24));
            assert_eq!(tx.select::<_, i32>(name, 42)?.value()?, Some(43));
            tx.insert(name, 42, 44)?;
            tx.commit()?;
            assert_eq!(tx.select::<_, i32>(name, 42)?.value()?, Some(44));
        }
        let mut tx = db.get_transaction()?;
        for key in ["", "ab", "abc", "cd", "cde"] {
            tx.insert("prefix", key, vec![1u8; 32])?;
        }
        tx.commit()?;
        for key in ["", "ab"] {
            tx.insert("prefix", key, vec![2u8; 513])?;
            assert_eq!(
                tx.select::<_, Vec<u8>>("prefix", key)?.value()?,
                Some(vec![2; 513])
            );
            assert_eq!(
                tx.select_committed::<_, Vec<u8>>("prefix", key)?.value()?,
                Some(vec![1; 32])
            );
        }
        tx.rollback();
        for key in ["", "ab", "abc", "cd", "cde"] {
            assert_eq!(
                tx.select::<_, Vec<u8>>("prefix", key)?.value()?,
                Some(vec![1; 32])
            );
        }
        drop(tx);
        drop(db);
        if disk && !memory_rule {
            let db = DBreezeEngine::open(path)?;
            let tx = db.get_transaction()?;
            for name in ["lazy", "eager"] {
                assert_eq!(tx.count(name)?, 2048);
                assert_eq!(tx.select::<_, i32>(name, 42)?.value()?, Some(44));
            }
        }
    }
    Ok(())
}

#[test]
fn dirty_reader_pins_exact_version_while_writer_rolls_back() -> Result<()> {
    let dir = std::path::PathBuf::from(".artifacts/test").join(format!(
        "dirty-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let db = DBreezeEngine::open(&dir)?;
    thread::scope(|s| -> Result<()> {
        let mut writer = db.get_transaction()?;
        writer.insert("t", 1, vec![1u8; 14000])?;
        writer.commit()?;
        writer.insert("t", 1, vec![2u8; 14000])?;
        writer.insert("t", 2, vec![5u8; 100])?;
        enable_dirty(&mut writer);
        assert_eq!(
            writer
                .select_committed::<_, Vec<u8>>("t", 1)?
                .value()?
                .unwrap(),
            vec![1; 14000]
        );
        assert_eq!(
            writer
                .select_with_read_visibility_scope::<_, Vec<u8>>("t", 1)?
                .value()?
                .unwrap(),
            vec![2; 14000]
        );
        let (ready, wait) = mpsc::channel();
        let (resume, go) = mpsc::channel();
        let engine = &db;
        let reader = s.spawn(move || -> Result<()> {
            let mut reader = engine.get_transaction()?;
            assert_eq!(reader.count("t")?, 1);
            for (fresh, dirty) in [(false, false), (true, false), (false, true)] {
                reader.read_visibility_scope_modifier_generate_new_table_for_read = fresh;
                reader.read_visibility_scope_modifier_dirty_read = dirty;
                assert_eq!(
                    reader
                        .select_with_read_visibility_scope::<_, Vec<u8>>("t", 1)?
                        .value()?
                        .unwrap(),
                    vec![1; 14000]
                );
            }
            enable_dirty(&mut reader);
            let row = reader.select_with_read_visibility_scope::<_, Vec<u8>>("t", 1)?;
            let query = Scan::default().with_read_visibility_scope();
            let scan = reader.scan::<i32, Vec<u8>>("t", query.clone().pin_snapshot())?;
            let mut active = reader.scan::<i32, Vec<u8>>("t", query.clone())?;
            let pending = reader.scan::<i32, Vec<u8>>("t", query)?;
            assert_eq!(active.next().unwrap()?.key, 1);
            assert!(!row.is_value_loaded());
            ready.send(()).unwrap();
            go.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(row.value()?.unwrap(), vec![2; 14000]);
            let items = scan
                .map(|r| r.map(|row| row.key))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(items, [1, 2]);
            assert_eq!(active.next().unwrap()?.key, 2);
            assert!(active.next().is_none());
            let items = pending
                .map(|r| r.map(|row| row.key))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(items, [1]);
            assert_eq!(
                reader
                    .select_with_read_visibility_scope::<_, Vec<u8>>("t", 1)?
                    .value()?
                    .unwrap(),
                vec![4; 14000]
            );
            assert!(
                !reader
                    .select_with_read_visibility_scope::<_, Vec<u8>>("t", 2)?
                    .exists()
            );
            assert_eq!(
                reader.select::<_, Vec<u8>>("t", 1)?.value()?.unwrap(),
                vec![4; 14000]
            );
            Ok(())
        });
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        writer.insert("t", 1, vec![3u8; 14000])?;
        writer.rollback();
        writer.insert("t", 1, vec![4u8; 14000])?;
        writer.commit()?;
        resume.send(()).unwrap();
        reader.join().unwrap()
    })?;
    drop(db);
    let db = DBreezeEngine::open(dir)?;
    let t = db.get_transaction()?;
    assert_eq!(t.verify_table("t")?, 1);
    assert_eq!(
        t.select::<_, Vec<u8>>("t", 1)?.value()?.unwrap(),
        vec![4; 14000]
    );
    Ok(())
}

#[test]
fn dirty_read_nested_while_writer_holds_handle() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    {
        let mut root = t.insert_table("a", "parent", 1)?;
        root.get_table(1, 0)?.insert(42, "visible")?;
        thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut other = db.get_transaction()?;
                enable_dirty(&mut other);
                let parent =
                    other.select_with_read_visibility_scope::<_, Vec<u8>>("a", "parent")?;
                assert_eq!(
                    parent
                        .get_table(1)?
                        .get_table(1, 0)?
                        .select::<String>(42)?
                        .as_deref(),
                    Some("visible")
                );
                assert!(!other.select::<_, Vec<u8>>("a", "parent")?.exists());
                Ok(())
            })
            .join()
            .unwrap()
        })?;
        root.insert(2, "later")?;
    }
    t.rollback();
    assert_eq!(t.count("a")?, 0);
    Ok(())
}

#[test]
fn disjoint_writers_keep_pinned_rows_and_recover_all_commits() -> Result<()> {
    let dir = std::path::PathBuf::from(".artifacts/test").join(format!(
        "overlapping-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let engine = DBreezeEngine::open(&dir)?;
    let db = &engine;
    {
        let mut seed = db.get_transaction()?;
        seed.synchronize_tables(&["left*"])?;
        for id in 0..4 {
            seed.insert(&format!("left{id}"), 1, vec![42u8; 9000])?;
        }
        seed.commit()?;
    }
    let reader = db.get_transaction()?;
    let pinned = (0..4)
        .map(|id| {
            reader
                .select::<i32, Vec<u8>>(&format!("left{id}"), 1)
                .map(|row| row.pin_snapshot())
        })
        .collect::<Result<Vec<_>>>()?;
    let lazy = (0..4)
        .map(|id| reader.select::<i32, Vec<u8>>(&format!("left{id}"), 1))
        .collect::<Result<Vec<_>>>()?;
    let gate = &Barrier::new(4);
    thread::scope(|s| -> Result<()> {
        let workers = (0..4)
            .map(|id| {
                s.spawn(move || -> Result<()> {
                    let a = format!("left{id}");
                    let b = format!("right{id}");
                    gate.wait();
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&[&a, &b])?;
                    for generation in 1..=6 {
                        let next = vec![generation; 9000];
                        tx.insert(&a, 1, next.clone())?;
                        tx.insert(&b, generation, id)?;
                        tx.commit()?;
                        tx.insert(&a, 1, vec![0u8; 9000])?;
                        tx.remove_key(&b, generation)?;
                        tx.rollback();
                        assert_eq!(tx.select::<i32, Vec<u8>>(&a, 1)?.value()?, Some(next));
                    }
                    Ok(())
                })
            })
            .collect::<Vec<_>>();
        for w in workers {
            w.join().unwrap()?;
        }
        Ok(())
    })?;
    for row in pinned {
        assert!(!row.is_value_loaded());
        assert_eq!(row.value()?, Some(vec![42; 9000]));
    }
    for row in lazy {
        assert!(!row.is_value_loaded());
        assert_eq!(row.get_value_part(4080, 50)?, Some(vec![6; 50]));
        assert_eq!(row.value()?, Some(vec![6; 9000]));
    }
    drop(reader);
    drop(engine);
    let reopened = DBreezeEngine::open(dir)?;
    let tx = reopened.get_transaction()?;
    for id in 0..4 {
        let a = format!("left{id}");
        let b = format!("right{id}");
        assert_eq!(tx.count(&a)?, 1);
        assert_eq!(tx.count(&b)?, 6);
        assert_eq!(
            tx.select::<i32, Vec<u8>>(&a, 1)?.value()?,
            Some(vec![6; 9000])
        );
        for generation in 1u8..=6 {
            assert_eq!(tx.select::<_, i32>(&b, generation)?.value()?, Some(id));
        }
    }
    Ok(())
}

#[test]
fn concurrent_cycles_do_not_publish_aborted_changes() -> Result<()> {
    for size in [2, 3, 6] {
        let db = Arc::new(DBreezeEngine::with_config(Configuration {
            notify_ahead_when_write_table_possible_deadlock: false,
            ..Default::default()
        })?);
        let gate = Arc::new(Barrier::new(size));
        let (done, completed) = mpsc::channel();
        let handles = (0..size)
            .map(|id| {
                let db = db.clone();
                let gate = gate.clone();
                let done = done.clone();
                thread::spawn(move || -> Result<()> {
                    let mut tx = db.get_transaction()?;
                    let key = id as i32;
                    tx.insert(&format!("t{id}"), key, 1)?;
                    gate.wait();
                    let result = tx.insert(&format!("t{}", (id + 1) % size), key, 2);
                    if let Err(e) = result {
                        assert_eq!(e.kind(), std::io::ErrorKind::Deadlock);
                        assert!(tx.is_terminated());
                        assert!(tx.commit().is_err());
                        assert!(tx.count(&format!("t{id}")).is_err());
                        done.send(Some(key)).unwrap();
                    } else {
                        tx.commit()?;
                        done.send(None).unwrap();
                    }
                    Ok(())
                })
            })
            .collect::<Vec<_>>();
        drop(done);
        let aborted: Vec<_> = (0..size)
            .filter_map(|_| completed.recv_timeout(Duration::from_secs(10)).unwrap())
            .collect();
        for job in handles {
            job.join().unwrap()?
        }
        assert_eq!(aborted.len(), 1);
        let tx = db.get_transaction()?;
        for id in 0..size {
            let name = format!("t{id}");
            let key = id as i32;
            assert_eq!(
                tx.select::<_, i32>(&name, key)?.value()?,
                (key != aborted[0]).then_some(1)
            );
            let prev = ((id + size - 1) % size) as i32;
            assert_eq!(
                tx.select::<_, i32>(&name, prev)?.value()?,
                (prev != aborted[0]).then_some(2)
            );
        }
    }
    Ok(())
}

#[test]
fn mask_validation_and_shared_sessions() -> Result<()> {
    assert!(user_table_pattern_is_ok("bad#/").is_err());
    assert_eq!(user_table_pattern_is_ok("a#/b#/c*ignored")?, "a#/b#/c*");
    assert!(table_names_contains(&["a#/b#/c*"], "a1/b22/c3/4"));
    assert!(!table_names_intersect(&["users/#/data"], &["users/#/meta"]));
    assert!(table_names_intersect(&["users/#/data"], &["users/a/*"]));
    assert!(!patterns_intersect("users/$", "users/a/b"));
    assert!(!patterns_intersect("users/*", "users/"));
    let db = Arc::new(DBreezeEngine::memory()?);
    let first = db.get_transaction_with_lock(LockMode::Shared, &["a#/b#/c*"])?;
    let (done, wait) = mpsc::channel();
    let db2 = db.clone();
    let second = thread::spawn(move || -> Result<()> {
        let t = db2.get_transaction_with_lock(LockMode::Shared, &["a1/b22/c3/4"])?;
        assert_eq!(t.managed_thread_id, thread::current().id());
        done.send(()).unwrap();
        Ok(())
    });
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(first);
    second.join().unwrap()?;
    let mut tx = db.get_transaction()?;
    assert!(tx.synchronize_tables(&["a#"]).is_err());
    assert!(tx.synchronize_tables(&["valid"]).is_err());
    tx.insert("a", 1, 42)?;
    tx.rollback();
    assert!(tx.insert("b", 2, 1).is_err());
    assert!(tx.is_terminated());
    let mut next = db.get_transaction()?;
    drop(tx);
    next.insert("b", 2, 2)?;
    next.commit()?;
    Ok(())
}

#[test]
fn repeated_reads_follow_commits_while_old_rows_stay_pinned() -> Result<()> {
    for disk in [false, true] {
        let path = std::path::PathBuf::from(".artifacts/test").join(format!(
            "readers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = if disk {
            DBreezeEngine::open(path)?
        } else {
            DBreezeEngine::memory()?
        };
        let engine = &db;
        let rounds = if disk { 12 } else { 1000 };
        let mut writer = engine.get_transaction()?;
        writer.synchronize_tables(&["r*"])?;
        for n in 0..12 {
            writer.insert(&format!("r{n}"), 1, n)?;
        }
        writer.commit()?;
        thread::scope(|s| -> Result<()> {
            let (ready, readers) = mpsc::channel();
            let mut workers = vec![];
            let mut signals = vec![];
            for id in 0..4 {
                let (wake, next) = mpsc::channel();
                signals.push(wake);
                let ready = ready.clone();
                workers.push(s.spawn(move || -> Result<()> {
                    let tx = engine.get_transaction()?;
                    assert!(!tx.select::<_, i32>("recent", 1)?.exists());
                    // Exceed the per-transaction capacity before keeping one
                    // lazy row across the next publication.
                    for n in 0..12 {
                        let name = format!("r{}", (id + n) % 12);
                        assert_eq!(tx.select::<_, i32>(&name, 1)?.value()?, Some((id + n) % 12));
                    }
                    for generation in 1..=rounds {
                        assert_eq!(tx.count("r0")?, 1);
                        let old = tx.select::<_, i32>("r0", 1)?.pin_snapshot();
                        let live = tx.select::<_, i32>("r0", 1)?;
                        assert!(!old.is_value_loaded());
                        ready.send(generation).unwrap();
                        next.recv_timeout(Duration::from_secs(20)).unwrap();
                        assert_eq!(old.value()?, Some(generation - 1));
                        assert_eq!(live.value()?, Some(generation));
                        assert_eq!(tx.select::<_, i32>("r0", 1)?.value()?, Some(generation));
                        assert_eq!(
                            tx.select_committed::<_, i32>("r0", 1)?.value()?,
                            Some(generation)
                        );
                        assert_eq!(tx.select::<_, i32>("recent", 1)?.value()?, Some(1234));
                    }
                    Ok(())
                }));
            }
            drop(ready);
            for generation in 1..=rounds {
                for _ in 0..4 {
                    assert_eq!(
                        readers.recv_timeout(Duration::from_secs(20)).unwrap(),
                        generation
                    );
                }
                writer.insert("r0", 1, -generation)?;
                assert_eq!(
                    writer.select::<_, i32>("r0", 1)?.value()?,
                    Some(-generation)
                );
                assert_eq!(
                    writer.select_committed::<_, i32>("r0", 1)?.value()?,
                    Some(generation - 1)
                );
                writer.rollback();
                assert_eq!(
                    writer.select::<_, i32>("r0", 1)?.value()?,
                    Some(generation - 1)
                );
                if generation == 1 {
                    writer.insert("recent", 1, 1234)?;
                }
                writer.insert("r0", 1, generation)?;
                writer.commit()?;
                for wake in &signals {
                    wake.send(()).unwrap();
                }
            }
            for w in workers {
                w.join().unwrap()?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn owner_fields_do_not_redirect_writes_commit_rollback_or_drop() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for locked in [false, true] {
        let open = |name: &str| {
            if locked {
                db.get_transaction_with_lock(LockMode::Exclusive, &[name])
            } else {
                db.get_transaction()
            }
        };
        let key = i32::from(locked);
        thread::scope(|s| -> Result<()> {
            let mut first = open("first")?;
            first.insert("first", key, 11)?;
            let (send, ready) = mpsc::channel();
            let (release, gate) = mpsc::channel();
            let other = s.spawn(move || -> Result<()> {
                let mut second = open("second")?;
                second.insert("second", key, 22)?;
                send.send((second.managed_thread_id, second.managed_thread_id_net8))
                    .unwrap();
                gate.recv_timeout(Duration::from_secs(10)).unwrap();
                second.commit()
            });
            let (native, number) = ready.recv_timeout(Duration::from_secs(10)).unwrap();
            first.managed_thread_id = native;
            first.managed_thread_id_net8 = number;
            assert_eq!(first.select::<_, i32>("first", key)?.value()?, Some(11));
            first.commit()?;
            first.insert("first", key, 44)?;
            first.rollback_net8()?;
            assert_eq!(first.managed_thread_id_net8, number);
            drop(first);
            release.send(()).unwrap();
            other.join().unwrap()
        })?;
        let mut next = db.get_transaction_with_lock(LockMode::Exclusive, &["first", "second"])?;
        next.managed_thread_id_net8 = -1;
        assert_eq!(next.select::<_, i32>("first", key)?.value()?, Some(11));
        assert_eq!(next.select::<_, i32>("second", key)?.value()?, Some(22));
    }
    Ok(())
}

#[test]
fn session_validates_its_own_inputs_before_publishing() -> Result<()> {
    use dbreeze::{exceptions::DBreezeException, utils::FieldError};
    let db = DBreezeEngine::memory()?;
    for mode in [0, 1] {
        for names in [None, Some(&[Some("x"), None][..])] {
            let e = db
                .get_transaction_with_lock_net8(mode, names)
                .err()
                .unwrap();
            assert_eq!(FieldError::from_io(&e), Some(FieldError::ArgumentNull));
        }
        for invalid in ["", "#", "x#/", "x#bad"] {
            let e = db
                .get_transaction_with_lock_net8(mode, Some(&[Some("x"), Some(invalid)]))
                .err()
                .unwrap();
            assert!(DBreezeException::from_io(&e).is_some());
            assert!(
                db.get_transaction_with_lock(LockMode::Exclusive, &[invalid])
                    .is_err()
            );
        }
        let valid = db.get_transaction_with_lock_net8(
            mode,
            Some(&[Some("users#/name"), Some("a*#"), Some("b$#"), Some("other")]),
        )?;
        thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut next =
                    db.get_transaction_with_lock_net8(mode, Some(&[Some("different")]))?;
                next.insert("different", 1, 1)?;
                next.commit()
            })
            .join()
            .unwrap()
        })?;
        drop(valid);
    }
    for mode in [-1, 2, i32::MAX, i32::MIN] {
        let e = db
            .get_transaction_with_lock_net8(mode, Some(&[]))
            .err()
            .unwrap();
        assert_eq!(
            FieldError::from_io(&e),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    drop(db.get_transaction_with_lock_net8(1, Some(&[]))?);
    Ok(())
}

#[test]
fn clr_session_checks_nested_before_null_and_releases_after_invalid_masks() -> Result<()> {
    use dbreeze::{
        exceptions::{DBreezeErrorCode as Code, DBreezeException},
        utils::FieldError,
    };
    let e = DBreezeEngine::memory()?;
    for (held, requested, expected) in [
        (None, Some("users"), FieldError::NullReference),
        (Some("users"), None, FieldError::NullReference),
        (Some("#"), Some("#"), FieldError::IndexOutOfRange),
    ] {
        let first = e.get_transaction_with_lock_replay_net8(1, Some(&[held]))?;
        let err = e
            .get_transaction_with_lock_replay_net8(1, None)
            .err()
            .unwrap();
        assert_eq!(
            DBreezeException::from_io(&err).unwrap().code,
            Code::NestedTransaction
        );
        thread::scope(|s| {
            s.spawn(|| {
                let error = e
                    .get_transaction_with_lock_replay_net8(1, Some(&[requested]))
                    .err()
                    .unwrap();
                assert_eq!(FieldError::from_io(&error), Some(expected));
                e.get_transaction().map(drop)
            })
            .join()
            .unwrap()
        })?;
        drop(first);
        drop(e.get_transaction_with_lock_replay_net8(0, Some(&[Some("users")]))?);
    }
    Ok(())
}

#[test]
fn clr_list_and_array_have_distinct_null_validation_order() -> Result<()> {
    use dbreeze::{
        exceptions::{DBreezeErrorCode as Code, DBreezeException},
        utils::FieldError,
    };
    let db = DBreezeEngine::memory()?;
    for array in [true, false] {
        let mut tx = db.get_transaction()?;
        let err = if array {
            tx.synchronize_tables_net8(None)
        } else {
            tx.synchronize_tables_list_net8(None)
        }
        .unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
        let next = tx.synchronize_tables(&["records"]);
        if array {
            next?;
        } else {
            let err = next.unwrap_err();
            assert_eq!(
                DBreezeException::from_io(&err).unwrap().code,
                Code::AlreadySynchronized
            );
        }
    }
    for commit in [true, false] {
        let mut tx = db.get_transaction()?;
        tx.insert("records", 1, 2)?;
        if commit {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        let err = tx.synchronize_tables_net8(Some(&[None])).unwrap_err();
        let db_error = DBreezeException::from_io(&err).unwrap();
        assert_eq!(db_error.code, Code::ReserveTables);
        assert!(std::error::Error::source(db_error).is_some());
    }
    Ok(())
}

#[test]
fn managed_id_checks_apply_to_existing_writes_and_drop_releases_the_real_owner() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    let db = DBreezeEngine::memory()?;
    let owner = Transaction::current_managed_thread_id_net8();
    {
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.managed_thread_id_net8, owner);
        tx.insert("records", 1, 2)?;
        tx.replay_owner_fields_net8();
        tx.managed_thread_id_net8 = -1;
        let error = tx.count("records").unwrap_err();
        assert_eq!(
            DBreezeException::from_io(&error).unwrap().code,
            Code::TransactionMissing
        );
        for error in [
            tx.insert("records", 1, 3).unwrap_err(),
            tx.commit().unwrap_err(),
            tx.rollback_net8().unwrap_err(),
            tx.synchronize_tables(&["records"]).unwrap_err(),
        ] {
            assert_eq!(
                DBreezeException::from_io(&error).unwrap().code,
                Code::TransactionWrongThread
            );
        }
        tx.managed_thread_id_net8 = owner;
        assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(2));
        tx.rollback_net8()?;
        let err = tx.synchronize_tables(&["records"]).unwrap_err();
        assert_eq!(
            DBreezeException::from_io(&err).unwrap().code,
            Code::ReserveTables
        );
    }
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records"])?;
        tx.insert("records", 1, 4)?;
        tx.replay_owner_fields_net8();
        tx.managed_thread_id_net8 = i32::MIN;
    }
    let mut next = db.get_transaction()?;
    assert_eq!(next.managed_thread_id_net8, owner);
    next.synchronize_tables(&["records"])?;
    assert_eq!(next.count("records")?, 0);
    Ok(())
}

#[test]
fn changing_an_id_cannot_transfer_write_access_or_unregister_another_session() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    let db = DBreezeEngine::memory()?;
    thread::scope(|s| -> Result<()> {
        let (ready, rx) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let engine = &db;
        let peer = s.spawn(move || -> Result<()> {
            let mut observer = engine.get_transaction()?;
            ready
                .send((observer.managed_thread_id, observer.managed_thread_id_net8))
                .unwrap();
            gate.recv_timeout(Duration::from_secs(10)).unwrap();
            observer.insert("records", 1, 7)?;
            observer.commit()
        });
        let (native, number) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        {
            let mut tx = db.get_transaction()?;
            tx.insert("records", 1, 3)?;
            tx.commit()?;
            tx.insert("records", 1, 5)?;
            tx.replay_owner_fields_net8();
            tx.managed_thread_id = native;
            assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(3));
            tx.managed_thread_id_net8 = number;
            tx.read_visibility_scope_modifier_dirty_read = true;
            assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(5));
            let err = tx.commit().unwrap_err();
            assert_eq!(
                DBreezeException::from_io(&err).unwrap().code,
                Code::TransactionWrongThread
            );
        }
        release.send(()).unwrap();
        peer.join().unwrap()
    })?;
    assert_eq!(
        db.get_transaction()?
            .select::<i32, i32>("records", 1)?
            .value()?,
        Some(7)
    );
    Ok(())
}

#[test]
fn shared_write_guard_checks_the_current_setting_and_preserves_a_prior_commit() -> Result<()> {
    use dbreeze::{
        Net8Configuration, StorageMode,
        exceptions::{DBreezeErrorCode, DBreezeException},
    };
    use std::{error::Error, sync::RwLock};
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    let mut tx = db.get_transaction()?;
    tx.insert("first", 1, 1)?;
    config
        .write()
        .unwrap()
        .notify_ahead_when_write_table_possible_deadlock = false;
    tx.insert("second", 1, 2)?;
    tx.commit()?;
    config
        .write()
        .unwrap()
        .notify_ahead_when_write_table_possible_deadlock = true;
    tx.insert("second", 1, 3)?;
    let error = tx.insert("три", 1, 4).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    let ex = DBreezeException::from_io(&error).unwrap();
    assert_eq!(ex.code, DBreezeErrorCode::RegisterTableWrite);
    assert_eq!(
        ex.source().unwrap().to_string(),
        "Put table \"три\" into tran.SynchronizeTables statement, because it will be modified"
    );
    assert!(tx.is_terminated());
    for result in [tx.commit(), tx.rollback_net8()] {
        assert_eq!(
            DBreezeException::from_io(&result.unwrap_err())
                .unwrap()
                .code,
            DBreezeErrorCode::TransactionMissing
        );
    }
    let next = db.get_transaction()?;
    assert_eq!(next.select::<i32, i32>("second", 1)?.value()?, Some(2));
    assert_eq!(next.count("три")?, 0);
    Ok(())
}
