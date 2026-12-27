use super::*;
use std::{cell::RefCell, path::PathBuf, sync::mpsc, thread, time::Duration};

type Hook = Box<dyn FnOnce() -> Result<()>>;
thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    static QUEUE_HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    static SINGLE_HOOK: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}
pub(super) fn after_single_finish() {
    if let Some(hook) = SINGLE_HOOK.take() {
        hook();
    }
}
pub(super) fn after_queue_prepare() -> Result<()> {
    QUEUE_HOOK.take().map_or(Ok(()), |f| f())
}
pub(super) fn after_prepare() -> Result<()> {
    HOOK.take().map_or(Ok(()), |f| f())
}
const TIMEOUT: Duration = Duration::from_secs(10);
fn folder(case: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    PathBuf::from(".artifacts/test")
        .join(format!("publication-{case}-{}-{stamp}", std::process::id()))
}
fn seed(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, 111)?;
    tx.insert("b", 1, 222)?;
    tx.commit()
}

#[test]
fn skip_only_an_unobserved_intermediate_snapshot() -> Result<()> {
    let path = folder("reader-set");
    let db = DBreezeEngine::open(&path)?;
    let write = |v| -> Result<()> {
        let mut tx = db.get_transaction()?;
        tx.insert("a", [1u8], vec![v; 1_100_000])?;
        tx.commit()
    };
    write(1u8)?;
    let old = db.read_table("a")?;
    write(2)?;
    let detached = {
        let state = db.lock()?;
        let current = &state.tables["a"];
        let draft = Arc::new(current.as_ref().clone());
        assert!(matches!(
            Table::readers(current, &draft),
            Readers::Except(_)
        ));
        let reader = current.clone();
        assert!(matches!(Table::readers(current, &draft), Readers::All));
        drop(reader);
        let draft_reader = draft.clone();
        assert!(matches!(Table::readers(current, &draft), Readers::All));
        drop(draft_reader);
        let detached = current.as_ref().clone();
        assert!(matches!(Table::readers(current, &draft), Readers::All));
        detached
    };
    write(3)?;
    write(4)?;
    assert_eq!(old.get(&[1])?, Some(vec![1; 1_100_000]));
    assert_eq!(detached.get(&[1])?, Some(vec![2; 1_100_000]));
    assert_eq!(db.read_table("a")?.get(&[1])?, Some(vec![4; 1_100_000]));
    drop((old, detached));
    {
        let state = db.lock()?;
        let current = &state.tables["a"];
        let draft = Arc::new(current.as_ref().clone());
        assert!(matches!(Table::readers(current, &draft), Readers::None));
    }
    drop(db);
    std::fs::remove_dir_all(path)
}

#[test]
fn disjoint_local_writers_can_finalize_before_installing_either_version() -> Result<()> {
    let path = folder("single-finalize");
    let db = DBreezeEngine::open(&path)?;
    seed(&db)?;
    let engine = &db;
    thread::scope(|s| -> Result<()> {
        let (ready, paused) = mpsc::channel();
        let (resume, next) = mpsc::channel();
        let first = s.spawn(move || -> Result<()> {
            let mut tx = engine.get_transaction()?;
            tx.insert("a", 1, 333)?;
            SINGLE_HOOK.set(Some(Box::new(move || {
                ready.send(()).unwrap();
                next.recv_timeout(TIMEOUT).unwrap();
            })));
            tx.commit()
        });
        paused.recv_timeout(TIMEOUT).unwrap();
        let (send, received) = mpsc::channel();
        let (start, started) = mpsc::channel();
        let reader = s.spawn(move || -> Result<()> {
            let tx = engine.get_transaction()?;
            start.send(()).unwrap();
            send.send(tx.select::<_, i32>("a", 1)?.value()?).unwrap();
            Ok(())
        });
        started.recv_timeout(TIMEOUT).unwrap();
        let mut second = engine.get_transaction()?;
        second.insert("b", 1, 444)?;
        second.commit()?;
        assert_eq!(second.select::<_, i32>("b", 1)?.value()?, Some(444));
        assert!(engine.lock()?.preparing.contains("a"));
        assert!(matches!(
            received.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        resume.send(()).unwrap();
        first.join().unwrap()?;
        assert_eq!(received.recv_timeout(TIMEOUT).unwrap(), Some(333));
        reader.join().unwrap()
    })?;
    drop(db);
    let db = DBreezeEngine::open(path)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, i32>("a", 1)?.value()?, Some(333));
    assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(444));
    Ok(())
}

