use dbreeze::{
    Configuration, DBreezeEngine, Result, TableSource,
    backup::{Backup, restore},
    remote::{Remote, RemoteTablesHandler},
};
use std::{path::PathBuf, sync::Arc, thread};
fn folder(name: &str) -> PathBuf {
    PathBuf::from(".artifacts/test").join(format!(
        "recreate-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
fn seed_transfer(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "donor", "other"])?;
    tx.insert("records", 1, 11)?;
    tx.insert("donor", 2, 22)?;
    tx.insert("other", 3, 33)?;
    tx.commit()
}

fn transfer(db: &DBreezeEngine, clr: bool) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "donor"])?;
    if clr {
        tx.restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)?;
    } else {
        tx.restore_table_from_the_other_file("records", TableSource::Table("donor"))?;
    }
    tx.rollback();
    Ok(())
}

#[test]
fn cold_internal_donor_finishes_rollback_before_opening_the_destination() -> Result<()> {
    use std::fs;

    for internal in [false, true] {
        let home = folder("cold-recovery");
        let (target, donor) = {
            let db = DBreezeEngine::open(&home)?;
            seed_transfer(&db)?;
            let scheme = db.scheme();
            (
                scheme.get_physical_table_path("records")?.unwrap(),
                scheme.get_physical_table_path("donor")?.unwrap(),
            )
        };
        let data = fs::read(&donor)?;
        let path = if internal { donor } else { home.join("source") };
        let source = || {
            if internal {
                TableSource::Table("donor")
            } else {
                TableSource::File(&path)
            }
        };
        let target_data = fs::read(&target)?;
        let mut interrupted = data.clone();
        interrupted[..64].fill(0);
        let mut log = vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 64];
        log.extend_from_slice(&data[..64]);
        let active = ((1u64 << 63) + log.len() as u64).to_be_bytes();
        let idle = (1u64 << 63).to_be_bytes();
        fs::write(&path, &interrupted)?;
        fs::write(path.with_extension("rol"), &log)?;
        fs::write(path.with_extension("rhp"), active)?;
        // The failure occurs after validating the donor, before publication.
        fs::write(&target, [0; 7])?;
        {
            let db = DBreezeEngine::open(&home)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["records", "donor"])?;
            assert!(
                tx.restore_table_from_the_other_file("records", source())
                    .is_err()
            );
        }
        assert_eq!(fs::read(&target)?, [0; 7]);
        assert_eq!(fs::read(&path)?, if internal { data } else { interrupted });
        assert_eq!(fs::read(path.with_extension("rol"))?, log);
        assert_eq!(
            fs::read(path.with_extension("rhp"))?,
            if internal { idle } else { active }
        );
        fs::write(&target, target_data)?;
        {
            let db = DBreezeEngine::open(&home)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["records", "donor"])?;
            tx.restore_table_from_the_other_file("records", source())?;
            tx.rollback();
        }
        let db = DBreezeEngine::open(&home)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
        assert!(!tx.select::<i32, i32>("records", 1)?.exists());
    }
    Ok(())
}

#[test]
fn memory_participants_reject_replacement_and_remain_writable() -> Result<()> {
    for name in ["records", "donor", "*", "all"] {
        for clr in [false, true] {
            let home = folder("memory-participants");
            let db = if name == "all" {
                DBreezeEngine::memory()?
            } else {
                DBreezeEngine::with_config(Configuration {
                    folder: Some(home),
                    alternative_locations: vec![(name.into(), None)],
                    ..Default::default()
                })?
            };
            seed_transfer(&db)?;
            let err = transfer(&db, clr).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["records", "donor"])?;
            assert_eq!(tx.select::<_, i32>("records", 1)?.value()?, Some(11));
            assert_eq!(tx.select::<_, i32>("donor", 2)?.value()?, Some(22));
            tx.insert("records", 3, 33)?;
            tx.insert("donor", 4, 44)?;
            tx.commit()?;
            assert_eq!(tx.verify_table("records")?, 2);
            assert_eq!(tx.verify_table("donor")?, 2);
        }
    }
    Ok(())
}

#[test]
fn missing_and_zero_byte_donors_are_checked_before_ordinary_open() -> Result<()> {
    use std::{fs, io::ErrorKind};
    for internal in [true, false] {
        for alternate in [false, true] {
            for empty in [true, false] {
                let home = folder("empty-donor");
                let config = Configuration {
                    folder: Some(home.clone()),
                    alternative_locations: if alternate {
                        vec![("donor".into(), Some(home.join("alt")))]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                };
                let (source, target) = {
                    let db = DBreezeEngine::with_config(config.clone())?;
                    seed_transfer(&db)?;
                    let source = if internal {
                        db.scheme().get_physical_table_path("donor")?.unwrap()
                    } else {
                        home.join("incoming")
                    };
                    (
                        source,
                        db.scheme().get_physical_table_path("records")?.unwrap(),
                    )
                };
                if empty {
                    fs::write(&source, [])?;
                } else if internal {
                    fs::remove_file(&source)?;
                }
                let log = source.with_extension("rol");
                let mark = source.with_extension("rhp");
                fs::write(&log, [1; 74])?;
                fs::write(&mark, (74u64 ^ (1 << 63)).to_be_bytes())?;
                let before = [fs::read(&target)?, fs::read(&log)?, fs::read(&mark)?];
                {
                    let db = DBreezeEngine::with_config(config.clone())?;
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["records", "donor", "other"])?;
                    tx.insert("other", 4, 44)?;
                    let donor = if internal {
                        TableSource::Table("donor")
                    } else {
                        TableSource::File(&source)
                    };
                    assert_eq!(
                        tx.restore_table_from_the_other_file("records", donor)
                            .unwrap_err()
                            .kind(),
                        ErrorKind::NotFound
                    );
                    let src = if internal {
                        "donor"
                    } else {
                        source.to_str().unwrap()
                    };
                    assert_eq!(
                        tx.restore_table_from_the_other_file_net8(
                            Some("records"),
                            Some(src),
                            internal
                        )
                        .unwrap_err()
                        .kind(),
                        ErrorKind::NotFound
                    );
                    assert_eq!(tx.select::<_, i32>("records", 1)?.value()?, Some(11));
                    tx.commit()?;
                }
                assert_eq!(source.try_exists()?, empty);
                if empty {
                    assert_eq!(source.metadata()?.len(), 0);
                }
                assert_eq!(
                    before,
                    [fs::read(&target)?, fs::read(&log)?, fs::read(&mark)?]
                );
                let db = DBreezeEngine::with_config(config)?;
                let tx = db.get_transaction()?;
                assert_eq!(tx.select::<_, i32>("other", 4)?.value()?, Some(44));
                assert_eq!(tx.select::<_, i32>("records", 1)?.value()?, Some(11));
            }
        }
    }
    Ok(())
}

#[test]
fn empty_valid_donor_survives_rollback_and_next_commit() -> Result<()> {
    for warm in [false, true] {
        for clr in [false, true] {
            let dir = folder("empty-valid");
            let db = DBreezeEngine::open(&dir)?;
            seed_transfer(&db)?;
            {
                let mut tx = db.get_transaction()?;
                assert!(tx.remove_key("donor", 2)?);
                tx.commit()?;
            }
            let db = if warm {
                db
            } else {
                drop(db);
                DBreezeEngine::open(&dir)?
            };
            transfer(&db, clr)?;
            {
                let mut tx = db.get_transaction()?;
                assert_eq!(tx.verify_table("records")?, 0);
                assert!(!tx.select::<_, i32>("records", 1)?.exists());
                tx.insert("records", 3, 33)?;
                tx.commit()?;
            }
            drop(db);
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            assert_eq!(tx.verify_table("records")?, 1);
            assert_eq!(tx.select::<_, i32>("records", 3)?.value()?, Some(33));
        }
    }
    Ok(())
}

