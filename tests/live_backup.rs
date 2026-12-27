use dbreeze::{
    Configuration, DBreezeEngine, Result,
    backup::{Backup, BackupRestorer, restore},
    storage::{Storage, StorageLayer, TrieSettings},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "ibp-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn config(db: &Path, b: &Backup) -> Configuration {
    Configuration {
        folder: Some(db.to_owned()),
        backup: Some(b.clone()),
        ..Default::default()
    }
}

#[test]
fn restorer_guards_callbacks_and_concurrent_invocations_until_return() -> Result<()> {
    let dir = root();
    let archive = dir.join("ibp");
    fs::create_dir_all(&archive)?;
    let mut entry = 18u32.to_be_bytes().to_vec();
    entry.extend(1u64.to_be_bytes());
    entry.push(0);
    entry.extend((1u64 << 63).to_be_bytes());
    entry.push(71);
    fs::write(archive.join("dbreeze_ibp_1"), entry)?;
    let restorer = BackupRestorer::new(&archive, dir.join("target"));
    let other = BackupRestorer::new(&archive, dir.join("independent"));
    let mut calls = 0;
    restorer.restore_with_progress(|report| {
        calls += 1;
        assert!(restorer.start_restoration().is_err());
        std::thread::scope(|s| {
            assert!(
                s.spawn(|| restorer.start_restoration())
                    .join()
                    .unwrap()
                    .is_err()
            );
        });
        if report.finished {
            other.start_restoration().unwrap();
        }
    })?;
    assert_eq!(calls, 3);
    restorer.start_restoration()?;
    for path in ["target", "independent"] {
        assert_eq!(fs::read(dir.join(path).join("1"))?, [71]);
    }

    let net = dbreeze::backup::Net8BackupRestorer {
        backup_folder: Some(archive),
        data_base_folder: Some(dir.join("net")),
    };
    let events = net.on_restore();
    events.subscribe(|_, listeners| {
        assert!(listeners.start_restoration().is_err());
        assert!(net.start_restoration().is_err());
        Err(std::io::Error::other("stop"))
    });
    assert_eq!(events.start_restoration().unwrap_err().to_string(), "stop");
    net.start_restoration()?;
    assert_eq!(fs::read(dir.join("net/1"))?, [71]);
    Ok(())
}

#[test]
fn shared_stream_rolls_over_and_appends_across_reopens() -> Result<()> {
    let dir = root();
    let db = dir.join("db");
    let archive = dir.join("archive");
    let out = dir.join("out");
    let backup = Backup::default();
    assert!(backup.backup_folder_name()?.as_os_str().is_empty());
    assert_eq!(backup.incremental_backup_file_interval_min()?, 1440);
    backup.set_incremental_backup_file_interval_min(1)?;
    assert_eq!(backup.incremental_backup_file_interval_min()?, 5);
    backup.set_incremental_backup_file_interval_min(u32::MAX)?;
    backup.set_backup_folder_name(&archive)?;
    for n in 1..=3 {
        if n == 2 {
            backup.set_incremental_backup_file_interval_min(1440)?;
        }
        let engine = DBreezeEngine::with_config(config(&db, &backup))?;
        let mut t = engine.get_transaction()?;
        t.synchronize_tables(&["a", "b"])?;
        t.insert("a", n, n)?;
        t.insert("b", 1, vec![n as u8; 70_005])?;
        t.commit()?;
        t.insert("a", 10, 10)?;
        t.rollback();
        engine.resources().insert("n", n)?;
        backup.flush()?;
        if n == 2 {
            backup.dispose()?;
        }
    }
    backup.dispose()?;
    assert!(archive.join("dbreeze_ibp_19800101000000.ibp").exists());
    assert!(fs::read_dir(&archive)?.count() >= 2);
    let mut reports = Vec::new();
    BackupRestorer::new(&archive, &out)
        .restore_with_progress(|p| reports.push((p.readiness_in_procent, p.finished)))?;
    assert_eq!(reports[0], (0, false));
    assert!(reports.windows(2).all(|w| w[0] < w[1]));
    assert!(reports.ends_with(&[(100, false), (100, true)]));
    let engine = DBreezeEngine::open(&out)?;
    let t = engine.get_transaction()?;
    assert_eq!(t.count("a")?, 3);
    assert_eq!(
        t.select::<i32, Vec<u8>>("b", 1)?.value()?.unwrap(),
        vec![3; 70_005]
    );
    assert_eq!(engine.resources().select::<i32>("n")?, Some(3));
    assert!(restore(&archive, &out).is_err());
    Ok(())
}

