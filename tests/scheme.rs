use dbreeze::{
    Configuration, DBreezeEngine, Result, Scheme, StorageMode,
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
};
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};
fn dir() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "scheme-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn seed(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b", "other"])?;
    tx.insert("a", 1, 100)?;
    tx.insert("b", 2, 200)?;
    tx.insert("other", 1, 42)?;
    tx.commit()
}

#[test]
fn schema_number_follows_registration_without_opening_a_file() -> Result<()> {
    use dbreeze::{
        Net8Configuration,
        liana_trie::LTrie,
        storage::{StorageLayer, TrieSettings},
    };
    use std::sync::{Arc, RwLock};
    let root = dir();
    let home = root.join("db");
    let options = |path| Net8Configuration {
        dbreeze_data_folder_name: Some(home.clone()),
        alternative_tables_locations: Some(vec![("заказы-甲".into(), Some(path))]),
        ..Default::default()
    };
    let alt = root.join("alt");
    {
        let db = DBreezeEngine::with_config_net8(Some(&options(alt.clone())))?;
        let mut tx = db.get_transaction()?;
        tx.insert("заказы-甲", 1, 11)?;
        tx.commit()?;
    }
    let wrong = root.join("unrelated");
    {
        let cfg = Arc::new(RwLock::new(options(wrong.clone())));
        let db = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))?;
        let scheme = db.scheme();
        assert_eq!(scheme.try_get_table_number("заказы-甲")?, Some(10000001));
        assert!(!wrong.exists());
        *cfg.write().unwrap() = options(alt.clone());
        assert_eq!(
            db.get_transaction()?
                .select::<i32, i32>("заказы-甲", 1)?
                .value()?,
            Some(11)
        );
        scheme.delete_table("заказы-甲")?;
        assert_eq!(scheme.try_get_table_number("заказы-甲")?, None);
        let mut tx = db.get_transaction()?;
        tx.insert("заказы-甲", 1, 22)?;
        tx.commit()?;
        assert_eq!(scheme.try_get_table_number("заказы-甲")?, Some(10000002));
    }
    {
        let mut tree = LTrie::new(StorageLayer::new(
            home.join("_DBreezeSchema"),
            TrieSettings::default(),
            Configuration {
                folder: Some(home.clone()),
                ..Default::default()
            },
        )?)?;
        tree.add(b"@utshort", Some(&[0; 9]), false)?;
        tree.add(b"@utunknown", Some(&[0; 10]), false)?;
        tree.commit()?;
    }
    let db = DBreezeEngine::open(&home)?;
    let mut scheme = db.scheme();
    assert_eq!(scheme.try_get_table_number("forgotten")?, None);
    for bad in ["", "a*", "short", "unknown", &"я".repeat(32767)] {
        assert!(scheme.try_get_table_number(bad).is_err());
    }
    scheme.dispose();
    assert!(scheme.try_get_table_number("заказы-甲").is_err());
    Ok(())
}

#[test]
fn concurrent_rename_never_reassigns_the_schema_number() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("a", 1, 11)?;
        tx.commit()?;
    }
    thread::scope(|scope| -> Result<()> {
        let reader = scope.spawn(|| -> Result<()> {
            let scheme = db.scheme();
            for i in 0..2048 {
                let n = scheme.try_get_table_number(["a", "b"][i % 2])?;
                assert!(matches!(n, None | Some(10000001)));
            }
            Ok(())
        });
        for _ in 0..32 {
            db.scheme().rename_table("a", "b")?;
            db.scheme().rename_table("b", "a")?;
        }
        reader.join().unwrap()
    })?;
    assert_eq!(db.scheme().try_get_table_number("a")?, Some(10000001));
    Ok(())
}

#[test]
fn replacing_a_remote_table_retires_the_backup_number_but_preserves_server_files() -> Result<()> {
    use dbreeze::{
        backup::{Backup, restore},
        remote::{Remote, RemoteTablesHandler},
    };
    use std::sync::Arc;
    let base = dir();
    let server = base.join("server");
    let archive = base.join("archive");
    let backup = Backup::new(&archive)?;
    {
        let config = Configuration {
            folder: Some("remote".into()),
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&server)?))),
            backup: Some(backup.clone()),
            ..Default::default()
        };
        let e = DBreezeEngine::with_config(config)?;
        seed(&e)?;
        assert!(server.join("remote/10000002").is_file());
        e.scheme().rename_table("a", "b")?;
    }
    backup.dispose()?;
    let out = base.join("out");
    restore(&archive, &out)?;
    for (folder, retained) in [(out, false), (server.join("remote"), true)] {
        for suffix in ["", ".rol", ".rhp"] {
            assert_eq!(folder.join(format!("10000002{suffix}")).is_file(), retained);
        }
        let db = DBreezeEngine::open(folder)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.count("a")?, 0);
        assert_eq!(tx.count("b")?, 1);
        assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(100));
        assert_eq!(tx.select::<_, i32>("other", 1)?.value()?, Some(42));
    }
    Ok(())
}