#[test]
fn rejected_restore_preserves_unopened_files_registration_and_unrelated_edits() -> Result<()> {
    use std::fs;
    for own in [false, true] {
        for existing in [false, true] {
            let home = folder("preflight");
            let src;
            {
                let db = DBreezeEngine::open(&home)?;
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["orders", "stage", "log"])?;
                tx.insert("stage", 1u8, vec![30u8, 31, 32, 33, 34])?;
                if existing {
                    tx.insert("orders", 9u8, vec![90u8])?;
                }
                tx.insert("log", 1, 21)?;
                tx.commit()?;
                src = db.scheme().get_physical_table_path("stage")?.unwrap();
            }
            let original = fs::read(&src)?;
            let path = if own { src } else { home.join("incoming") };
            let log = path.with_extension("rol");
            let marker = path.with_extension("rhp");
            let node = u32::from_be_bytes(original[3..7].try_into().unwrap()) as usize;
            let row =
                u32::from_be_bytes(original[node + 10..node + 14].try_into().unwrap()) as usize;
            let db = DBreezeEngine::open(&home)?;
            let before = db.scheme().try_get_table_number("orders")?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["orders", "stage", "log"])?;
            tx.insert("log", 2, 42)?;
            for kind in [
                "one",
                "short",
                "cut",
                "lost",
                "signature",
                "version",
                "count",
                "pointer",
                "node",
                "cycle",
                "protocol",
                "key",
                "value",
                "reservation",
                "marker",
                "missing",
                "incomplete",
                "bad-undo",
                "valid",
            ] {
                let mut image = original.clone();
                let mut undo = vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 64];
                undo.extend(&original[..64]);
                let mut size = 0u64;
                match kind {
                    "one" => image.truncate(1),
                    "short" => image.truncate(8),
                    "cut" => image.truncate(63),
                    "lost" => image.truncate(image.len() - 1),
                    "signature" => image[16] ^= 1,
                    "version" => image[1] = 7,
                    "count" => image[14] = 2,
                    "pointer" => image[6] = 1,
                    "node" => image[node + 1] = 11,
                    "cycle" => {
                        image[node + 8] = 0;
                        image.copy_within(2..7, node + 9);
                    }
                    "protocol" => image[row] = 3,
                    "key" => image[row + 7] = 2,
                    "value" => image[row + 6] = 255,
                    "reservation" => {
                        image[row] = 1;
                        image[row + 7..row + 11].copy_from_slice(&1u32.to_be_bytes());
                    }
                    "marker" => (),
                    "missing" => size = 74,
                    "incomplete" => size = 73,
                    "bad-undo" => {
                        size = 74;
                        undo[24] = 2;
                    }
                    "valid" => {
                        image[..64].fill(0);
                        if existing {
                            undo.extend([1, 0, 0, 0, 0, 14, 0, 0, 0, 1, 2]);
                        }
                        size = undo.len() as u64;
                    }
                    _ => unreachable!(),
                }
                let mut end = (size ^ (1 << 63)).to_be_bytes().to_vec();
                if kind == "marker" {
                    end.truncate(7);
                }
                fs::write(&path, &image)?;
                fs::write(&marker, &end)?;
                if kind == "missing" {
                    fs::remove_file(&log)?;
                } else {
                    fs::write(&log, &undo)?;
                }
                let donor = if own {
                    TableSource::Table("stage")
                } else {
                    TableSource::File(&path)
                };
                let result = tx.restore_table_from_the_other_file("orders", donor);
                if kind == "valid" {
                    result?;
                    break;
                }
                assert!(result.is_err(), "{own} {existing} {kind}");
                assert_eq!(before, db.scheme().try_get_table_number("orders")?);
                assert_eq!(fs::read(&path)?, image);
                assert_eq!(fs::read(&marker)?, end);
                if kind == "missing" {
                    assert!(!log.exists());
                } else {
                    assert_eq!(fs::read(&log)?, undo);
                }
                assert_eq!(
                    tx.select::<_, Vec<u8>>("orders", 9u8)?.value()?,
                    existing.then(|| vec![90])
                );
            }
            tx.commit()?;
            drop(tx);
            drop(db);
            let db = DBreezeEngine::open(&home)?;
            let tx = db.get_transaction()?;
            assert_eq!(tx.select::<_, i32>("log", 2)?.value()?, Some(42));
            assert_eq!(tx.verify_table("orders")?, 1);
            assert_eq!(
                tx.select::<_, Vec<u8>>("orders", 1u8)?.value()?,
                Some(vec![30, 31, 32, 33, 34])
            );
            assert!(!path.exists() && !marker.exists() && !log.exists());
        }
    }
    Ok(())
}

#[test]
fn owned_paths_and_future_table_members_cannot_be_passed_as_external_files() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::fs;
    for alternative in [false, true] {
        for existing in [false, true] {
            let home = folder("donor-path");
            let dir = if alternative {
                home.join("alt")
            } else {
                home.clone()
            };
            let cfg = Configuration {
                folder: Some(home),
                alternative_locations: vec![("*".into(), Some(dir.clone()))],
                ..Default::default()
            };
            let donor;
            {
                let db = DBreezeEngine::with_config(cfg.clone())?;
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["donor", "orders"])?;
                tx.insert("donor", 1, 71)?;
                if existing {
                    tx.insert("orders", 1, 11)?;
                }
                tx.commit()?;
                donor = db.scheme().get_physical_table_path("donor")?.unwrap();
            }
            let db = DBreezeEngine::with_config(cfg)?;
            let dest = dir.join("10000002");
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["donor", "orders"])?;
            for path in [
                &dest,
                &dest.with_extension("rol"),
                &dest.with_extension("rhp"),
                &donor,
            ] {
                let temporary = !existing && path != &donor;
                if temporary {
                    fs::copy(&donor, path)?;
                }
                let original = fs::read(path)?;
                let candidate = if cfg!(windows) {
                    PathBuf::from(path.to_str().unwrap().to_ascii_uppercase())
                } else {
                    path.to_owned()
                };
                let err = tx
                    .restore_table_from_the_other_file("orders", TableSource::File(&candidate))
                    .unwrap_err();
                assert_eq!(
                    FieldError::from_io(&err),
                    Some(FieldError::Argument),
                    "{path:?} {err}"
                );
                assert_eq!(db.scheme().if_user_table_exists("orders")?, existing);
                assert_eq!(fs::read(path)?, original);
                if temporary {
                    fs::remove_file(path)?;
                }
            }
            if existing {
                assert_eq!(tx.select::<_, i32>("orders", 1)?.value()?, Some(11));
            }
            tx.restore_table_from_the_other_file("orders", TableSource::Table("donor"))?;
            assert_eq!(db.scheme().try_get_table_number("orders")?, Some(10000002));
            assert_eq!(tx.select::<_, i32>("orders", 1)?.value()?, Some(71));
        }
    }
    Ok(())
}

#[test]
fn rename_requires_published_root_even_for_an_already_open_donor() -> Result<()> {
    for reopen in [false, true] {
        let dir = folder("rename-empty");
        let mut db = DBreezeEngine::open(&dir)?;
        {
            let mut tx = db.get_transaction()?;
            tx.insert("live", 1, 93)?;
            tx.commit()?;
        }
        {
            let mut tx = db.get_transaction()?;
            tx.insert("incoming", 1, 71)?;
            tx.rollback();
        }
        if reopen {
            drop(db);
            db = DBreezeEngine::open(&dir)?;
        }
        let scheme = db.scheme();
        let live = scheme.try_get_table_number("live")?.unwrap();
        let incoming = scheme.try_get_table_number("incoming")?.unwrap();
        assert!(scheme.rename_table("incoming", "live").is_err());
        assert_eq!(scheme.try_get_table_number("live")?, Some(live));
        assert_eq!(scheme.try_get_table_number("incoming")?, Some(incoming));
        assert_eq!(
            db.get_transaction()?.select::<_, i32>("live", 1)?.value()?,
            Some(93)
        );
        {
            let mut tx = db.get_transaction()?;
            tx.remove_all_keys_with_recreation("incoming")?;
            tx.commit()?;
        }
        let empty = scheme.try_get_table_number("incoming")?.unwrap();
        scheme.rename_table("incoming", "live")?;
        assert_eq!(scheme.try_get_table_number("live")?, Some(empty));
        assert!(!scheme.if_user_table_exists("incoming")?);
        drop(scheme);
        drop(db);
        let db = DBreezeEngine::open(&dir)?;
        assert_eq!(db.get_transaction()?.count("live")?, 0);
    }
    Ok(())
}