#[test]
fn replay_empty_input_and_reject_invalid_records_before_writing() -> Result<()> {
    let d = root();
    let archive = d.join("archive");
    let out = d.join("out");
    let restorer = BackupRestorer::new(&archive, &out);
    let mut events = vec![];
    restorer.restore_with_progress(|p| events.push((p.readiness_in_procent, p.finished)))?;
    assert_eq!(events, [(100, true)]);
    fs::write(archive.join("ignored.ibp"), b"not an archive")?;
    fs::write(out.join("1"), b"keep")?;
    for (size, kind, offset) in [
        (0u32, 0u8, 0u64),
        (u32::MAX, 0, 0),
        (26, 0, 0),
        (9, 9, 0),
        (10, 3, 0),
        (25, 1, 1 << 63),
        (25, 0, i64::MAX as u64),
    ] {
        let mut bytes = size.to_be_bytes().to_vec();
        bytes.extend(1u64.to_be_bytes());
        bytes.push(kind);
        bytes.extend((offset ^ (1 << 63)).to_be_bytes());
        bytes.extend([1; 8]);
        fs::write(archive.join("dbreeze_ibp_1"), bytes)?;
        let mut finished = false;
        assert!(
            restorer
                .restore_with_progress(|p| finished |= p.finished)
                .is_err()
        );
        assert!(!finished);
        assert_eq!(fs::read(out.join("1"))?, b"keep");
        assert_eq!(fs::read_dir(&out)?.count(), 1);
    }
    Ok(())
}

#[test]
fn live_replace_and_recreate_cover_all_three_files() -> Result<()> {
    let d = root();
    let db = d.join("db");
    let archive = d.join("archive");
    let out = d.join("out");
    let backup = Backup::new(&archive)?;
    let settings = TrieSettings::default();
    let dest = db.join("123");
    let mut table = StorageLayer::new(&dest, settings, config(&db, &backup))?;
    table.table_write_to_the_end(&[33; 512])?;
    table.commit()?;
    table.recreate_files()?;
    backup.dispose()?;
    restore(&archive, &out)?;
    assert_eq!(fs::read(out.join("123"))?, [0; 64]);
    let other = db.join("source");
    let mut src = StorageLayer::new(
        &other,
        settings,
        Configuration {
            folder: Some(db.clone()),
            ..Default::default()
        },
    )?;
    src.table_write_to_the_end(&vec![9; 1_100_000])?;
    src.commit()?;
    drop(src);
    table.restore_table_from_the_other_table(&other)?;
    drop(table);
    backup.dispose()?;
    BackupRestorer::new(&archive, &out).start_restoration()?;
    for f in ["123", "123.rol"] {
        assert_eq!(fs::read(db.join(f))?, fs::read(out.join(f))?);
    }
    // 1.144 keeps the destination's inactive helper in place. The archive
    // explicitly writes a signed zero, even when that helper was empty.
    assert_eq!(fs::metadata(db.join("123.rhp"))?.len(), 0);
    assert_eq!(fs::read(out.join("123.rhp"))?, (1u64 << 63).to_be_bytes());
    Ok(())
}

#[test]
fn remote_files_and_parallel_transactions_replay_locally() -> Result<()> {
    use dbreeze::remote::{Remote, RemoteTablesHandler};
    use std::sync::Arc;
    let dir = root();
    let archive = dir.join("archive");
    let out = dir.join("out");
    let backup = Backup::new(&archive)?;
    {
        let engine = DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                dir.join("server"),
            )?))),
            ..config(Path::new("remote"), &backup)
        })?;
        std::thread::scope(|scope| {
            for name in ["aa", "ab", "ac"] {
                let e = &engine;
                scope.spawn(move || {
                    let mut t = e.get_transaction().unwrap();
                    for n in 0..5 {
                        t.insert(name, n, name).unwrap();
                        t.commit().unwrap();
                    }
                });
            }
        });
        engine.scheme().delete_table("ab")?;
    }
    backup.dispose()?;
    restore(&archive, &out)?;
    let engine = DBreezeEngine::open(&out)?;
    assert!(!engine.scheme().if_user_table_exists("ab")?);
    let t = engine.get_transaction()?;
    for name in ["aa", "ac"] {
        assert_eq!(t.count(name)?, 5);
        for n in 0..5 {
            assert_eq!(
                t.select::<i32, String>(name, n)?.value()?.as_deref(),
                Some(name)
            );
        }
    }
    Ok(())
}