#[test]
fn independent_failure_does_not_reverse_a_durable_single_table() -> Result<()> {
    let path = folder("single-error");
    let db = DBreezeEngine::open(&path)?;
    seed(&db)?;
    let engine = &db;
    thread::scope(|s| -> Result<()> {
        let (ready, paused) = mpsc::channel();
        let (resume, next) = mpsc::channel();
        let first = s.spawn(move || -> Result<()> {
            let mut tx = engine.get_transaction()?;
            tx.insert("a", 1, 333)?;
            SINGLE_HOOK.set(Some(Box::new(move || {
                ready.send(()).unwrap();
                next.recv_timeout(TIMEOUT).unwrap();
            })));
            tx.commit()
        });
        paused.recv_timeout(TIMEOUT).unwrap();
        let mut second = engine.get_transaction()?;
        second.insert("b", 1, 444)?;
        HOOK.set(Some(Box::new(|| {
            Err(std::io::Error::other("failed preparation"))
        })));
        assert_eq!(
            second.commit().unwrap_err().to_string(),
            "failed preparation"
        );
        assert!(!engine.is_operable());
        resume.send(()).unwrap();
        first.join().unwrap()?;
        assert!(!engine.is_operable());
        Ok(())
    })?;
    drop(db);
    let db = DBreezeEngine::open(path)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, i32>("a", 1)?.value()?, Some(333));
    assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(222));
    Ok(())
}

#[test]
fn journal_participation_follows_open_writers_across_cycles() -> Result<()> {
    for rollback in [false, true] {
        for action in ["reserve", "missing", "edit", "policy", "donor"] {
            let path = folder("writer-cycles");
            let db = DBreezeEngine::open(&path)?;
            seed(&db)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["a", "b"])?;
            match action {
                "reserve" => {}
                "missing" => assert!(!tx.remove_key("a", 9)?),
                "edit" => {
                    tx.insert("a", 1, 333)?;
                }
                "policy" => tx.technical_set_table_overwrite_is_not_allowed("a")?,
                "donor" => {
                    assert!(!tx.remove_key("a", 9)?);
                    tx.commit()?;
                    tx.restore_table_from_the_other_file("b", crate::TableSource::Table("a"))?;
                    assert!(!tx.select::<i32, i32>("a", 1)?.exists());
                }
                _ => unreachable!(),
            }
            if rollback {
                tx.rollback();
            } else {
                tx.commit()?;
            }
            let before = db.lock()?.journal_number;
            tx.insert("b", 1, 777)?;
            tx.commit()?;
            let group = matches!(action, "missing" | "edit" | "policy");
            assert_eq!(
                db.lock()?.journal_number,
                before + u64::from(group),
                "{action} rollback={rollback}"
            );
            assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(777));
            let original = match (action, rollback) {
                ("donor", _) => None,
                ("edit", false) => Some(333),
                _ => Some(111),
            };
            assert_eq!(tx.select::<i32, i32>("a", 1)?.value()?, original);
        }
    }
    Ok(())
}