#[test]
fn consumed_donor_reads_are_empty_and_never_adopt_another_database() -> Result<()> {
    use std::{fs, io};
    for clr in [false, true] {
        for action in ["delete", "replace-name", "retry", "rename"] {
            let root = folder("consumed");
            let shared = root.join("shared");
            let open = |name: &str| {
                DBreezeEngine::with_config(Configuration {
                    folder: Some(root.join(name)),
                    alternative_locations: vec![("*".into(), Some(shared.clone()))],
                    ..Default::default()
                })
            };
            let db = open("a")?;
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["records", "donor", "other"])?;
                tx.insert("donor", 2, 22)?;
                tx.insert("records", 1, 11)?;
                tx.insert("other", 3, 33)?;
                tx.commit()?;
            }
            let source = db.scheme().get_physical_table_path("donor")?.unwrap();
            transfer(&db, clr)?;
            let donor = if action == "rename" {
                db.scheme().rename_table("donor", "moved")?;
                "moved"
            } else {
                "donor"
            };
            let empty = || -> Result<()> {
                assert!(db.scheme().if_user_table_exists(donor)?);
                assert_eq!(
                    db.scheme().get_physical_table_path(donor)?.as_ref(),
                    Some(&source)
                );
                let tx = db.get_transaction()?;
                assert_eq!(tx.count(donor)?, 0);
                assert!(!tx.select::<i32, i32>(donor, 2)?.exists());
                assert!(tx.select_forward::<i32, i32>(donor)?.next().is_none());
                assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
                Ok(())
            };
            empty()?;
            let files = [
                source.clone(),
                source.with_extension("rol"),
                source.with_extension("rhp"),
            ];
            assert!(files.iter().all(|p| !p.exists()));
            let retry = |target: &str, from: &str| -> Result<()> {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&[target, from])?;
                if clr {
                    tx.restore_table_from_the_other_file_net8(Some(target), Some(from), true)
                } else {
                    tx.restore_table_from_the_other_file(target, TableSource::Table(from))
                }
            };
            assert_eq!(
                retry("records", donor).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            assert!(db.scheme().rename_table(donor, "records").is_err());
            {
                let other = open("b")?;
                let mut tx = other.get_transaction()?;
                tx.insert("invoices", 1, 51)?;
                tx.commit()?;
                assert_eq!(
                    other.scheme().get_physical_table_path("invoices")?.unwrap(),
                    source
                );
            }
            let snapshot = || files.iter().map(fs::read).collect::<Result<Vec<_>>>();
            let before = snapshot()?;
            empty()?;
            assert_eq!(
                retry("records", donor).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            assert_eq!(
                retry(donor, "other").unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            assert!(db.get_transaction()?.insert(donor, 1, 92).is_err());
            empty()?;
            match action {
                "delete" => db.scheme().delete_table(donor)?,
                "replace-name" => db.scheme().rename_table("other", donor)?,
                _ => {}
            }
            assert_eq!(snapshot()?, before);
            {
                let other = open("b")?;
                assert_eq!(
                    other
                        .get_transaction()?
                        .select::<i32, i32>("invoices", 1)?
                        .value()?,
                    Some(51)
                );
                other.scheme().delete_table("invoices")?;
            }
            if matches!(action, "retry" | "rename") {
                let mut tx = db.get_transaction()?;
                tx.insert(donor, 2, 92)?;
                tx.commit()?;
                assert_eq!(tx.select::<i32, i32>(donor, 2)?.value()?, Some(92));
                drop(tx);
                db.scheme().delete_table(donor)?;
                assert!(files.iter().all(|p| !p.exists()));
            }
            assert_eq!(
                db.get_transaction()?
                    .select::<i32, i32>("records", 2)?
                    .value()?,
                Some(22)
            );
        }
    }
    Ok(())
}

#[test]
fn disjoint_writer_can_commit_after_internal_replacement() -> Result<()> {
    for clr in [false, true] {
        let dir = folder("transfer-writer");
        {
            let db = DBreezeEngine::open(&dir)?;
            seed_transfer(&db)?;
            let mut writer = db.get_transaction()?;
            writer.insert("other", 3, 34)?;
            thread::scope(|s| s.spawn(|| transfer(&db, clr)).join().unwrap())?;
            assert_eq!(writer.select::<_, i32>("other", 3)?.value()?, Some(34));
            assert_eq!(writer.select::<_, i32>("records", 2)?.value()?, Some(22));
            writer.commit()?;
        }
        let db = DBreezeEngine::open(dir)?;
        let read = db.get_transaction()?;
        assert_eq!(read.select::<_, i32>("other", 3)?.value()?, Some(34));
        assert_eq!(read.verify_table("records")?, 1);
        assert_eq!(read.select::<_, i32>("records", 2)?.value()?, Some(22));
    }
    Ok(())
}

#[test]
fn transfer_respects_readers_of_both_names_until_session_release() -> Result<()> {
    for (name, key) in [("records", 1), ("donor", 2)] {
        for clr in [false, true] {
            let db = DBreezeEngine::open(folder("transfer-reader"))?;
            seed_transfer(&db)?;
            let mut reader = db.get_transaction()?;
            assert_eq!(reader.count(name)?, 1);
            for step in 0..3 {
                match step {
                    1 => reader.commit()?,
                    2 => reader.rollback(),
                    _ => {}
                }
                let error =
                    thread::scope(|s| s.spawn(|| transfer(&db, clr)).join().unwrap()).unwrap_err();
                assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
                assert_eq!(reader.select::<_, i32>(name, key)?.value()?, Some(key * 11));
            }
            drop(reader);
            transfer(&db, clr)?;
            let read = db.get_transaction()?;
            assert_eq!(read.select::<_, i32>("records", 2)?.value()?, Some(22));
        }
    }
    Ok(())
}

#[test]
fn file_transfer_still_requires_an_exclusive_session() -> Result<()> {
    let db = DBreezeEngine::open(folder("transfer-path"))?;
    seed_transfer(&db)?;
    let path = db.scheme().get_physical_table_path("donor")?.unwrap();
    let reader = db.get_transaction()?;
    assert_eq!(reader.count("other")?, 1);
    let error = thread::scope(|s| {
        s.spawn(|| {
            db.get_transaction()?
                .restore_table_from_the_other_file("records", TableSource::File(&path))
        })
        .join()
        .unwrap()
    })
    .unwrap_err();
    assert!(error.to_string().contains("one local transaction"));
    assert_eq!(reader.select::<_, i32>("records", 1)?.value()?, Some(11));
    assert_eq!(reader.select::<_, i32>("donor", 2)?.value()?, Some(22));
    Ok(())
}

fn exercise(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "other"])?;
    tx.insert("records", 1, vec![42u8; 16000])?;
    tx.insert_table("records", 2, 3)?
        .insert("nested", "value")?;
    let block = tx.insert_data_block("records", vec![34u8; 9000])?;
    tx.insert("other", 1, 100)?;
    tx.commit()?;
    let path = db.scheme().get_physical_table_path("records")?;
    assert_eq!(tx.select_data_block("records", block)?, vec![34u8; 9000]);
    assert_eq!(
        tx.select::<i32, Vec<u8>>("records", 1)?.value()?.unwrap(),
        vec![42u8; 16000]
    );
    tx.remove_all_keys("records")?;
    tx.rollback();
    assert_eq!(tx.count("records")?, 2);
    tx.insert("records", 3, "uncommitted")?;
    tx.insert("other", 1, 101)?;
    tx.remove_all_keys_with_recreation("records")?;
    assert_eq!(tx.count("records")?, 0);
    assert_eq!(tx.select_table("records", 2, 3)?.count(), 0);
    assert_eq!(tx.select::<_, i32>("other", 1)?.value()?, Some(101));
    tx.insert("records", 4, "after")?;
    tx.rollback();
    assert_eq!(tx.count("records")?, 0);
    assert_eq!(tx.select::<_, i32>("other", 1)?.value()?, Some(100));
    assert_eq!(db.scheme().get_physical_table_path("records")?, path);
    assert!(tx.select_data_block("records", block).is_err());
    tx.insert("records", 1, vec![7u8; 16000])?;
    tx.commit()?;
    assert_eq!(
        tx.select::<i32, Vec<u8>>("records", 1)?.value()?.unwrap(),
        vec![7u8; 16000]
    );
    tx.remove_all_keys_with_recreation("records")?;
    tx.insert("records", 5, "new")?;
    tx.commit()
}
fn verify(db: &DBreezeEngine) -> Result<()> {
    let t = db.get_transaction()?;
    assert_eq!(t.count("records")?, 1);
    assert_eq!(
        t.select::<_, String>("records", 5)?.value()?.as_deref(),
        Some("new")
    );
    assert_eq!(t.select::<_, i32>("other", 1)?.value()?, Some(100));
    Ok(())
}
#[test]
fn recreation_is_immediate_and_replaces_cached_bytes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    exercise(&db)?;
    verify(&db)?;
    let dir = folder("disk");
    exercise(&DBreezeEngine::open(&dir)?)?;
    verify(&DBreezeEngine::open(&dir)?)?;
    Ok(())
}
#[test]
fn recreation_respects_readers_and_other_tables() -> Result<()> {
    let dir = folder("busy");
    let e = DBreezeEngine::open(&dir)?;
    let mut tx = e.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, "before")?;
    tx.insert("b", 1, 11)?;
    tx.commit()?;
    tx.insert("a", 1, "draft")?;
    thread::scope(|s| -> Result<()> {
        let (ready, start) = std::sync::mpsc::channel();
        let (release, done) = std::sync::mpsc::channel();
        let engine = &e;
        let reader = s.spawn(move || -> Result<()> {
            let tx = engine.get_transaction()?;
            let held = tx.select::<_, String>("a", 1)?;
            ready.send(()).unwrap();
            done.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            assert_eq!(held.value()?.as_deref(), Some("before"));
            Ok(())
        });
        start
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert_eq!(
            tx.remove_all_keys_with_recreation("a").unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            tx.select::<_, String>("a", 1)?.value()?.as_deref(),
            Some("draft")
        );
        tx.remove_all_keys_with_recreation("b")?;
        release.send(()).unwrap();
        reader.join().unwrap()?;
        Ok(())
    })?;
    tx.remove_all_keys_with_recreation("a")?;
    tx.rollback();
    assert_eq!(tx.count("a")?, 0);
    assert_eq!(tx.count("b")?, 0);
    for name in ["a", "b"] {
        let path = e.scheme().get_physical_table_path(name)?.unwrap();
        assert_eq!(path.metadata()?.len(), 64);
        assert_eq!(path.with_extension("rol").metadata()?.len(), 0);
        assert_eq!(path.with_extension("rhp").metadata()?.len(), 0);
    }
    Ok(())
}
#[test]
fn local_and_remote_recreation_replay_from_incremental_backup() -> Result<()> {
    for remote in [false, true] {
        let base = folder("backup");
        let archive = base.join("archive");
        let target = base.join("target");
        let backup = Backup::new(&archive)?;
        let mut cfg = Configuration {
            folder: Some(base.join("data")),
            backup: Some(backup.clone()),
            ..Default::default()
        };
        if remote {
            cfg.folder = Some("data".into());
            cfg.remote = Some(Remote(Arc::new(RemoteTablesHandler::new(&base)?)));
        }
        exercise(&DBreezeEngine::with_config(cfg)?)?;
        backup.dispose()?;
        verify(&DBreezeEngine::open(base.join("data"))?)?;
        restore(&archive, &target)?;
        verify(&DBreezeEngine::open(target)?)?;
    }
    Ok(())
}

