use dbreeze::{DBreezeEngine, Result, VerifiedDiskPlacement, backup::Backup};
use std::{fs, path::PathBuf, sync::Barrier};

fn root(name: &str) -> Result<PathBuf> {
    std::path::absolute(format!(
        ".artifacts/test/registration-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn concurrent_provisioning_publishes_one_complete_registration() -> Result<()> {
    let root = root("provision")?;
    let placement = VerifiedDiskPlacement::new(root.join("db"), vec![])?;
    let ready = Barrier::new(8);
    let winners = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    ready.wait();
                    placement.create_registered().is_ok()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| usize::from(worker.join().unwrap()))
            .sum::<usize>()
    });
    assert_eq!(winners, 1);
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    assert_eq!(fs::read_dir(root.join("db"))?.count(), 6);
    let capture = placement.capture_closed_file_set()?;
    assert!(placement.create_registered().is_err());
    assert_eq!(capture, placement.capture_closed_file_set()?);
    let db = placement.open_registered(placement.configuration())?;
    assert!(placement.unregister(None).is_err());
    assert!(placement.capture_closed_file_set().is_err());
    drop(db);
    placement.unregister(None)?;
    assert!(DBreezeEngine::open_registered(placement.configuration()).is_err());
    Ok(())
}

#[test]
fn placement_refuses_wrong_rules_or_missing_archive_before_writing() -> Result<()> {
    let root = root("rules")?;
    let db = root.join("db");
    let rules = vec![
        ("temp*".into(), None),
        ("*".into(), Some(root.join("cold"))),
    ];
    let placement = VerifiedDiskPlacement::new(&db, rules)?;
    let mut cfg = placement.configuration();
    cfg.alternative_locations.reverse();
    assert!(placement.open(cfg).is_err());
    assert!(!db.exists());
    assert!(VerifiedDiskPlacement::new("relative", vec![]).is_err());
    assert!(VerifiedDiskPlacement::new(&db, vec![("*".into(), None), ("*".into(), None)]).is_err());
    placement.create_registered()?;
    let before = placement.capture_closed_file_set()?;
    let archive = root.join("archive");
    let backup = Backup::new(&archive)?;
    fs::remove_dir(&archive)?;
    assert!(placement.unregister(Some(&backup)).is_err());
    assert!(!archive.exists());
    assert_eq!(before, placement.capture_closed_file_set()?);
    Ok(())
}

#[test]
fn registered_bm25_queue_is_lazy_reusable_and_checked() -> Result<()> {
    use dbreeze::text_bm25::{Definition, Document};
    let home = root("bm25")?.join("db");
    let queue = home.join("_DBreezeBM25Indexer");
    let placement = VerifiedDiskPlacement::new(&home, vec![])?;
    placement.create_registered()?;
    let db = placement.open_registered(placement.configuration())?;
    let name = "articles/Текст";
    {
        let mut tx = db.get_transaction()?;
        tx.text_bm25_create(name, &Definition::default())?;
        tx.commit()?;
        tx.text_bm25_remove_deferred(name, 0)?;
        tx.rollback();
    }
    assert!(!queue.try_exists()?);
    let mut size = 0;
    for id in 1..=16 {
        {
            let mut tx = db.get_transaction()?;
            tx.text_bm25_insert_deferred(
                name,
                Document {
                    id,
                    text: [("body".into(), "later".into())].into(),
                    ..Default::default()
                },
            )?;
            tx.commit()?;
        }
        db.wait_for_text_indexing()?;
        let length = fs::metadata(&queue)?.len();
        if id > 1 {
            assert_eq!(length, size);
        }
        size = length;
    }
    #[cfg(windows)]
    let reference = db.capture_windows_file_set(4)?;
    drop(db);
    placement.capture_closed_file_set()?;
    let archives = home.with_file_name("archive");
    let restored = home.with_file_name("restored");
    fs::create_dir(&archives)?;
    dbreeze::backup::write_changes(&home, None, &archives.join("dbreeze_ibp_1.ibp"))?;
    dbreeze::backup::restore(&archives, &restored)?;
    for ext in ["", "rol", "rhp"] {
        let file = queue.with_extension(ext);
        assert_eq!(
            fs::read(&file)?,
            fs::read(restored.join(file.file_name().unwrap()))?
        );
    }
    #[cfg(windows)]
    let db = placement.open_pinned(placement.configuration(), &reference)?;
    #[cfg(not(windows))]
    let db = placement.open_registered(placement.configuration())?;
    assert_eq!(db.get_transaction()?.text_bm25_verify(name)?.count, 16);
    drop(db);
    let undo = queue.with_extension("rol");
    fs::rename(&undo, home.join("held"))?;
    assert!(
        placement
            .open_registered(placement.configuration())
            .is_err()
    );
    assert!(placement.capture_closed_file_set().is_err());
    assert!(!undo.try_exists()?);
    fs::rename(home.join("held"), &undo)?;
    #[cfg(windows)]
    {
        fs::rename(&queue, home.join("saved"))?;
        fs::copy(home.join("saved"), &queue)?;
        assert!(
            placement
                .open_pinned(placement.configuration(), &reference)
                .is_err()
        );
    }
    Ok(())
}