#[test]
fn exclusive_stream_and_folder_changes() -> Result<()> {
    let dir = root();
    let a = dir.join("a");
    let b = dir.join("b");
    let one = Backup::new(&a)?;
    let two = Backup::new(&a)?;
    let _first = DBreezeEngine::with_config(config(&dir.join("one"), &one))?;
    assert!(DBreezeEngine::with_config(config(&dir.join("two"), &two)).is_err());
    assert!(two.flush().is_err());
    one.set_backup_folder_name(&b)?;
    assert_eq!(one.backup_folder_name()?, b);
    let _third = DBreezeEngine::with_config(config(&dir.join("three"), &one))?;
    one.dispose()?;
    assert_eq!(fs::read_dir(b)?.count(), 1);
    Ok(())
}

#[test]
fn rejected_folder_remains_visible_but_disabled() -> Result<()> {
    let dir = root();
    let b = Backup::new(dir.join("log"))?;
    let bad = dir.join("not-a-folder");
    fs::write(&bad, b"unchanged")?;
    assert!(b.set_backup_folder_name(&bad).is_err());
    assert_eq!(b.backup_folder_name_net8()?.as_ref(), Some(&bad));
    {
        let engine = DBreezeEngine::with_config(config(&dir.join("db"), &b))?;
        let mut tx = engine.get_transaction()?;
        tx.insert("a", 1, 2)?;
        tx.commit()?;
    }
    assert_eq!(fs::read(&bad)?, b"unchanged");
    assert_eq!(fs::read_dir(dir.join("log"))?.count(), 0);
    assert!(b.set_backup_folder_name_net8(None).is_err());
    assert_eq!(b.backup_folder_name_net8()?, None);
    b.set_backup_folder_name(dir.join("new"))?;
    drop(DBreezeEngine::with_config(config(&dir.join("db2"), &b))?);
    b.dispose()?;
    assert_eq!(fs::read_dir(dir.join("new"))?.count(), 1);
    Ok(())
}

#[test]
fn replay_uses_utf16_ordinal_and_one_mutable_object_per_notification() -> Result<()> {
    use dbreeze::backup::Net8BackupRestorer;
    use std::cell::RefCell;
    let dir = root();
    let log = dir.join("logs");
    let out = dir.join("out");
    fs::create_dir_all(&log)?;
    for (name, value) in [("\u{e000}", 42), ("\u{10000}", 1)] {
        let mut bytes = 18u32.to_be_bytes().to_vec();
        bytes.extend(7u64.to_be_bytes());
        bytes.push(0);
        bytes.extend((1u64 << 63).to_be_bytes());
        bytes.push(value);
        fs::write(log.join(format!("dbreeze_ibp_{name}")), bytes)?;
    }
    let mut r = Net8BackupRestorer::default();
    assert_eq!(
        r.start_restoration().unwrap_err().to_string(),
        "DataBaseFolder"
    );
    r.data_base_folder = Some(out.clone());
    assert_eq!(
        r.start_restoration().unwrap_err().to_string(),
        "BackupFolder"
    );
    r.backup_folder = Some(log);
    let seen = RefCell::new(Vec::new());
    let last = RefCell::new(None);
    let events = r.on_restore();
    events.subscribe(|p, listeners| {
        if let Some(t) = last.borrow_mut().take() {
            assert!(listeners.unsubscribe(&t));
            assert!(!listeners.unsubscribe(&t));
            listeners.subscribe(|p, _| {
                seen.borrow_mut()
                    .push((2, p.readiness_in_procent, p.finished));
                Ok(())
            });
        }
        seen.borrow_mut()
            .push((0, p.readiness_in_procent, p.finished));
        p.readiness_in_procent = -1;
        p.finished = !p.finished;
        Ok(())
    });
    last.replace(Some(events.subscribe(|p, _| {
        seen.borrow_mut()
            .push((1, p.readiness_in_procent, p.finished));
        Ok(())
    })));
    events.start_restoration()?;
    assert_eq!(fs::read(out.join("7"))?, [42]);
    assert_eq!(
        *seen.borrow(),
        [
            (0, 0, false),
            (1, -1, true),
            (0, 50, false),
            (2, -1, true),
            (0, 100, false),
            (2, -1, true),
            (0, 100, true),
            (2, -1, false)
        ]
    );
    let failing = r.on_restore();
    let token = failing.subscribe(|p, _| {
        if p.readiness_in_procent == 50 {
            Err(std::io::Error::other("stop"))
        } else {
            Ok(())
        }
    });
    assert_eq!(failing.start_restoration().unwrap_err().to_string(), "stop");
    assert_eq!(fs::read(out.join("7"))?, [1]);
    assert!(failing.unsubscribe(&token));
    failing.start_restoration()?;
    assert_eq!(fs::read(out.join("7"))?, [42]);
    Ok(())
}