#[test]
fn clr_recreation_refreshes_previously_cached_visibility_roots() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for end in ["commit", "rollback"] {
        {
            let mut tx = db.get_transaction()?;
            tx.insert(end, 1, 11)?;
            tx.commit()?;
        }
        let mut tx = db.get_transaction()?;
        assert!(
            tx.select_with_read_visibility_scope::<i32, i32>(end, 1)?
                .exists()
        );
        tx.remove_all_keys_net8(Some(end), true)?;
        assert!(!tx.select::<i32, i32>(end, 1)?.exists());
        for attempt in 0..2 {
            for key in [1, 2] {
                assert!(
                    !tx.select_with_read_visibility_scope::<i32, i32>(end, key)?
                        .exists()
                );
            }
            tx.read_visibility_scope_modifier_generate_new_table_for_read = true;
            assert!(
                !tx.select_with_read_visibility_scope::<i32, i32>(end, 1)?
                    .exists()
            );
            tx.read_visibility_scope_modifier_generate_new_table_for_read = false;
            tx.insert(end, 2, attempt)?;
        }
        if end == "commit" {
            tx.commit()?;
        } else {
            tx.rollback_net8()?;
        }
        assert_eq!(
            tx.select_with_read_visibility_scope::<i32, i32>(end, 2)?
                .exists(),
            end == "commit"
        );
        assert!(
            !tx.select_with_read_visibility_scope::<i32, i32>(end, 1)?
                .exists()
        );
    }
    Ok(())
}

#[test]
fn native_clear_refreshes_scoped_reads_and_null_does_not_create_a_table() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let err = tx.remove_all_keys_net8(None, true).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
    tx.remove_all_keys_net8(Some("new"), true)?;
    assert!(
        !tx.select_with_read_visibility_scope::<i32, i32>("new", 1)?
            .exists()
    );
    tx.insert("new", 1, 55)?;
    tx.commit()?;
    assert!(
        tx.select_with_read_visibility_scope::<i32, i32>("new", 1)?
            .exists()
    );
    tx.remove_all_keys_with_recreation("new")?;
    assert!(
        !tx.select_with_read_visibility_scope::<i32, i32>("new", 1)?
            .exists()
    );
    Ok(())
}

#[test]
fn missing_donor_does_not_consume_the_live_table_or_create_an_empty_source() -> Result<()> {
    let dir = folder("missing-source");
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records", "absent"])?;
        tx.insert("records", 1, 11)?;
        tx.commit()?;
        let err = tx
            .restore_table_from_the_other_file_net8(Some("records"), Some("absent"), true)
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(!db.scheme().if_user_table_exists("absent")?);
        assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(11));
    }
    let db = DBreezeEngine::open(&dir)?;
    assert_eq!(db.get_transaction()?.count("records")?, 1);
    Ok(())
}

#[test]
fn restored_index_survives_reopen_before_or_after_replacement() -> Result<()> {
    for lifetime in ["kept", "before", "after"] {
        for finish in ["commit", "rollback", "drop"] {
            let dir = folder(&format!("restore-{lifetime}-{finish}"));
            let mut db = DBreezeEngine::open(&dir)?;
            {
                let mut tx = db.get_transaction()?;
                tx.insert("t", 1, 11)?;
                tx.commit()?;
            }
            if lifetime == "before" {
                drop(db);
                db = DBreezeEngine::open(&dir)?;
            }
            {
                let mut tx = db.get_transaction()?;
                tx.insert("donor", 2, 22)?;
                tx.insert("donor", 3, 33)?;
                tx.commit()?;
            }
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t", "donor"])?;
                tx.restore_table_from_the_other_file_net8(Some("t"), Some("donor"), true)?;
                match finish {
                    "commit" => tx.commit()?,
                    "rollback" => tx.rollback_net8()?,
                    "drop" => {}
                    _ => unreachable!(),
                }
            }
            if lifetime == "after" {
                drop(db);
                db = DBreezeEngine::open(&dir)?;
            }
            {
                let mut tx = db.get_transaction()?;
                assert_eq!(tx.count("t")?, 2);
                tx.insert("t", 4, 44)?;
                tx.commit()?;
            }
            drop(db);
            let db = DBreezeEngine::open(&dir)?;
            let read = db.get_transaction()?;
            assert_eq!(read.count("t")?, 3);
            assert_eq!(read.verify_table("t")?, 3);
            let rows = read
                .select_forward::<i32, i32>("t")?
                .map(|r| {
                    let r = r?;
                    Ok((r.key, r.value()?))
                })
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(
                rows,
                [(2, Some(22)), (3, Some(33)), (4, Some(44))],
                "{lifetime}, {finish}"
            );
        }
    }
    Ok(())
}

#[test]
fn explicit_storage_only_replay_matches_both_damaged_net8_files() -> Result<()> {
    let fixtures: Vec<_> = include_str!("restore-0111.hex").lines().collect();
    assert_eq!(fixtures.len(), 2);
    for (index, cold) in [true, false].into_iter().enumerate() {
        let dir = folder("restore-replay");
        let mut db = DBreezeEngine::open(&dir)?;
        {
            let mut tx = db.get_transaction()?;
            tx.insert("t", 1, 11)?;
            tx.commit()?;
        }
        let path = db.scheme().get_physical_table_path("t")?.unwrap();
        if cold {
            drop(db);
            db = DBreezeEngine::open(&dir)?;
            assert_eq!(db.get_transaction()?.count("t")?, 1);
        }
        {
            let mut tx = db.get_transaction()?;
            tx.insert("donor", 2, 22)?;
            tx.insert("donor", 3, 33)?;
            tx.commit()?;
        }
        {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["t", "donor"])?;
            tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
            assert_eq!(tx.count("t")?, 1);
            assert!(tx.read_replaced_table_net8("t").is_err());
            tx.rollback_net8()?;
        }
        // A cancelled draft may not overwrite the donor's read root.
        {
            let mut tx = db.get_transaction()?;
            tx.insert("t", 9, 99)?;
            tx.rollback();
        }
        {
            let mut tx = db.get_transaction()?;
            assert_eq!(tx.verify_table("t")?, 2);
            assert_eq!(tx.select::<i32, i32>("t", 3)?.value()?, Some(33));
            tx.insert("t", 4, 44)?;
            tx.commit()?;
        }
        drop(db);
        assert_eq!(
            dbreeze::utils::BytesProcessing::to_hex(&std::fs::read(path)?),
            fixtures[index]
        );
        let db = DBreezeEngine::open(&dir)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.count("t")?, 2);
        assert_eq!(tx.select::<i32, i32>("t", 2)?.exists(), !cold);
        assert!(!tx.select::<i32, i32>("t", 3)?.exists());
        assert_eq!(tx.select::<i32, i32>("t", 4)?.value()?, Some(44));
        assert_eq!(tx.verify_table("t").is_err(), cold);
        let view = tx.read_replaced_table_net8("t")?;
        assert_eq!(view.count(), 2);
        let keys = view
            .select_forward::<i32, i32>()
            .map(|r| Ok(r?.key))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(keys, if cold { vec![4] } else { vec![2, 4] });
        assert_eq!(
            view.min::<i32, i32>()?.unwrap().value()?,
            Some(if cold { 44 } else { 22 })
        );
        assert_eq!(view.max::<i32, i32>()?.unwrap().value()?, Some(44));
        assert_eq!(tx.verify_table("t").is_err(), cold);
    }
    Ok(())
}