#[test]
fn memory_metadata_never_targets_real_files() -> Result<()> {
    use std::fs;
    let path = dir();
    fs::create_dir_all(&path)?;
    let names = ["10000001", "10000002", "10000003", "10000004"];
    for name in names {
        for ext in ["", ".rol", ".rhp"] {
            fs::write(path.join(format!("{name}{ext}")), b"unrelated")?;
        }
    }
    let mut config = Configuration {
        folder: Some(path.clone()),
        alternative_locations: vec![("mem/*".into(), None)],
        ..Default::default()
    };
    config.set_storage(StorageMode::Memory)?;
    let e = DBreezeEngine::with_config(config)?;
    seed(&e)?;
    {
        let mut tx = e.get_transaction()?;
        tx.insert("mem/table", 1, "memory")?;
        tx.commit()?;
    }
    let s = Scheme::new(&e);
    assert_eq!(
        s.get_table_path_from_table_name("a")?,
        Some(path.join(names[0]))
    );
    assert_eq!(
        s.get_table_path_from_table_name("mem/table")?,
        Some("MEMORY".into())
    );
    assert_eq!(s.get_physical_table_path("a")?, None);
    assert_eq!(s.get_physical_table_path("mem/table")?, None);
    s.rename_table("a", "b")?;
    s.rename_table("b", "mem/table")?;
    s.delete_table("mem/table")?;
    s.delete_table("other")?;
    assert!(s.get_user_table_names_starting_with("")?.is_empty());
    drop(e);
    for name in names {
        for ext in ["", ".rol", ".rhp"] {
            assert_eq!(fs::read(path.join(format!("{name}{ext}")))?, b"unrelated");
        }
    }
    let e = DBreezeEngine::memory()?;
    seed(&e)?;
    assert_eq!(
        e.scheme().get_table_path_from_table_name("a")?,
        Some("10000001".into())
    );
    Ok(())
}
#[test]
fn existing_destination_is_preserved_on_conditional_rename() -> Result<()> {
    let path = dir();
    let db = DBreezeEngine::open(&path)?;
    seed(&db)?;
    let s = db.scheme();
    s.rename_table("a", "a")?;
    s.rename_table("missing", "b")?;
    s.rename_table("", "")?;
    s.delete_table("missing")?;
    let error = s.rename_table_if_absent("a", "b").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(
        DBreezeException::from_io(&error).unwrap().code,
        Code::SchemeRenameTable
    );
    assert_eq!(
        s.get_user_table_names_starting_with("")?,
        ["a", "b", "other"]
    );
    let old = s.get_physical_table_path("a")?.unwrap();
    let to = s.get_physical_table_path("b")?.unwrap();
    drop(db);
    let db = DBreezeEngine::open(&path)?;
    {
        let t = db.get_transaction()?;
        assert_eq!(t.select::<_, i32>("b", 2)?.value()?, Some(200));
    }
    let s = db.scheme();
    s.rename_table("a", "b")?;
    assert_eq!(s.get_physical_table_path("b")?, Some(old.clone()));
    assert!(
        !to.exists() && !to.with_extension("rol").exists() && !to.with_extension("rhp").exists()
    );
    s.rename_table_if_absent("b", "c")?;
    drop(db);
    let db = DBreezeEngine::open(&path)?;
    let s = db.scheme();
    assert_eq!(s.get_user_table_names_starting_with("")?, ["c", "other"]);
    assert_eq!(s.get_physical_table_path("c")?, Some(old));
    let t = db.get_transaction()?;
    assert_eq!(t.select::<_, i32>("c", 1)?.value()?, Some(100));
    assert_eq!(t.count("c")?, 1);
    Ok(())
}
#[test]
fn rename_waits_for_active_source_and_preserves_a_pinned_row() -> Result<()> {
    let db = DBreezeEngine::open(dir())?;
    seed(&db)?;
    let e = &db;
    thread::scope(|s| -> Result<()> {
        let mut tx = e.get_transaction()?;
        let row = tx.select::<_, i32>("a", 1)?;
        let (ready, start) = mpsc::channel();
        let (send, done) = mpsc::channel();
        let worker = s.spawn(move || {
            ready.send(()).unwrap();
            send.send(e.scheme().rename_table("a", "b")).unwrap();
        });
        start.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            done.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert_eq!(row.value()?, Some(100));
        drop(row);
        tx.rollback();
        assert_eq!(
            e.scheme().delete_table("a").unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(done.try_recv().is_err());
        e.scheme().rename_table("other", "moved")?;
        drop(tx);
        done.recv_timeout(Duration::from_secs(10)).unwrap()?;
        worker.join().unwrap();
        Ok(())
    })?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(100));
    assert_eq!(tx.select::<_, i32>("moved", 1)?.value()?, Some(42));
    Ok(())
}
#[test]
fn cross_route_error_does_not_touch_either_table() -> Result<()> {
    let path = dir();
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(path.clone()),
        alternative_locations: vec![("b".into(), None), ("other".into(), Some(path.join("alt")))],
        ..Default::default()
    })?;
    seed(&db)?;
    let s = db.scheme();
    for new in ["b", "other"] {
        s.rename_table("missing", new)?;
        let err = s.rename_table("a", new).unwrap_err();
        assert_eq!(err.to_string(), "User table \"a\" rename failed!");
        let exception = DBreezeException::from_io(&err).unwrap();
        assert_eq!(exception.code, Code::SchemeRenameTable);
        assert!(std::error::Error::source(exception).is_some());
    }
    let tx = db.get_transaction()?;
    for (name, k, v) in [("a", 1, 100), ("b", 2, 200), ("other", 1, 42)] {
        assert_eq!(tx.select::<_, i32>(name, k)?.value()?, Some(v));
    }
    Ok(())
}