#[test]
fn unrelated_commit_finishes_while_participants_are_prepared() -> Result<()> {
    let path = folder("overlap");
    let db = DBreezeEngine::open(&path)?;
    seed(&db)?;
    let engine = &db;
    thread::scope(|s| -> Result<()> {
        let (ready, paused) = mpsc::channel();
        let (resume, next) = mpsc::channel();
        let first = s.spawn(move || -> Result<()> {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&["a", "b"])?;
            tx.insert("a", 1, 333)?;
            tx.insert("b", 1, 444)?;
            HOOK.set(Some(Box::new(move || {
                ready.send(()).unwrap();
                next.recv_timeout(TIMEOUT)
                    .expect("independent publication blocked");
                Ok(())
            })));
            tx.commit()
        });
        paused.recv_timeout(TIMEOUT).unwrap();
        let (start, started) = mpsc::channel();
        let (send, received) = mpsc::channel();
        let reader = s.spawn(move || -> Result<()> {
            let mut tx = engine.get_transaction()?;
            tx.read_visibility_scope_modifier_generate_new_table_for_read = true;
            tx.read_visibility_scope_modifier_dirty_read = true;
            start.send(()).unwrap();
            let a = tx
                .select_with_read_visibility_scope::<_, i32>("a", 1)?
                .value()?;
            let b = tx.select_committed::<_, i32>("b", 1)?.value()?;
            send.send((a, b)).unwrap();
            Ok(())
        });
        started.recv_timeout(TIMEOUT).unwrap();
        assert!(matches!(
            received.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let mut independent = engine.get_transaction()?;
        independent.synchronize_tables(&["c", "d"])?;
        independent.insert("c", 1, 555)?;
        independent.insert("d", 1, 666)?;
        independent.commit()?;
        assert_eq!(independent.select::<_, i32>("d", 1)?.value()?, Some(666));
        assert!(received.try_recv().is_err());
        resume.send(()).unwrap();
        first.join().unwrap()?;
        assert_eq!(
            received.recv_timeout(TIMEOUT).unwrap(),
            (Some(333), Some(444))
        );
        reader.join().unwrap()?;
        Ok(())
    })?;
    drop(db);
    let reopened = DBreezeEngine::open(&path)?;
    let t = reopened.get_transaction()?;
    for (name, value) in [("a", 333), ("b", 444), ("c", 555), ("d", 666)] {
        assert_eq!(t.select::<_, i32>(name, 1)?.value()?, Some(value));
    }
    Ok(())
}

#[test]
fn rejected_wabi_group_can_retry_in_the_same_transaction() -> Result<()> {
    use crate::{
        Configuration,
        remote::{Remote, RemoteTablesHandler},
    };
    for mode in ["memory", "disk", "remote"] {
        for prepared in [false, true] {
            let path = folder("wabi-abort");
            let open = || match mode {
                "memory" => DBreezeEngine::memory(),
                "disk" => DBreezeEngine::open(&path),
                _ => DBreezeEngine::with_config(Configuration {
                    folder: Some("tenant".into()),
                    remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&path)?))),
                    ..Default::default()
                }),
            };
            let db = open()?;
            let peer = "DBreeze.TextIndexer";
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["docs", peer])?;
                tx.text_insert("docs", &[1], "", "red")?;
                tx.insert(peer, 1, 1)?;
                tx.commit()?;
                use crate::Encode;
                let old = db.read_table(peer)?;
                tx.text_insert_deferred("docs", &[1], "", "blue")?;
                tx.insert(peer, 1, 2)?;
                tx.insert(peer, 2, vec![7u8; 100_000])?;
                if prepared {
                    QUEUE_HOOK.set(Some(Box::new(|| {
                        Err(std::io::Error::other("queue prepared"))
                    })));
                    assert_eq!(tx.commit().unwrap_err().to_string(), "queue prepared");
                } else {
                    let saved = db.lock()?.indexer.replace_sequence(i64::MAX);
                    assert!(
                        tx.commit()
                            .unwrap_err()
                            .to_string()
                            .contains("sequence exhausted")
                    );
                    db.lock()?.indexer.replace_sequence(saved);
                }
                assert!(db.is_operable());
                tx.commit()?;
                assert_eq!(db.pending_index_tasks()?, 0);
                assert_eq!(tx.select::<_, i32>(peer, 1)?.value()?, Some(1));
                assert_eq!(tx.count(peer)?, 1);
                assert_eq!(
                    tx.text_search("docs", "", "red", false)?
                        .document_ids()
                        .count(),
                    1
                );
                tx.text_insert_deferred("docs", &[1], "", "green")?;
                tx.insert(peer, 1, 3)?;
                tx.insert(peer, 2, vec![9u8; 85_000])?;
                tx.commit()?;
                tx.commit()?;
                let old_record = old.lookup(&1i32.encode()?)?.unwrap();
                assert_eq!(old.value(old_record)?, Some(1i32.encode()?));
            }
            db.wait_for_text_indexing()?;
            let verify = |db: &DBreezeEngine| -> Result<()> {
                assert_eq!(db.pending_index_tasks()?, 0);
                let tx = db.get_transaction()?;
                assert_eq!(tx.select::<_, i32>(peer, 1)?.value()?, Some(3));
                assert_eq!(
                    tx.select::<_, Vec<u8>>(peer, 2)?.value()?,
                    Some(vec![9; 85_000])
                );
                for (word, count) in [("red", 0), ("blue", 0), ("green", 1)] {
                    assert_eq!(
                        tx.text_search("docs", "", word, false)?
                            .document_ids()
                            .count(),
                        count
                    );
                }
                Ok(())
            };
            verify(&db)?;
            drop(db);
            if mode != "memory" {
                verify(&open()?)?;
            }
        }
    }
    Ok(())
}