#[test]
fn replacement_view_uses_physical_order_without_relaxing_normal_reads() -> Result<()> {
    let dir = folder("reverse-donor");
    let db = DBreezeEngine::open(&dir)?;
    for (name, keys) in [("t", [1, 2]), ("donor", [4, 3])] {
        let mut tx = db.get_transaction()?;
        for k in keys {
            tx.insert(name, k, k * 10)?;
        }
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["t", "donor"])?;
        tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.insert("t", 5, 50)?;
        tx.commit()?;
    }
    drop(db);
    let db = DBreezeEngine::open(&dir)?;
    let mut tx = db.get_transaction()?;
    for lazy in [true, false] {
        tx.values_lazy_loading_is_on = lazy;
        let view = tx.read_replaced_table_net8("t")?;
        assert_eq!(view.count(), 3);
        for k in 1..=4 {
            assert!(!view.select::<_, i32>(k)?.exists());
        }
        let last = view.select::<_, i32>(5)?;
        assert_eq!(last.is_value_loaded(), !lazy);
        assert_eq!(last.value()?, Some(50));
        let asc = view
            .select_forward::<i32, i32>()
            .map(|r| {
                let r = r?;
                Ok((r.key, r.value()?))
            })
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(asc, [(4, Some(40)), (3, Some(30)), (5, Some(50))]);
        let desc = view
            .select_backward::<i32, i32>()
            .map(|r| Ok(r?.key))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(desc, [5, 3, 4]);
        assert_eq!(view.min::<i32, i32>()?.unwrap().key, 4);
        assert_eq!(view.max::<i32, i32>()?.unwrap().key, 5);
        assert!(tx.select::<_, i32>("t", 1).is_err());
        assert!(tx.verify_table("t").is_err());
        let empty = tx.read_replaced_table_net8("absent")?;
        assert_eq!(empty.count(), 0);
        assert!(empty.min::<i32, i32>()?.is_none());
        assert!(empty.max::<i32, i32>()?.is_none());
        assert!(!empty.select::<_, i32>(1)?.exists());
    }
    Ok(())
}

#[test]
fn last_writer_branch_survives_in_place_edits_until_explicit_rollback() -> Result<()> {
    // The donor records have matching offsets and different final labels.
    // Only the branch visited by the previous writer can reuse stale labels.
    for (edit, cached) in [
        ("read", 20),
        ("update", 10),
        ("skip", 10),
        ("partial", 10),
        ("rollback", 0),
        ("resume", 10),
    ] {
        for branch in [10u8, 20] {
            let dir = folder(edit);
            let db = DBreezeEngine::open(&dir)?;
            for (name, first) in [("t", 1u8), ("donor", 3u8)] {
                for prefix in [10u8, 20] {
                    let mut tx = db.get_transaction()?;
                    tx.insert(name, [prefix, first], first)?;
                    tx.insert(name, [prefix, first + 1], first + 1)?;
                    tx.commit()?;
                }
            }
            {
                let mut tx = db.get_transaction()?;
                let key = [10u8, 1];
                let old = tx.select::<_, u8>("t", key)?.link_to_value().unwrap();
                if matches!(edit, "rollback" | "resume") {
                    tx.insert("t", key, 7u8)?;
                    tx.rollback_net8()?;
                    assert_eq!(tx.select::<_, u8>("t", key)?.value()?, Some(1));
                }
                let change = match edit {
                    "read" | "rollback" => None,
                    "skip" => Some(tx.insert_or_skip("t", key, 9u8, true)?),
                    "partial" => Some(tx.insert_part("t", key, [9u8], 0)?),
                    _ => Some(tx.insert("t", key, 9u8)?),
                };
                if let Some(result) = change {
                    assert_eq!(result.pointer, old);
                }
                tx.commit()?;
                let expected = if matches!(edit, "read" | "skip" | "rollback") {
                    1
                } else {
                    9
                };
                assert_eq!(tx.select::<_, u8>("t", key)?.value()?, Some(expected));
            }
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t", "donor"])?;
                tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
                tx.commit()?;
            }
            {
                let mut tx = db.get_transaction()?;
                tx.insert("t", [branch, 5], 5u8)?;
                tx.commit()?;
            }
            drop(db);
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            let view = tx.read_replaced_table_net8("t")?;
            assert_eq!(view.count(), 5);
            assert_eq!(
                view.select_forward::<Vec<u8>, u8>()
                    .collect::<Result<Vec<_>>>()?
                    .len(),
                5
            );
            assert_eq!(
                tx.verify_table("t").is_err(),
                branch == cached,
                "{edit} {branch}"
            );
            for prefix in [10u8, 20] {
                for k in [3u8, 4] {
                    let expected = (prefix != branch || branch != cached).then_some(k);
                    assert_eq!(
                        view.select::<_, u8>([prefix, k])?.value()?,
                        expected,
                        "{edit} {branch}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn graph_loaders_survive_failed_restore_and_detach_only_for_transferred_tables() -> Result<()> {
    use dbreeze::vector::Net8VectorTableParameters as Params;
    use std::rc::Rc;
    let dir = folder("graph-transfer");
    let db = DBreezeEngine::open(&dir)?;
    let names = ["target", "donor", "keep"];
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&names)?;
        for (i, name) in names.iter().enumerate() {
            tx.vectors_insert_net8(name, Some(&mut [(11 + i as i64, vec![1f32, 0.])]), None)?;
        }
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&names)?;
    let mut handles = Vec::new();
    for name in names {
        let f = Params::<f32> {
            get_item: Some(Rc::new(|_| Ok(Some(vec![1., 0.])))),
            ..Default::default()
        };
        let d = Params::<f64> {
            get_item: Some(Rc::new(|_| Ok(Some(vec![1., 0.])))),
            ..Default::default()
        };
        handles.push((
            Rc::downgrade(f.get_item.as_ref().unwrap()),
            Rc::downgrade(d.get_item.as_ref().unwrap()),
        ));
        assert_eq!(tx.vectors_count_net8(name, Some(&f), false)?, 1);
        assert_eq!(tx.vectors_count_net8(name, Some(&d), false)?, 1);
    }
    let attached = || {
        handles
            .iter()
            .map(|(f, d)| (f.upgrade().is_some(), d.upgrade().is_some()))
            .collect::<Vec<_>>()
    };
    assert_eq!(attached(), [(true, true); 3]);
    let missing = dir.join("absent");
    assert_eq!(
        tx.restore_table_from_the_other_file("target", TableSource::File(&missing))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(attached(), [(true, true); 3]);
    tx.restore_table_from_the_other_file("target", TableSource::Table("donor"))?;
    assert_eq!(attached(), [(false, false), (false, false), (true, true)]);
    assert_eq!(tx.vectors_count_net8::<f32>("donor", None, false)?, 0);
    assert_eq!(
        tx.vectors_search_similar_net8::<f32>("target", &mut [1., 0.], 1, None, true)?[0].0,
        12
    );
    tx.rollback();
    drop(tx);
    assert_eq!(attached(), [(false, false); 3]);
    Ok(())
}

#[test]
fn ordinary_replacement_protects_live_edits_and_replay_preserves_unrelated_ones() -> Result<()> {
    let dir = folder("pending-transfer");
    let db = DBreezeEngine::open(&dir)?;
    seed_transfer(&db)?;
    for name in ["records", "donor"] {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records", "donor", "other"])?;
        tx.insert(name, 7, 77)?;
        assert!(
            tx.restore_table_from_the_other_file("records", TableSource::Table("donor"))
                .is_err()
        );
        assert!(
            tx.restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)
                .is_err()
        );
        assert_eq!(tx.select::<_, i32>(name, 7)?.value()?, Some(77));
    }
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records", "donor", "other"])?;
        tx.insert("other", 7, 77)?;
        tx.restore_table_from_the_other_file_replay_net8(Some("records"), Some("donor"), true)?;
        tx.commit()?;
    }
    drop(db);
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, i32>("other", 7)?.value()?, Some(77));
    assert_eq!(tx.select::<_, i32>("records", 2)?.value()?, Some(22));
    assert_eq!(tx.verify_table("records")?, 1);
    Ok(())
}