#[test]
fn unicode_case_in_alternative_directory_obeys_host_rules() -> Result<()> {
    let path = dir();
    let config = Configuration {
        folder: Some(path.clone()),
        alternative_locations: vec![
            ("a".into(), Some(path.join("КАТАЛОГ"))),
            ("b".into(), Some(path.join("каталог"))),
        ],
        ..Default::default()
    };
    let engine = DBreezeEngine::with_config(config)?;
    {
        let mut tx = engine.get_transaction()?;
        tx.insert("a", 1, 77)?;
        tx.commit()?;
    }
    let change = engine.scheme().rename_table("a", "b");
    let expected = if cfg!(windows) {
        change?;
        "b"
    } else {
        assert!(change.is_err());
        "a"
    };
    let tx = engine.get_transaction()?;
    assert_eq!(tx.select::<i32, i32>(expected, 1)?.value()?, Some(77));
    Ok(())
}

#[test]
fn maintenance_protects_the_pending_writer_at_both_names() -> Result<()> {
    for mode in 0..3 {
        for action in ["delete", "replace", "move"] {
            let engine = match mode {
                0 => DBreezeEngine::memory()?,
                1 => DBreezeEngine::open(dir())?,
                _ => DBreezeEngine::with_config(Configuration {
                    folder: Some(dir()),
                    alternative_locations: vec![("*".into(), None)],
                    ..Default::default()
                })?,
            };
            seed(&engine)?;
            let mut writer = engine.get_transaction()?;
            writer.insert("b", 3, 203)?;
            let change = || match action {
                "delete" => engine.scheme().delete_table("b"),
                "replace" => engine.scheme().rename_table("a", "b"),
                "move" => engine.scheme().rename_table("b", "next"),
                _ => unreachable!(),
            };
            let own = change().unwrap_err();
            assert_eq!(own.kind(), std::io::ErrorKind::WouldBlock);
            assert_eq!(
                DBreezeException::from_io(&own).unwrap().code,
                if action == "delete" {
                    Code::SchemeDeleteTable
                } else {
                    Code::SchemeRenameTable
                }
            );
            thread::scope(|s| -> Result<()> {
                let (begin, started) = mpsc::channel();
                let (finish, done) = mpsc::channel();
                let worker = s.spawn(move || {
                    begin.send(()).unwrap();
                    finish.send(change()).unwrap();
                });
                started.recv_timeout(Duration::from_secs(10)).unwrap();
                if action == "move" {
                    let early = done.recv_timeout(Duration::from_millis(50));
                    writer.commit()?;
                    let before_release = done.recv_timeout(Duration::from_millis(50));
                    drop(writer);
                    assert!(matches!(early, Err(mpsc::RecvTimeoutError::Timeout)));
                    assert!(matches!(
                        before_release,
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ));
                    done.recv_timeout(Duration::from_secs(10)).unwrap()?;
                } else {
                    // A delete or replacement from a different thread must
                    // return while the writer can still commit or roll back.
                    let err = done
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap()
                        .unwrap_err();
                    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
                    assert_eq!(
                        std::error::Error::source(DBreezeException::from_io(&err).unwrap())
                            .unwrap()
                            .to_string(),
                        "Table is in use: b"
                    );
                    engine.scheme().rename_table("missing", "b")?;
                    engine.scheme().rename_table("b", "b")?;
                    writer.commit()?;
                    assert_eq!(change().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
                    writer.insert("b", 4, 204)?;
                    writer.rollback();
                    drop(writer);
                    {
                        let read = engine.get_transaction()?;
                        let lazy = read.select::<i32, i32>("b", 3)?;
                        assert_eq!(change().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
                        assert_eq!(lazy.value()?, Some(203));
                        assert!(!read.select::<i32, i32>("b", 4)?.exists());
                    }
                    change()?;
                }
                worker.join().unwrap();
                Ok(())
            })?;
            assert!(engine.is_operable());
            let tx = engine.get_transaction()?;
            assert_eq!(tx.select::<i32, i32>("other", 1)?.value()?, Some(42));
            match action {
                "delete" => assert!(!engine.scheme().if_user_table_exists("b")?),
                "replace" => {
                    assert!(!engine.scheme().if_user_table_exists("a")?);
                    assert_eq!(tx.count("b")?, 1);
                    assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(100));
                }
                "move" => {
                    assert!(!engine.scheme().if_user_table_exists("b")?);
                    assert_eq!(tx.select::<i32, i32>("next", 3)?.value()?, Some(203));
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(())
}

#[test]
fn separate_schema_respects_storage_and_close_semantics() -> Result<()> {
    use dbreeze::utils::FieldError;
    assert!(
        matches!(Scheme::new_net8(None),Err(ref e) if FieldError::from_io(e)==Some(FieldError::NullReference))
    );
    let memory = DBreezeEngine::memory()?;
    seed(&memory)?;
    let mut second = Scheme::new_net8(Some(&memory))?;
    assert!(
        second
            .get_user_table_names_starting_with_net8(None)?
            .is_empty()
    );
    assert!(
        second
            .get_table_path_from_table_name_net8(None)?
            .as_os_str()
            .is_empty()
    );
    second.delete_table("a")?;
    second.dispose();
    second.dispose();
    second.delete_table("a")?;
    second.rename_table("b", "a")?;
    assert!(second.rename_table("#", "a").is_err());
    assert!(
        matches!(second.if_user_table_exists("a"),Err(ref e) if FieldError::from_io(e)==Some(FieldError::NullReference))
    );
    assert!(memory.scheme().if_user_table_exists("a")?);
    let path = dir();
    let disk = DBreezeEngine::open(&path)?;
    seed(&disk)?;
    match Scheme::new_net8(Some(&disk)) {
        Err(e) => {
            assert_eq!(
                DBreezeException::from_io(&e).unwrap().code,
                Code::DatabaseUnavailable
            );
            assert!(e.to_string().ends_with("_DBreezeSchema"));
        }
        Ok(_) => panic!("disk schema lock missing"),
    }
    assert!(disk.scheme().if_user_table_exists("b")?);
    Ok(())
}

#[test]
fn secondary_remote_scheme_can_read_persisted_metadata() -> Result<()> {
    use dbreeze::remote::{Remote, RemoteTablesHandler};
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some("tenant".into()),
        remote: Some(Remote(std::sync::Arc::new(
            RemoteTablesHandler::new(dir())?,
        ))),
        ..Default::default()
    })?;
    seed(&db)?;
    let mut secondary = Scheme::new_net8(Some(&db))?;
    assert_eq!(
        secondary.get_user_table_names_starting_with("")?,
        ["a", "b", "other"]
    );
    secondary.dispose();
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, i32>("a", 1)?.value()?, Some(100));
    Ok(())
}

#[test]
fn scheme_clr_handles_null_utf16_and_xml_reserved_controls() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    seed(&db)?;
    let s = db.scheme();
    let a = Some(&[97u16][..]);
    let unusual = Some(&[98, 1, 0xfffdu16][..]);
    s.rename_table_net8(None, None)?;
    assert_eq!(
        s.get_user_table_names_starting_with_net8(None)?,
        ["a", "b", "other"]
    );
    assert!(!s.if_user_table_exists_net8(None)?);
    assert!(
        matches!(s.rename_table_net8(a,None),Err(ref e) if FieldError::from_io(e)==Some(FieldError::NullReference))
    );
    assert!(s.rename_table("a", "b\u{1}�").is_err());
    s.rename_table_net8(a, unusual)?;
    assert!(s.rename_table_net8(Some(&[98, 1, 0xd800]), a).is_err());
    assert!(s.if_user_table_exists_net8(unusual)?);
    assert_eq!(
        s.get_user_table_names_starting_with_net8(Some(&[98]))?,
        ["b", "b\u{1}�"]
    );
    s.rename_table_net8(unusual, a)?;
    let err = s.delete_table_net8(None).unwrap_err();
    let ex = DBreezeException::from_io(&err).unwrap();
    assert_eq!(ex.code, Code::SchemeDeleteTable);
    assert_eq!(ex.to_string(), "User table \"\" delete failed!");
    let cause = std::error::Error::source(ex)
        .unwrap()
        .downcast_ref::<std::io::Error>()
        .unwrap();
    assert_eq!(FieldError::from_io(cause), Some(FieldError::ArgumentNull));
    s.delete_table_net8(Some(&[]))?;
    let mut disposed = db.scheme();
    disposed.dispose();
    disposed.delete_table_net8(None)?;
    assert_eq!(
        db.get_transaction()?.select::<_, i32>("a", 1)?.value()?,
        Some(100)
    );
    Ok(())
}

#[test]
fn malformed_utf16_cannot_delete_or_replace_a_real_replacement_character() -> Result<()> {
    use dbreeze::user_tables::TableNameEncodingError;
    for alternate in [false, true] {
        let home = dir();
        let cfg = Configuration {
            folder: Some(home.join("db")),
            alternative_locations: if alternate {
                vec![("x*".into(), Some(home.join("alt")))]
            } else {
                vec![]
            },
            ..Default::default()
        };
        let expected = [("x�", 71), ("x𐐀", 31), ("xother", 55)];
        {
            let db = DBreezeEngine::with_config(cfg.clone())?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["x*"])?;
            for (name, value) in expected {
                tx.insert(name, 1, value)?;
            }
            tx.commit()?;
        }
        {
            let db = DBreezeEngine::with_config(cfg.clone())?;
            let s = db.scheme();
            let good: Vec<_> = "xother".encode_utf16().collect();
            assert!(s.if_user_table_exists_net8(Some(&[120, 0xd801, 0xdc00]))?);
            for unit in [0xd801, 0xdc00] {
                let raw = [120, unit];
                let bad = Some(&raw[..]);
                for e in [
                    s.if_user_table_exists_net8(bad).unwrap_err(),
                    s.get_user_table_names_starting_with_net8(bad).unwrap_err(),
                    s.get_table_path_from_table_name_net8(bad).unwrap_err(),
                    s.rename_table_net8(bad, Some(&good)).unwrap_err(),
                    s.rename_table_net8(Some(&good), bad).unwrap_err(),
                ] {
                    assert!(e.get_ref().unwrap().is::<TableNameEncodingError>());
                }
                let err = s.delete_table_net8(bad).unwrap_err();
                let ex = DBreezeException::from_io(&err).unwrap();
                assert_eq!(ex.code, Code::SchemeDeleteTable);
                assert!(ex.message_utf16().windows(2).any(|w| w == raw));
                let cause = std::error::Error::source(ex)
                    .unwrap()
                    .downcast_ref::<std::io::Error>()
                    .unwrap();
                assert!(cause.get_ref().unwrap().is::<TableNameEncodingError>());
                s.rename_table_net8(bad, bad)?;
                assert!(db.is_operable());
            }
            let mut tx = db.get_transaction()?;
            tx.insert("xother", 2, 99)?;
            assert!(s.if_user_table_exists_net8(Some(&[0xdc00])).is_err());
            tx.commit()?;
        }
        let db = DBreezeEngine::with_config(cfg)?;
        let tx = db.get_transaction()?;
        for (name, value) in expected {
            assert_eq!(tx.select::<i32, i32>(name, 1)?.value()?, Some(value));
        }
        assert_eq!(tx.select::<i32, i32>("xother", 2)?.value()?, Some(99));
    }
    Ok(())
}