#[test]
fn failed_preparation_rolls_back_before_waking_readers_but_panics_require_recovery() -> Result<()> {
    for panic in [false, true] {
        let path = folder("failure");
        let db = DBreezeEngine::open(&path)?;
        seed(&db)?;
        let engine = &db;
        thread::scope(|s| -> Result<()> {
            let (ready, paused) = mpsc::channel();
            let (resume, next) = mpsc::channel();
            let writer = s.spawn(move || -> Result<()> {
                let mut tx = engine.get_transaction()?;
                tx.synchronize_tables(&["a", "b"])?;
                tx.insert("a", 1, 333)?;
                tx.insert("b", 1, 444)?;
                HOOK.set(Some(Box::new(move || {
                    ready.send(()).unwrap();
                    next.recv_timeout(TIMEOUT).unwrap();
                    if panic {
                        panic!("simulated panic after prepare")
                    }
                    Err(std::io::Error::other("simulated failure after prepare"))
                })));
                tx.commit()
            });
            paused.recv_timeout(TIMEOUT).unwrap();
            let (start, started) = mpsc::channel();
            let (send, received) = mpsc::channel();
            let reader = s.spawn(move || -> Result<()> {
                let tx = engine.get_transaction()?;
                start.send(()).unwrap();
                send.send(tx.count("a")).unwrap();
                Ok(())
            });
            started.recv_timeout(TIMEOUT).unwrap();
            assert!(matches!(
                received.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            resume.send(()).unwrap();
            if panic {
                assert!(writer.join().is_err());
            } else {
                assert_eq!(
                    writer.join().unwrap().unwrap_err().to_string(),
                    "simulated failure after prepare"
                );
            }
            let count = received.recv_timeout(TIMEOUT).unwrap();
            if panic {
                assert!(count.is_err());
            } else {
                assert_eq!(count?, 1);
            }
            reader.join().unwrap()?;
            assert_eq!(db.is_operable(), !panic);
            Ok(())
        })?;
        drop(db);
        let restored = DBreezeEngine::open(&path)?;
        let t = restored.get_transaction()?;
        assert_eq!(t.select::<_, i32>("a", 1)?.value()?, Some(111));
        assert_eq!(t.select::<_, i32>("b", 1)?.value()?, Some(222));
    }
    Ok(())
}

// A child exits at a precise point in the second transaction, leaving both
// prepared participants of the first transaction without a journal decision.
#[cfg(feature = "crash-tests")]
#[test]
fn recover_overlapping_writers() -> Result<()> {
    use std::{
        env, fs,
        process::{self, Command},
    };
    const TABLES: [&str; 4] = ["a", "b", "c", "d"];
    if let Some(dir) = env::var_os("DBREEZE_OVERLAP_CHILD") {
        let path = PathBuf::from(dir);
        assert!(path.starts_with(".artifacts/test"));
        let phase = env::var("DBREEZE_CRASH_AT").unwrap();
        let db = DBreezeEngine::open(path)?;
        let engine = &db;
        let (ready, paused) = mpsc::channel();
        let (_hold, wait) = mpsc::channel::<()>();
        thread::scope(|s| -> Result<()> {
            s.spawn(move || {
                let mut tx = engine.get_transaction().unwrap();
                tx.synchronize_tables(&["a", "b"]).unwrap();
                tx.insert("a", 1, 101).unwrap();
                tx.insert("b", 1, 102).unwrap();
                HOOK.set(Some(Box::new(move || {
                    ready.send(()).unwrap();
                    wait.recv_timeout(TIMEOUT).expect("missed simulated crash");
                    unreachable!()
                })));
                tx.commit().unwrap();
            });
            paused.recv_timeout(TIMEOUT).unwrap();
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&["c", "d"])?;
            tx.insert("c", 1, 103)?;
            tx.insert("d", 1, 104)?;
            if phase == "both-prepared" {
                HOOK.set(Some(Box::new(|| process::exit(86))));
            }
            tx.commit()?;
            assert_eq!(phase, "complete");
            process::exit(86)
        })?;
        unreachable!()
    }
    for (phase, pending) in [
        ("both-prepared", 4),
        ("journal", 4),
        ("finalized", 3),
        ("complete", 2),
    ] {
        let path = folder(phase);
        {
            let db = DBreezeEngine::open(&path)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&TABLES)?;
            for (i, name) in TABLES.iter().enumerate() {
                tx.insert(name, 1, 1 + i as i32)?;
            }
            tx.commit()?;
        }
        let status = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "engine::publication::tests::recover_overlapping_writers",
                "--nocapture",
            ])
            .env("DBREEZE_OVERLAP_CHILD", &path)
            .env("DBREEZE_CRASH_AT", phase)
            .status()?;
        assert_eq!(status.code(), Some(86), "{phase}");
        let mut count = 0;
        for i in 1..=4 {
            let marker = fs::read(path.join(format!("1000000{i}.rhp")))?;
            assert_eq!(marker.len(), 8);
            let active = marker.as_slice() != i64::MIN.to_be_bytes();
            assert_eq!(
                active,
                i <= 2 || pending == 4 || (pending == 3 && i == 4),
                "participant {i} at {phase}"
            );
            count += usize::from(active);
        }
        assert_eq!(count, pending);
        let committed = phase != "both-prepared";
        if let Some(oracle) = env::var_os("DBREEZE_OVERLAP_ORACLE") {
            let action = if committed {
                "overlap-new"
            } else {
                "overlap-old"
            };
            let status = Command::new("dotnet")
                .arg(oracle)
                .args(["journal", action])
                .arg(&path)
                .status()?;
            assert!(status.success(), "{phase}");
        }
        let reopened = DBreezeEngine::open(&path)?;
        let tx = reopened.get_transaction()?;
        for (i, name) in TABLES.iter().enumerate() {
            let value = i as i32 + 1 + if committed && i >= 2 { 100 } else { 0 };
            assert_eq!(tx.count(name)?, 1);
            assert_eq!(
                tx.select::<_, i32>(name, 1)?.value()?,
                Some(value),
                "{phase} {name}"
            );
        }
        println!("PASS overlap {phase} {pending} prepared");
    }
    Ok(())
}