#[test]
fn commit_leaves_a_clean_participants_files_untouched() -> Result<()> {
    use std::{
        fs,
        time::{Duration, SystemTime},
    };

    let dir = folder("clean-participant");
    let path = {
        let db = DBreezeEngine::open(&dir)?;
        seed_transfer(&db)?;
        db.scheme().get_physical_table_path("records")?.unwrap()
    };
    let files = [
        path.clone(),
        path.with_extension("rol"),
        path.with_extension("rhp"),
    ];
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for file in &files {
        fs::File::options()
            .write(true)
            .open(file)?
            .set_modified(stamp)?;
    }
    let snapshot = || -> Result<_> {
        files
            .iter()
            .map(|file| Ok((fs::read(file)?, fs::metadata(file)?.modified()?)))
            .collect::<Result<Vec<_>>>()
    };
    let original = snapshot()?;
    for mixed in [false, true] {
        for op in 0..17 {
            {
                let db = DBreezeEngine::open(&dir)?;
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["records", "other"])?;
                match op {
                    0 => assert!(!tx.remove_key("records", 99)?),
                    1 => assert!(tx.remove_returning("records", 99)?.is_none()),
                    2 => assert!(tx.change_key("records", 99, 98)?.is_none()),
                    3 => assert!(tx.insert_or_skip("records", 1, 44, true)?.was_updated),
                    4 => tx.technical_set_table_overwrite_is_not_allowed("records")?,
                    5 => assert!(tx.insert_part("records", 1, None::<i32>, 1).is_err()),
                    6 => assert!(tx.insert_part("records", 1, 2, u32::MAX).is_err()),
                    13..=16 => {
                        let mut bad = [0u8; 16];
                        bad[0] = 1;
                        match op {
                            13 => assert!(tx.update_data_block("records", bad, 3).is_err()),
                            14 => assert!(
                                tx.insert_nullable_data_block_with_fixed_address(
                                    "records",
                                    Some(bad),
                                    None
                                )
                                .is_err()
                            ),
                            15 => assert!(
                                tx.insert_data_block_net8("records", Some(&bad), Some(&[3]))
                                    .is_err()
                            ),
                            _ => assert!(
                                tx.insert_data_block_with_fixed_address_net8(
                                    "records",
                                    Some(&bad),
                                    3
                                )
                                .is_err()
                            ),
                        }
                    }
                    _ => {
                        let long = vec![0u8; 65536];
                        let key = vec![0x80u8, 0, 0, 1];
                        match op {
                            7 => assert!(tx.insert_part("records", long, 1, 0).is_err()),
                            8 => assert!(tx.insert("records", long, 4).is_err()),
                            9 => assert!(tx.remove_key("records", long).is_err()),
                            10 => assert!(tx.change_key("records", key, long).is_err()),
                            11 => assert!(tx.insert_null("records", long).is_err()),
                            _ => assert!(tx.insert_or_skip("records", long, 1, true).is_err()),
                        }
                    }
                }
                if mixed {
                    tx.insert("other", 3, 70 + op)?;
                }
                tx.commit()?;
            }
            for (file, (after, time)) in snapshot()?.iter().enumerate() {
                assert_eq!(*after, original[file].0, "data {file} {mixed} {op}");
                assert_eq!(*time, original[file].1, "time {file} {mixed} {op}");
            }
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(11));
            assert_eq!(
                tx.select::<i32, i32>("other", 3)?.value()?,
                Some(if mixed { 70 + op } else { 33 })
            );
        }
    }
    Ok(())
}

#[test]
fn replacement_keeps_the_destination_overwrite_policy_until_writer_release() -> Result<()> {
    for external in [false, true] {
        for mask in 0..if external { 2 } else { 4 } {
            for rollback_before in [false, true] {
                for rollback_after in [false, true] {
                    let dir = folder("restore-policy");
                    let path = dir.join("external");
                    {
                        let db = DBreezeEngine::open(&dir)?;
                        seed_transfer(&db)?;
                        if external {
                            let donor = db.scheme().get_physical_table_path("donor")?.unwrap();
                            drop(db);
                            std::fs::copy(donor, &path)?;
                        }
                    }
                    let db = DBreezeEngine::open(&dir)?;
                    {
                        let mut tx = db.get_transaction()?;
                        tx.synchronize_tables(&["records", "donor"])?;
                        if mask & 1 != 0 {
                            tx.technical_set_table_overwrite_is_not_allowed("records")?;
                        }
                        if mask & 2 != 0 {
                            tx.technical_set_table_overwrite_is_not_allowed("donor")?;
                        }
                        if rollback_before {
                            tx.rollback();
                        } else {
                            tx.commit()?;
                        }
                        let source = if external {
                            TableSource::File(&path)
                        } else {
                            TableSource::Table("donor")
                        };
                        tx.restore_table_from_the_other_file("records", source)?;
                        let old = tx
                            .select::<i32, i32>("records", 2)?
                            .link_to_value()
                            .unwrap();
                        let new = tx.insert("records", 2, 44)?.pointer;
                        assert_eq!(old != new, mask & 1 != 0, "external={external} mask={mask}");
                        let direct = tx.select_direct::<i32, i32>("records", old)?.value()?;
                        assert_eq!(direct, Some(if mask & 1 != 0 { 22 } else { 44 }));
                        if rollback_after {
                            tx.rollback();
                        } else {
                            tx.commit()?;
                        }
                    }
                    let mut tx = db.get_transaction()?;
                    let row = tx.select::<i32, i32>("records", 2)?;
                    assert_eq!(row.value()?, Some(if rollback_after { 22 } else { 44 }));
                    let old = row.link_to_value().unwrap();
                    assert_eq!(tx.insert("records", 2, 55)?.pointer, old);
                    tx.rollback();
                }
            }
        }
    }
    Ok(())
}

#[test]
fn empty_operations_do_not_release_an_edited_block_for_replacement() -> Result<()> {
    for name in ["records", "donor"] {
        for append in [false, true] {
            for commit in [false, true] {
                let dir = folder("restore-block-edit");
                let db = DBreezeEngine::open(&dir)?;
                seed_transfer(&db)?;
                let pointer = {
                    let mut seed = db.get_transaction()?;
                    let ptr = seed.insert_data_block_with_fixed_address(name, None, "before")?;
                    seed.insert(name, 5, ptr)?;
                    seed.commit()?;
                    ptr
                };
                let source = db.scheme().get_physical_table_path("donor")?.unwrap();
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["records", "donor", "other"])?;
                    if append {
                        tx.technical_set_table_overwrite_is_not_allowed(name)?;
                    }
                    // Change only a block, with no change to the index tree.
                    let ptr = tx.insert_data_block_with_fixed_address(
                        name,
                        Some(pointer),
                        "changed payload",
                    )?;
                    assert_eq!(ptr, pointer);
                    assert!(!tx.remove_key(name, 99)?);
                    assert_eq!(tx.remove_returning(name, 99)?, None);
                    assert!(tx.change_key(name, 99, 98)?.is_none());
                    assert!(tx.insert_or_skip(name, 5, 0, true)?.was_updated);
                    tx.insert("other", 7, 77)?;
                    for result in [
                        tx.restore_table_from_the_other_file(
                            "records",
                            TableSource::Table("donor"),
                        ),
                        tx.restore_table_from_the_other_file_net8(
                            Some("records"),
                            Some("donor"),
                            true,
                        ),
                    ] {
                        let error = result.unwrap_err();
                        assert_eq!(
                            dbreeze::utils::FieldError::from_io(&error),
                            Some(dbreeze::utils::FieldError::InvalidOperation)
                        );
                    }
                    assert!(source.exists());
                    assert_eq!(
                        tx.select_data_block_with_fixed_address::<String>(name, pointer)?,
                        "changed payload"
                    );
                    if commit {
                        tx.commit()?;
                    } else {
                        tx.rollback();
                    }
                }
                drop(db);
                let db = DBreezeEngine::open(&dir)?;
                let tx = db.get_transaction()?;
                assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(11));
                assert_eq!(tx.select::<i32, i32>("donor", 2)?.value()?, Some(22));
                assert_eq!(
                    tx.select::<i32, i32>("other", 7)?.value()?,
                    commit.then_some(77)
                );
                let stored = tx.select::<i32, dbreeze::BlockAddress>(name, 5)?.value()?;
                assert_eq!(stored, Some(pointer));
                assert_eq!(
                    tx.select_data_block_with_fixed_address::<String>(name, pointer)?,
                    if commit { "changed payload" } else { "before" }
                );
            }
        }
    }
    Ok(())
}

#[test]
fn restore_after_noop_discards_only_clean_participants() -> Result<()> {
    for commit in [false, true] {
        for clr in [false, true] {
            let dir = folder("clean-restore");
            {
                let db = DBreezeEngine::open(&dir)?;
                seed_transfer(&db)?;
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["records", "donor", "other"])?;
                tx.insert("other", 7, 77)?;
                assert!(tx.insert_or_skip("records", 1, 44, true)?.was_updated);
                assert!(tx.insert_part("records", 1, None::<i32>, 1).is_err());
                assert!(tx.change_key("donor", 8, 9)?.is_none());
                assert!(!tx.remove_key("donor", 99)?);
                if clr {
                    tx.restore_table_from_the_other_file_net8(
                        Some("records"),
                        Some("donor"),
                        true,
                    )?;
                } else {
                    tx.restore_table_from_the_other_file("records", TableSource::Table("donor"))?;
                }
                assert!(!tx.select::<i32, i32>("records", 1)?.exists());
                assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
                assert_eq!(tx.count("donor")?, 0);
                if commit {
                    tx.commit()?;
                } else {
                    tx.rollback();
                }
            }
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            assert!(!tx.select::<i32, i32>("records", 1)?.exists());
            assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
            assert_eq!(tx.select::<i32, i32>("other", 7)?.exists(), commit);
        }
    }
    Ok(())
}

#[test]
fn restore_after_noop_distinguishes_missing_and_recreated_empty_donors() -> Result<()> {
    let dir = folder("clean-donor");
    {
        let db = DBreezeEngine::open(&dir)?;
        seed_transfer(&db)?;
        let from = db.scheme().get_physical_table_path("donor")?.unwrap();
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records", "donor"])?;
        tx.restore_table_from_the_other_file("records", TableSource::Table("donor"))?;
        assert_eq!(tx.count("donor")?, 0);
        assert!(!from.exists());
        assert!(!tx.remove_key("records", 99)?);
        assert_eq!(
            tx.restore_table_from_the_other_file("records", TableSource::Table("donor"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::NotFound
        );
        assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
        // Opening the old donor for writing creates a valid empty tree.
        // Only the next explicit restore replaces the destination with it.
        assert!(!tx.remove_key("donor", 99)?);
        assert!(from.exists());
        assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
        tx.restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)?;
        tx.rollback();
        assert!(!from.exists());
        assert_eq!(tx.count("records")?, 0);
    }
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.count("records")?, 0);
    assert_eq!(tx.select::<i32, i32>("other", 3)?.value()?, Some(33));
    Ok(())
}

#[test]
fn restore_after_noop_protects_local_and_queued_wabi_edits() -> Result<()> {
    use dbreeze::utils::FieldError;
    for (name, clean) in [("records", "donor"), ("donor", "records")] {
        for deferred in [false, true] {
            let dir = folder("clean-wabi");
            let db = DBreezeEngine::open(&dir)?;
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["records", "donor"])?;
                tx.insert(clean, 1, 11)?;
                tx.commit()?;
                tx.text_insert_net8(Some(name), Some(&[4]), None, Some("green"), deferred, 3)?;
                assert!(!tx.remove_key(clean, 99)?);
                let error = tx
                    .restore_table_from_the_other_file("records", TableSource::Table("donor"))
                    .unwrap_err();
                assert_eq!(
                    FieldError::from_io(&error),
                    Some(FieldError::InvalidOperation)
                );
                tx.commit()?;
                if deferred {
                    assert_eq!(db.pending_index_tasks()?, 1);
                    assert!(!tx.remove_key(clean, 99)?);
                    let error = tx
                        .restore_table_from_the_other_file_net8(
                            Some("records"),
                            Some("donor"),
                            true,
                        )
                        .unwrap_err();
                    assert_eq!(
                        FieldError::from_io(&error),
                        Some(FieldError::InvalidOperation)
                    );
                }
            }
            db.wait_for_text_indexing()?;
            drop(db);
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            assert_eq!(
                tx.text_search(name, "", "green", true)?
                    .document_ids()
                    .count(),
                1
            );
            assert_eq!(tx.select::<i32, i32>(clean, 1)?.value()?, Some(11));
        }
    }
    Ok(())
}

#[test]
fn replacement_rejects_participant_edits_then_preserves_the_independent_log() -> Result<()> {
    for name in ["records", "donor"] {
        for edit in ["row", "nested", "batch"] {
            for commit in [false, true] {
                let dir = folder("pending-retry");
                let db = DBreezeEngine::open(&dir)?;
                seed_transfer(&db)?;
                let from = db.scheme().get_physical_table_path("donor")?.unwrap();
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["records", "donor", "other"])?;
                match edit {
                    "row" => {
                        tx.insert(name, 6, 66)?;
                    }
                    "nested" => {
                        tx.insert_table(name, 6, 0)?.insert(8, 88)?;
                    }
                    _ => tx.insert_random_key_sorter(name, 6, 66)?,
                }
                // A clean writer on the other side must not mask this edit.
                let (clean, existing) = if name == "records" {
                    ("donor", 1)
                } else {
                    ("records", 2)
                };
                assert!(!tx.remove_key(clean, 99)?);
                assert!(tx.remove_returning(name, 99)?.is_none());
                assert!(tx.change_key(name, 99, 98)?.is_none());
                assert!(tx.insert_or_skip(name, existing, 123, true)?.was_updated);
                let error = tx
                    .restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)
                    .unwrap_err();
                assert_eq!(
                    dbreeze::utils::FieldError::from_io(&error),
                    Some(dbreeze::utils::FieldError::InvalidOperation)
                );
                assert!(from.exists());
                if commit {
                    tx.commit()?
                } else {
                    tx.rollback()
                }
                assert_eq!(tx.select::<i32, i32>("records", 1)?.value()?, Some(11));
                assert_eq!(tx.select::<i32, i32>("donor", 2)?.value()?, Some(22));
                assert_eq!(tx.select::<i32, Vec<u8>>(name, 6)?.exists(), commit);
                tx.insert("other", 7, 77)?;
                tx.restore_table_from_the_other_file("records", TableSource::Table("donor"))?;
                assert_eq!(tx.count("donor")?, 0);
                assert!(!from.exists());
                assert_eq!(
                    tx.restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)
                        .unwrap_err()
                        .kind(),
                    std::io::ErrorKind::NotFound
                );
                tx.commit()?;
                drop(tx);
                drop(db);
                let db = DBreezeEngine::open(&dir)?;
                let tx = db.get_transaction()?;
                assert_eq!(tx.select::<i32, i32>("other", 7)?.value()?, Some(77));
                assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
                let changed = if edit == "nested" {
                    tx.select_table("records", 6, 0)?.select::<i32>(8)? == Some(88)
                } else {
                    tx.select::<i32, i32>("records", 6)?.value()? == Some(66)
                };
                assert_eq!(changed, commit && name == "donor");
            }
        }
    }
    Ok(())
}

#[test]
fn pending_replacement_releases_files_only_after_validation() -> Result<()> {
    let dir = folder("pending-validation");
    let db = DBreezeEngine::open(&dir)?;
    seed_transfer(&db)?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "donor", "other"])?;
    tx.insert("records", 1, 100)?;
    tx.insert("other", 3, 300)?;
    assert!(
        tx.restore_table_from_the_other_file_replay_net8(Some("records"), Some("records"), true)
            .is_err()
    );
    assert!(!tx.is_terminated());
    tx.commit()?;
    drop(tx);
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, i32>("records", 1)?.value()?, Some(100));
    assert_eq!(tx.select::<_, i32>("other", 3)?.value()?, Some(300));
    Ok(())
}