// The gate may only be held while taking a strong reference. In
// particular, the second read must not wait for the state mutex.
#[test]
fn hot_reads_do_not_need_the_state_mutex() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    seed(&db)?;
    thread::scope(|s| -> Result<()> {
        let (ready, paused) = mpsc::channel();
        let (resume, next) = mpsc::channel();
        let (send, received) = mpsc::channel();
        let engine = &db;
        let reader = s.spawn(move || -> Result<()> {
            let tx = engine.get_transaction()?;
            assert_eq!(tx.count("a")?, 1);
            assert_eq!(tx.count("b")?, 1);
            ready.send(()).unwrap();
            next.recv_timeout(TIMEOUT).unwrap();
            let a = tx.select::<_, i32>("a", 1)?.value()?;
            let b = tx.select_committed::<_, i32>("b", 1)?.value()?;
            send.send((a, b)).unwrap();
            Ok(())
        });
        paused.recv_timeout(TIMEOUT).unwrap();
        let guard = db.lock()?;
        resume.send(()).unwrap();
        let result = received.recv_timeout(TIMEOUT);
        drop(guard);
        assert_eq!(result.unwrap(), (Some(111), Some(222)));
        reader.join().unwrap()
    })
}

#[test]
fn publication_invalidates_warm_reads_before_page_reuse() -> Result<()> {
    for fail in [false, true] {
        let path = folder("warm");
        let db = DBreezeEngine::open(path)?;
        seed(&db)?;
        {
            let mut t = db.get_transaction()?;
            t.insert("other", 1, 555)?;
            t.commit()?;
        }
        let engine = &db;
        thread::scope(|s| -> Result<()> {
            let (ready, paused) = mpsc::channel();
            let (resume, next) = mpsc::channel();
            let (warm, warmed) = mpsc::channel();
            let (start, begin) = mpsc::channel();
            let (send, received) = mpsc::channel();
            let reader = s.spawn(move || -> Result<()> {
                let t = engine.get_transaction()?;
                // Only a is pinned. b is eligible for in-place writes.
                assert_eq!(t.count("a")?, 1);
                let old = t.select::<_, i32>("a", 1)?.pin_snapshot();
                assert!(!old.is_value_loaded());
                assert_eq!(t.select_committed::<_, i32>("b", 1)?.value()?, Some(222));
                warm.send(()).unwrap();
                begin.recv_timeout(TIMEOUT).unwrap();
                let b = t.select_committed::<_, i32>("b", 1).and_then(|r| r.value());
                send.send(b).unwrap();
                assert_eq!(old.value()?, Some(111));
                assert_eq!(
                    t.select::<_, i32>("a", 1)?.value()?,
                    Some(if fail { 111 } else { 333 })
                );
                Ok(())
            });
            warmed.recv_timeout(TIMEOUT).unwrap();
            let writer = s.spawn(move || -> Result<()> {
                let mut tx = engine.get_transaction()?;
                tx.synchronize_tables(&["a", "b"])?;
                tx.insert("a", 1, 333)?;
                tx.insert("b", 1, 444)?;
                HOOK.set(Some(Box::new(move || {
                    ready.send(()).unwrap();
                    next.recv_timeout(TIMEOUT).unwrap();
                    if fail {
                        return Err(std::io::Error::other("failure during hot read"));
                    }
                    Ok(())
                })));
                tx.commit()
            });
            paused.recv_timeout(TIMEOUT).unwrap();
            // The unrelated table remains available during preparation.
            // A successful rollback must keep it available too.
            let unrelated = engine.get_transaction()?;
            assert_eq!(unrelated.count("other")?, 1);
            start.send(()).unwrap();
            assert!(matches!(
                received.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            resume.send(()).unwrap();
            let result = writer.join().unwrap();
            let b = received.recv_timeout(TIMEOUT).unwrap();
            if fail {
                assert_eq!(result.unwrap_err().to_string(), "failure during hot read");
                assert_eq!(b?, Some(222));
                assert_eq!(unrelated.count("other")?, 1);
            } else {
                result?;
                assert_eq!(b?, Some(444));
                assert_eq!(unrelated.count("other")?, 1);
            }
            reader.join().unwrap()
        })?;
    }
    Ok(())
}

#[test]
fn an_old_address_waits_for_a_subsequent_publication() -> Result<()> {
    let db = DBreezeEngine::open(folder("later"))?;
    seed(&db)?;
    let t = db.get_transaction()?;
    let old = t.select::<_, i32>("a", 1)?;
    let loaded = t.select::<_, i32>("a", 1)?;
    let engine = &db;
    thread::scope(|s| -> Result<()> {
        s.spawn(|| -> Result<()> {
            let mut w = engine.get_transaction()?;
            w.insert("a", 1, 333)?;
            w.commit()
        })
        .join()
        .unwrap()?;
        assert_eq!(loaded.value()?, Some(333));
        assert_eq!(
            old.get_value_from(0)?,
            Some(crate::Encode::encode(&333_i32)?)
        );
        assert!(!old.is_value_loaded());
        let (ready, paused) = mpsc::channel();
        let (resume, next) = mpsc::channel();
        let writer = s.spawn(move || -> Result<()> {
            let mut w = engine.get_transaction()?;
            w.insert("a", 1, 555)?;
            HOOK.set(Some(Box::new(move || {
                ready.send(()).unwrap();
                next.recv_timeout(TIMEOUT).unwrap();
                Ok(())
            })));
            w.commit()
        });
        paused.recv_timeout(TIMEOUT).unwrap();
        let (send, received) = mpsc::channel();
        let (start, started) = mpsc::channel();
        let row = &old;
        let reader = s.spawn(move || {
            start.send(()).unwrap();
            send.send(row.value()).unwrap();
        });
        started.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(loaded.value()?, Some(333));
        assert!(matches!(
            received.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        resume.send(()).unwrap();
        writer.join().unwrap()?;
        assert_eq!(received.recv_timeout(TIMEOUT).unwrap()?, Some(555));
        reader.join().unwrap();
        assert_eq!(old.value()?, Some(555));
        assert_eq!(
            old.get_value_part(0, 4)?,
            Some(crate::Encode::encode(&555_i32)?)
        );
        Ok(())
    })
}

#[test]
fn observing_status_never_waits_for_storage_or_its_callbacks() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let status = db.status();
    let state = db.state.lock().unwrap();
    thread::scope(|s| {
        let (send, received) = mpsc::channel();
        let (db, status) = (&db, &status);
        s.spawn(move || {
            send.send((
                status.is_operable(),
                status.disposed(),
                status.db_is_operable_reason(),
                db.is_operable(),
                db.db_is_operable_reason(),
            ))
            .unwrap();
        });
        let result = received.recv_timeout(TIMEOUT);
        drop(state);
        assert_eq!(result.unwrap(), (true, false, "", true, ""));
    });
    let _worker_state = db.state.clone();
    drop(db);
    assert!(status.disposed());
    assert_eq!(status.db_is_operable_reason(), "DBreezeEngine.Dispose");
    Ok(())
}

#[test]
fn observer_reports_poison_until_disposal() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let observer = db.status();
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = db.state.lock().unwrap();
        panic!("storage callback");
    }));
    assert!(poisoned.is_err());
    assert!(!db.is_operable());
    assert_eq!(observer.db_is_operable_reason(), "engine poisoned");
    drop(db);
    assert!(observer.disposed());
    assert_eq!(observer.db_is_operable_reason(), "DBreezeEngine.Dispose");
    Ok(())
}

#[test]
fn failure_wakes_waiters_and_keeps_first_diagnostic() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let status = db.status();
    thread::scope(|s| {
        let (send, waiting) = mpsc::channel();
        let db = &db;
        let waiter = s.spawn(move || {
            let state = db.state.lock().unwrap();
            send.send(()).unwrap();
            let (state, result) = db
                .health
                .changed
                .wait_timeout_while(state, TIMEOUT, |s| !s.failed())
                .unwrap();
            assert!(!result.timed_out());
            assert!(state.ensure_operable().is_err());
        });
        waiting.recv_timeout(TIMEOUT).unwrap();
        let mut state = db.state.lock().unwrap();
        state.fail("failed participant");
        state.fail("cleanup");
        drop(state);
        waiter.join().unwrap();
    });
    assert_eq!(status.db_is_operable_reason(), "failed participant");
    Ok(())
}