#[test]
fn pending_donor_fails_only_on_explicit_completion_after_replay() -> Result<()> {
    use dbreeze::exceptions::TableNotOperableException;
    for end in ["commit", "rollback", "dispose", "drop"] {
        let dir = folder(end);
        let db = DBreezeEngine::open(&dir)?;
        seed_transfer(&db)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records", "donor"])?;
        tx.insert("donor", 2, 222)?;
        tx.restore_table_from_the_other_file_replay_net8(Some("records"), Some("donor"), true)?;
        assert!(db.is_operable());
        match end {
            "commit" => {
                assert!(
                    tx.commit()
                        .unwrap_err()
                        .to_string()
                        .contains("Transaction commit failed")
                );
                assert_eq!(
                    db.db_is_operable_reason(),
                    "TransactionsCoordinator.Commit tablesForTransaction.Count > 1"
                );
                tx.dispose_net8()?;
            }
            "rollback" => {
                let e = tx.rollback_net8().unwrap_err();
                assert!(e.get_ref().unwrap().is::<TableNotOperableException>());
                assert_eq!(
                    db.db_is_operable_reason(),
                    "TransactionsCoordinator.Rollback tablesForTransaction.Count > 1"
                );
                tx.dispose_net8()?;
            }
            "dispose" => {
                let e = tx.dispose_net8().unwrap_err();
                assert!(e.get_ref().unwrap().is::<TableNotOperableException>());
                assert!(db.is_operable());
                drop(db.get_transaction()?);
            }
            _ => {
                drop(tx);
                assert!(db.is_operable());
            }
        }
        drop(db);
        let db = DBreezeEngine::open(&dir)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.select::<_, i32>("records", 2)?.value()?, Some(22));
        assert_eq!(tx.verify_table("records")?, 1);
    }
    Ok(())
}

#[test]
fn pending_target_replay_preserves_the_overlapping_node_error_and_retry() -> Result<()> {
    let dir = folder("pending-short");
    let db = DBreezeEngine::open(&dir)?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["t", "donor"])?;
    tx.insert("t", 1u8, 11u8)?;
    tx.insert("t", 2u8, 22u8)?;
    tx.insert("donor", 3u8, 33u8)?;
    tx.commit()?;
    tx.insert("t", 1u8, 99u8)?;
    tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
    assert!(
        tx.count("t")
            .unwrap_err()
            .to_string()
            .contains("FSR.WriteByOffset")
    );
    assert_eq!(tx.count("t")?, 1);
    tx.rollback_net8()?;
    assert_eq!(tx.count("t")?, 1);
    drop(tx);
    let mut tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, u8>("t", 3u8)?.value()?, Some(33));
    tx.synchronize_tables(&["t"])?;
    assert!(tx.select::<_, u8>("t", 3u8).is_err());
    Ok(())
}

#[test]
fn consecutive_replacements_separate_write_counts_and_variable_width_leaves() -> Result<()> {
    for replay in [false, true] {
        let dir = folder(if replay { "repeated-clr" } else { "repeated" });
        let db = DBreezeEngine::open(&dir)?;
        for (name, keys) in [
            ("t", &["ab", "ac"][..]),
            ("mid", &["q"]),
            ("donor", &["a444", "a333"]),
        ] {
            let mut tx = db.get_transaction()?;
            for key in keys {
                tx.insert(
                    name,
                    *key,
                    vec![*key.as_bytes().last().unwrap(); 6 - key.len()],
                )?;
            }
            tx.commit()?;
        }
        for source in ["mid", "donor"] {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["t", source])?;
            let before = if source == "mid" || replay { 2 } else { 1 };
            assert_eq!(tx.count("t")?, before);
            if replay {
                tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some(source), true)?;
            } else {
                tx.restore_table_from_the_other_file_net8(Some("t"), Some(source), true)?;
            }
            assert_eq!(
                tx.count("t")?,
                if replay {
                    before
                } else if source == "mid" {
                    1
                } else {
                    2
                }
            );
            tx.commit()?;
            drop(tx);
            assert_eq!(
                db.get_transaction()?.count("t")?,
                if source == "mid" { 1 } else { 2 }
            );
        }
        {
            let mut tx = db.get_transaction()?;
            tx.insert("t", "a555", vec![5u8])?;
            tx.commit()?;
        }
        drop(db);
        let db = DBreezeEngine::open(&dir)?;
        let tx = db.get_transaction()?;
        let view = tx.read_replaced_table_net8("t")?;
        assert_eq!(view.count(), 3);
        for key in ["ab", "ac", "abbb", "accc"] {
            assert!(!view.select::<_, Vec<u8>>(key)?.exists());
        }
        let rows = view
            .select_forward::<String, Vec<u8>>()
            .map(|r| Ok(r?.key))
            .collect::<Result<Vec<_>>>()?;
        if replay {
            // The new edge '5' sorts before the stale edges 'b' and 'c'.
            assert_eq!(rows, ["a555", "a444", "a333"]);
            assert!(tx.select::<_, Vec<u8>>("t", "ab").is_err());
            assert!(tx.verify_table("t").is_err());
        } else {
            assert_eq!(rows, ["a333", "a444", "a555"]);
            assert_eq!(tx.verify_table("t")?, 3);
        }
        assert_eq!(view.select::<_, Vec<u8>>("a333")?.exists(), !replay);
    }
    Ok(())
}

#[test]
fn replacement_view_rejects_bad_parents_addresses_and_duplicate_labels() -> Result<()> {
    for problem in ["parent", "address", "duplicate", "undercount"] {
        let dir = folder(problem);
        let (path, record) = {
            let db = DBreezeEngine::open(&dir)?;
            let mut tx = db.get_transaction()?;
            let first = tx.insert("t", "ab", 1)?.pointer;
            tx.insert("t", "ac", 2)?;
            tx.commit()?;
            (
                db.scheme().get_physical_table_path("t")?.unwrap(),
                u64::from_be_bytes(first) as usize,
            )
        };
        let mut bytes = std::fs::read(&path)?;
        let ptr = |data: &[u8]| data.iter().fold(0usize, |a, &b| (a << 8) | usize::from(b));
        let root = ptr(&bytes[2..7]);
        let child = ptr(&bytes[root + 9..root + 14]);
        match problem {
            "parent" => {
                assert_eq!(&bytes[record + 7..record + 9], b"ab");
                bytes[record + 7] = b'z';
            }
            "address" => bytes[child + 9..child + 14].fill(0xff),
            "duplicate" => bytes[child + 14] = bytes[child + 7],
            "undercount" => bytes[14] = 1,
            _ => unreachable!(),
        }
        std::fs::write(&path, bytes)?;
        let db = DBreezeEngine::open(&dir)?;
        let tx = db.get_transaction()?;
        let view = tx.read_replaced_table_net8("t")?;
        if problem != "undercount" {
            assert!(view.select::<_, i32>("ab").is_err(), "{problem}");
        }
        let mut rows = view.select_forward::<String, i32>();
        assert!(rows.any(|r| r.is_err()), "{problem}");
        assert!(rows.next().is_none());
        assert!(tx.verify_table("t").is_err());
    }
    Ok(())
}

#[test]
fn missing_internal_donor_requires_explicit_replay_to_replace_the_target() -> Result<()> {
    let dir = folder("empty-donor");
    let db = DBreezeEngine::open(&dir)?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("t", 7, 77)?;
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["t", "missing"])?;
        tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("missing"), true)?;
        tx.rollback_net8()?;
    }
    assert!(db.scheme().if_user_table_exists("missing")?);
    assert_eq!(db.get_transaction()?.count("t")?, 0);
    drop(db);
    let db = DBreezeEngine::open(&dir)?;
    assert_eq!(db.get_transaction()?.verify_table("t")?, 0);
    Ok(())
}

#[test]
fn first_write_after_restoration_preserves_both_donor_rows() -> Result<()> {
    let dir = folder("restored-writer");
    {
        let db = DBreezeEngine::open(&dir)?;
        {
            let mut seed = db.get_transaction()?;
            seed.synchronize_tables(&["records", "donor"])?;
            seed.insert("records", 1, 11)?;
            seed.insert("donor", 2, 22)?;
            seed.insert("donor", 3, 33)?;
            seed.commit()?;
        }
        {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["records", "donor"])?;
            tx.restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)?;
            assert_eq!(tx.count("records")?, 2);
            assert_eq!(tx.select::<i32, i32>("records", 2)?.value()?, Some(22));
            assert_eq!(
                tx.select_with_read_visibility_scope::<i32, i32>("records", 2)?
                    .value()?,
                Some(22)
            );
            tx.insert("records", 4, 44)?;
            tx.rollback_net8()?;
        }
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.count("records")?, 2);
        tx.insert("records", 4, 44)?;
        tx.commit()?;
    }
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.verify_table("records")?, 3);
    for key in 2..=4 {
        assert_eq!(
            tx.select::<i32, i32>("records", key)?.value()?,
            Some(key * 11)
        );
    }
    Ok(())
}
