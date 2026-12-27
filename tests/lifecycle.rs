use dbreeze::{
    Configuration, DBreezeEngine, DBreezeRemoteEngine, Net8Configuration, Result, StorageMode,
    backup::Backup,
    exceptions::{DBreezeErrorCode, DBreezeException},
    remote::{Remote, RemoteTablesHandler},
    utils::FieldError,
};
use std::sync::Arc;

fn root() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::path::PathBuf::from(".artifacts/test").join(format!(
        "status-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
#[test]
fn configuration_and_disposal_match_net8() -> Result<()> {
    use StorageMode::*;
    let independent = dbreeze::VectorLayerConfiguration::default();
    assert_eq!(independent.dense, 1000);
    assert_eq!(dbreeze::LockMode::Exclusive as i32, 0);
    assert_eq!(dbreeze::LockMode::Shared as i32, 1);
    let mut config = Configuration::default();
    assert_eq!(config.storage(), Memory);
    assert!(config.set_storage(Disk).is_err());
    config.folder = Some("tenant".into());
    assert_eq!(config.storage(), Disk);
    assert!(config.set_storage(RemoteInstance).is_err());
    config.remote = Some(Remote(Arc::new(RemoteTablesHandler::new(root())?)));
    assert_eq!(config.storage(), RemoteInstance);
    config.set_storage(Disk)?;
    assert!(config.remote.is_none());
    config.set_storage(Memory)?;
    assert!(config.folder.is_none());
    let mut result = format!(
        "{} {} {} {}\n",
        Disk as u8, Memory as u8, RemoteInstance as u8, config.vector_layer_config.dense
    );
    let engine = DBreezeEngine::with_config(config)?;
    let observer = engine.status();
    let snapshot = || {
        format!(
            "{} {} [{}]\n",
            u8::from(observer.is_operable()),
            u8::from(observer.disposed()),
            observer.db_is_operable_reason()
        )
    };
    assert_eq!(engine.db_is_operable_reason(), "");
    result += &snapshot();
    drop(engine);
    result += &snapshot();
    assert_eq!(
        result.trim_end(),
        include_str!("lifecycle.txt").replace('\r', "").trim_end()
    );
    Ok(())
}
#[test]
fn failed_commit_preserves_reason_until_disposal() -> Result<()> {
    let dir = root();
    let backup = Backup::new(dir.join("archive"))?;
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(dir.join("db")),
        backup: Some(backup.clone()),
        ..Default::default()
    })?;
    let other = DBreezeEngine::with_config(Configuration {
        folder: Some(dir.join("other")),
        backup: Some(Backup::new(dir.join("busy"))?),
        ..Default::default()
    })?;
    let status = db.status();
    {
        let mut tx = db.get_transaction()?;
        tx.insert("t", 1, 1)?;
        tx.commit()?;
        tx.insert("t", 1, 2)?;
        backup.set_backup_folder_name(dir.join("busy"))?;
        assert!(tx.commit().is_err());
    }
    assert!(!status.is_operable());
    assert!(!status.disposed());
    assert_eq!(
        db.db_is_operable_reason(),
        "TransactionsCoordinator.Commit tablesForTransaction.Count = 1"
    );
    assert_eq!(status.db_is_operable_reason(), db.db_is_operable_reason());
    for result in [
        db.get_transaction(),
        db.get_transaction_with_lock(dbreeze::LockMode::Exclusive, &["t"]),
    ] {
        let failure = result.err().unwrap();
        let exception = DBreezeException::from_io(&failure).unwrap();
        assert_eq!(exception.code, DBreezeErrorCode::DatabaseUnavailable);
        assert!(
            exception
                .to_string()
                .ends_with(status.db_is_operable_reason())
        );
        assert!(std::error::Error::source(exception).is_some());
    }
    drop(other);
    drop(db);
    assert!(status.disposed());
    assert_eq!(status.db_is_operable_reason(), "DBreezeEngine.Dispose");
    let reopened = DBreezeEngine::open(dir.join("db"))?;
    assert_eq!(
        reopened
            .get_transaction()?
            .select::<i32, i32>("t", 1)?
            .value()?,
        Some(1)
    );
    Ok(())
}

#[test]
fn net8_configuration_retains_folder_and_resets_backup() -> Result<()> {
    use StorageMode::*;
    let mut config = Configuration::net8();
    assert_eq!(config.storage(), Disk);
    assert!(config.database_folder().as_os_str().is_empty());
    let first = config.backup.clone().unwrap();
    first.set_incremental_backup_file_interval_min(60)?;
    config.set_backup(None);
    assert_eq!(
        config
            .backup
            .as_ref()
            .unwrap()
            .incremental_backup_file_interval_min()?,
        1440
    );
    assert_eq!(first.incremental_backup_file_interval_min()?, 60);
    let path = root();
    config.set_database_folder(&path);
    config.set_storage(Memory)?;
    assert_eq!(config.database_folder(), path);
    let dir = path.join("data");
    config.set_database_folder(&dir);
    assert_eq!(config.storage(), Memory);
    {
        let db = DBreezeEngine::with_config(config.clone())?;
        let mut tx = db.get_transaction()?;
        tx.insert("t", 1, 23)?;
        tx.commit()?;
    }
    assert!(!path.exists());
    config.set_storage(Disk)?;
    assert_eq!(config.database_folder(), dir);
    let _db = DBreezeEngine::with_config(config)?;
    assert!(dir.join("_DBreezeSchema").is_file());
    Ok(())
}

#[test]
fn empty_and_whitespace_paths_fail_before_system_tables_are_opened() -> Result<()> {
    for name in ["", " ", "\t\n", "\u{0085}\u{a0}\u{2003}\u{2028}\u{3000}"] {
        let error = DBreezeEngine::open(name).err().unwrap();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(FieldError::from_io(&error), Some(FieldError::Argument));
    }
    let dir = root();
    std::fs::create_dir_all(&dir)?;
    let occupied = dir.join("occupied");
    std::fs::write(&occupied, b"preserve")?;
    for result in [
        DBreezeEngine::with_config(Configuration::net8()),
        DBreezeEngine::open(&occupied),
        DBreezeEngine::open(occupied.join("child")),
    ] {
        let error = result.err().unwrap();
        let exception = DBreezeException::from_io(&error).unwrap();
        assert_eq!(exception.code, DBreezeErrorCode::CreateDatabaseFolder);
        assert!(std::error::Error::source(exception).is_some());
    }
    assert_eq!(std::fs::read(&occupied)?, b"preserve");
    Ok(())
}

#[test]
fn clr_constructor_rejects_null_and_remote_before_touching_the_folder() -> Result<()> {
    let code = |e: std::io::Error| FieldError::from_io(&e).unwrap();
    assert_eq!(
        code(DBreezeEngine::open_net8(None).err().unwrap()),
        FieldError::Argument
    );
    assert_eq!(
        code(DBreezeEngine::with_config_net8(None).err().unwrap()),
        FieldError::ArgumentNull
    );
    assert_eq!(
        code(DBreezeRemoteEngine::new_net8(None).err().unwrap()),
        FieldError::ArgumentNull
    );
    let path = root();
    let mut cfg = Net8Configuration {
        storage: StorageMode::RemoteInstance as i32,
        dbreeze_data_folder_name: Some(path.clone()),
        ..Default::default()
    };
    assert_eq!(
        code(DBreezeEngine::with_config_net8(Some(&cfg)).err().unwrap()),
        FieldError::InvalidOperation
    );
    cfg.storage = -1;
    let err = DBreezeEngine::with_config_net8(Some(&cfg)).err().unwrap();
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        DBreezeErrorCode::DatabaseNotOperable
    );
    assert!(!path.exists());
    cfg.storage = StorageMode::Disk as i32;
    cfg.alternative_tables_locations = Some(vec![("broken".into(), None)]);
    assert_eq!(
        code(DBreezeEngine::with_config_net8(Some(&cfg)).err().unwrap()),
        FieldError::ArgumentNull
    );
    assert!(!path.exists());
    let bad = cfg.alternative_tables_locations.replace(vec![]);
    let shared = Arc::new(std::sync::RwLock::new(cfg));
    let db = DBreezeEngine::with_shared_config_net8(Some(shared.clone()))?;
    shared.write().unwrap().alternative_tables_locations = bad;
    let mut tx = db.get_transaction()?;
    tx.insert("ok", 1, 22)?;
    tx.commit()?;
    assert_eq!(tx.count("ok")?, 1);
    drop(tx);
    let mut tx = db.get_transaction()?;
    let err = tx.insert("broken", 1, 22).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        DBreezeErrorCode::SchemeGetTableWrite
    );
    assert!(!db.scheme().if_user_table_exists("broken")?);
    Ok(())
}

#[test]
fn shared_owners_release_only_their_own_binding_and_close_the_last_archive() -> Result<()> {
    use std::{fs, sync::RwLock};
    let path = root();
    let shared = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        dbreeze_data_folder_name: Some(path.clone()),
        ..Default::default()
    }));
    let open = || DBreezeEngine::with_shared_config_net8(Some(shared.clone()));
    let failed = DBreezeRemoteEngine::new_net8(Some(shared.clone()))?;
    shared.write().unwrap().storage = 2;
    assert!(failed.get_transaction().is_err());
    shared.write().unwrap().storage = 1;
    let first = open()?;
    let second = open()?;
    drop(failed);
    {
        let mut tx = first.get_transaction()?;
        tx.insert("first", 1, 9)?;
        tx.commit()?;
    }
    assert_eq!(second.get_transaction()?.count("first")?, 0);
    drop(first);
    shared.write().unwrap().storage = 0;
    let error = open().err().unwrap();
    assert_eq!(
        FieldError::from_io(&error),
        Some(FieldError::InvalidOperation)
    );
    assert!(!path.exists());
    drop(second);

    fs::create_dir_all(&path)?;
    let invalid = path.join("file");
    fs::write(&invalid, b"keep")?;
    shared.write().unwrap().dbreeze_data_folder_name = Some(invalid.clone());
    assert!(open().is_err());
    assert_eq!(fs::read(invalid)?, b"keep");
    shared.write().unwrap().dbreeze_data_folder_name = Some(path.join("db"));
    let db = open()?;
    assert!(open().is_err()); // same disk schema is busy
    {
        let mut tx = db.get_transaction()?;
        tx.insert("regular", 1, 11)?;
        tx.commit()?;
    }
    drop(db);

    let archive = path.join("archive");
    shared.write().unwrap().backup = Backup::new(&archive)?;
    {
        let db = open()?;
        let error = open().err().unwrap();
        assert_eq!(
            FieldError::from_io(&error),
            Some(FieldError::InvalidOperation)
        );
        let mut tx = db.get_transaction()?;
        tx.insert("saved", 1, 22)?;
        tx.commit()?;
    }
    // The configuration still owns the Backup object. The last engine
    // must release the exclusive file even with the configuration alive.
    let file = fs::read_dir(&archive)?.next().unwrap()?.path();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        drop(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file)?,
        );
    }
    assert!(file.is_file());
    let db = open()?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<i32, i32>("regular", 1)?.value()?, Some(11));
    assert_eq!(tx.select::<i32, i32>("saved", 1)?.value()?, Some(22));
    Ok(())
}

#[test]
fn concurrent_start_with_one_active_backup_allows_exactly_one_owner() -> Result<()> {
    use std::{
        sync::{Barrier, RwLock},
        thread,
    };
    let shared = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        backup: Backup::new(root())?,
        ..Default::default()
    }));
    let gate = Barrier::new(8);
    for _ in 0..6 {
        thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        gate.wait();
                        let owner = DBreezeEngine::with_shared_config_net8(Some(shared.clone()));
                        gate.wait();
                        match owner {
                            Ok(db) => {
                                assert!(db.is_operable());
                                1
                            }
                            Err(e) => {
                                assert_eq!(
                                    FieldError::from_io(&e),
                                    Some(FieldError::InvalidOperation)
                                );
                                0
                            }
                        }
                    })
                })
                .collect();
            assert_eq!(
                workers.into_iter().map(|t| t.join().unwrap()).sum::<i32>(),
                1
            );
        });
    }
    Ok(())
}

#[test]
fn memory_rules_reject_disk_before_creating_files_and_cannot_be_enabled_late() -> Result<()> {
    let home = root();
    let disk = home.join("disk");
    let mut native = Configuration {
        folder: Some(home.clone()),
        alternative_locations: vec![("disk*".into(), Some(disk.clone()))],
        ..Default::default()
    };
    assert!(native.set_storage(StorageMode::Memory).is_err());
    assert_eq!(native.storage(), StorageMode::Disk);
    assert_eq!(native.database_folder(), home);
    native.folder = None;
    assert!(DBreezeEngine::with_config(native.clone()).is_err());
    let cfg = Arc::new(std::sync::RwLock::new(Net8Configuration {
        storage: 1,
        alternative_tables_locations: Some(native.alternative_locations.clone()),
        ..Default::default()
    }));
    let err = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))
        .err()
        .unwrap();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
    cfg.write().unwrap().alternative_tables_locations = Some(vec![]);
    let db = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))?;
    cfg.write().unwrap().alternative_tables_locations = Some(native.alternative_locations.clone());
    let mut tx = db.get_transaction()?;
    assert!(tx.insert("disk-order", 1, 10).is_err());
    assert!(!db.scheme().if_user_table_exists("disk-order")?);
    assert!(!home.exists());
    drop(tx);
    native.backup = Some(Backup::new(home.join("archive"))?);
    native.folder = Some(home);
    native.set_storage(StorageMode::Memory)?;
    let mixed = DBreezeEngine::with_config(native)?;
    let mut tx = mixed.get_transaction()?;
    tx.insert("disk-order", 1, 10)?;
    tx.commit()?;
    assert!(disk.join("10000001").is_file());
    Ok(())
}

#[test]
fn lazy_clr_engine_binds_on_first_access_and_caches_initialization_failure() -> Result<()> {
    use std::sync::RwLock;
    let path = root();
    let config = Arc::new(RwLock::new(Net8Configuration::default()));
    let first = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
    let failed = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
    let before = failed.get_transaction().err().unwrap();
    config.write().unwrap().dbreeze_data_folder_name = Some(path.clone());
    let after = failed.scheme().err().unwrap();
    assert!(std::ptr::eq(
        DBreezeException::from_io(&before).unwrap(),
        DBreezeException::from_io(&after).unwrap()
    ));
    assert_eq!(failed.db_is_operable_reason(), "InitDb");
    assert!(!path.exists());
    assert!(first.engine()?.is_operable());
    {
        let mut tx = first.get_transaction()?;
        tx.insert("lazy", 1, 33)?;
        tx.commit()?;
    }
    config.write().unwrap().storage = StorageMode::Memory as i32;
    {
        let mut tx = first.get_transaction()?;
        tx.synchronize_tables(&["lazy", "volatile"])?;
        tx.insert("lazy", 1, 77)?;
        tx.insert("volatile", 1, 88)?;
        tx.commit()?;
        assert_eq!(tx.select::<i32, i32>("volatile", 1)?.value()?, Some(88));
    }
    assert!(
        first
            .scheme()?
            .get_physical_table_path("lazy")?
            .unwrap()
            .is_file()
    );
    assert!(
        first
            .scheme()?
            .get_physical_table_path("volatile")?
            .unwrap()
            .is_file()
    );
    drop(first);
    let reopened = DBreezeEngine::open_net8(Some(&path))?;
    assert!(reopened.scheme().if_user_table_exists("volatile")?);
    assert_eq!(
        reopened
            .get_transaction()?
            .select::<i32, i32>("volatile", 1)?
            .value()?,
        Some(88)
    );
    assert_eq!(
        reopened
            .get_transaction()?
            .select::<i32, i32>("lazy", 1)?
            .value()?,
        Some(77)
    );
    Ok(())
}

#[test]
fn failed_route_keeps_user_file_and_does_not_publish_a_table() -> Result<()> {
    let path = root();
    std::fs::create_dir_all(&path)?;
    let blocked = path.join("file");
    std::fs::write(&blocked, b"keep")?;
    let cfg = Net8Configuration {
        dbreeze_data_folder_name: Some(path.clone()),
        alternative_tables_locations: Some(vec![("t".into(), Some(blocked.clone()))]),
        ..Default::default()
    };
    {
        let db = DBreezeEngine::with_config_net8(Some(&cfg))?;
        let mut tx = db.get_transaction()?;
        assert!(tx.insert("t", 1, 22).is_err());
        tx.rollback();
        assert!(db.is_operable());
        assert!(!db.scheme().if_user_table_exists("t")?);
    }
    let db = DBreezeEngine::open(&path)?;
    assert!(!db.scheme().if_user_table_exists("t")?);
    assert_eq!(std::fs::read(blocked)?, b"keep");
    Ok(())
}

#[test]
fn shared_text_settings_can_be_replaced_and_cleared_after_open() -> Result<()> {
    use dbreeze::text_search::Net8TextSearchConfiguration;
    use std::sync::RwLock;
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        text_search_config: None,
        ..Default::default()
    }));
    let snapshot = DBreezeEngine::with_config_net8(Some(&settings.read().unwrap()))?;
    let live = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
    let lazy = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
    let delayed = lazy.engine()?;
    let insert = |engine: &DBreezeEngine, name: &str| -> Result<()> {
        let mut tx = engine.get_transaction()?;
        tx.text_insert_net8(
            Some(name),
            Some(&[1]),
            Some("abcdefgh"),
            Some("red"),
            false,
            3,
        )?;
        tx.commit()
    };
    for db in [&live, delayed] {
        let err = insert(db, "test").unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
        assert!(!db.scheme().if_user_table_exists("test")?);
    }
    settings.write().unwrap().text_search_config = Some(Net8TextSearchConfiguration {
        maximal_word_size: 4,
        ..Default::default()
    });
    let err = insert(&snapshot, "test").unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    for db in [&live, delayed] {
        insert(db, "four")?;
    }
    settings
        .write()
        .unwrap()
        .text_search_config
        .as_mut()
        .unwrap()
        .maximal_word_size = 8;
    for db in [&live, delayed] {
        insert(db, "eight")?;
        let read = db.get_transaction()?;
        for (table, token) in [("four", "abcd"), ("eight", "abcdefgh")] {
            let docs =
                read.text_get_documents_searchables_net8(Some(table), Some(&[Some(&[1])]))?;
            assert_eq!(docs.len(), 1);
            assert!(docs[0].1.contains(token));
        }
    }
    settings.write().unwrap().text_search_config = None;
    assert_eq!(
        live.get_transaction()?
            .text_search("eight", "", "red", false)?
            .document_ids()
            .count(),
        1
    );
    Ok(())
}

#[test]
fn shared_configuration_writer_never_deadlocks_a_text_operation() -> Result<()> {
    use std::sync::RwLock;
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    let mut tx = db.get_transaction()?;
    let held = config.write().unwrap();
    let err = tx
        .text_insert_net8(Some("w"), Some(&[1]), None, Some("green"), false, 3)
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    assert!(!db.scheme().if_user_table_exists("w")?);
    drop(held);
    tx.text_insert_net8(Some("w"), Some(&[1]), None, Some("green"), false, 3)?;
    tx.commit()?;
    assert_eq!(
        tx.text_search("w", "", "green", false)?
            .document_ids()
            .count(),
        1
    );
    Ok(())
}

#[test]
fn shared_transport_binds_on_first_use_and_runs_outside_settings_lock() -> Result<()> {
    use dbreeze::remote::Communicator;
    use std::sync::{
        RwLock, Weak,
        atomic::{AtomicUsize, Ordering},
    };
    struct Channel {
        settings: Weak<RwLock<Net8Configuration>>,
        server: Arc<RemoteTablesHandler>,
        calls: AtomicUsize,
    }
    impl Communicator for Channel {
        fn send(&self, bytes: &[u8]) -> Result<Vec<u8>> {
            if let Some(settings) = self.settings.upgrade() {
                let mut config = settings
                    .try_write()
                    .expect("held read guard in transport callback");
                config.vector_layer_config = None;
            }
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.server.send(bytes)
        }
    }
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::RemoteInstance as i32,
        dbreeze_data_folder_name: Some("routes".into()),
        ..Default::default()
    }));
    let server = Arc::new(RemoteTablesHandler::new(root())?);
    let channel = || {
        Arc::new(Channel {
            settings: Arc::downgrade(&settings),
            server: server.clone(),
            calls: AtomicUsize::new(0),
        })
    };
    let (a, b) = (channel(), channel());
    let engine = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
    {
        let mut held = settings.write().unwrap();
        held.ri_communicator = Some(Remote(a.clone()));
        assert_eq!(
            engine.engine().err().unwrap().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    drop(engine.get_transaction()?);
    assert!(a.calls.load(Ordering::Relaxed) > 0);
    {
        let mut tx = engine.get_transaction()?;
        settings.write().unwrap().ri_communicator = Some(Remote(b.clone()));
        tx.insert("bound", 1i32, 5i32)?;
        tx.commit()?;
        assert_eq!(b.calls.load(Ordering::Relaxed), 0);
        settings.write().unwrap().ri_communicator = None;
        tx.remove_all_keys_with_recreation("bound")?;
        tx.insert("bound", 2i32, 7i32)?;
        tx.commit()?;
        assert_eq!(tx.count("bound")?, 1);
    }
    for selected in [None, Some(Remote(b.clone()))] {
        settings.write().unwrap().ri_communicator = selected;
        let owner = engine.engine()?;
        for result in [
            engine.get_transaction(),
            owner.get_transaction(),
            engine.get_transaction_with_lock(dbreeze::LockMode::Exclusive, &["bound"]),
            owner.get_transaction_with_lock_net8(1, Some(&[Some("bound")])),
        ] {
            let err = result.err().expect("changed channel accepted");
            assert_eq!(
                DBreezeException::from_io(&err).unwrap().code,
                DBreezeErrorCode::GetTransaction
            );
        }
        assert!(engine.is_operable());
    }
    engine.scheme()?.rename_table("bound", "renamed")?;
    engine.scheme()?.delete_table("renamed")?;
    assert_eq!(b.calls.load(Ordering::Relaxed), 0);
    settings.write().unwrap().ri_communicator = Some(Remote(a));
    let before = b.calls.load(Ordering::Relaxed);
    let mut tx = engine.get_transaction()?;
    tx.insert("bound", 3i32, 9i32)?;
    tx.commit()?;
    assert_eq!(b.calls.load(Ordering::Relaxed), before);
    Ok(())
}

#[test]
fn shared_placement_keeps_bound_metadata_and_destructive_operations_together() -> Result<()> {
    use std::{fs, path::Path, sync::RwLock};
    let path = root();
    let alt = path.join("alt");
    let settings = Arc::new(RwLock::new(Net8Configuration {
        dbreeze_data_folder_name: Some(path.clone()),
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("a", 1i32, 1i32)?;
        tx.commit()?;
    }
    let scheme = db.scheme();
    let first = scheme.get_physical_table_path("a")?.unwrap();
    let shadow = alt.join(first.file_name().unwrap());
    fs::create_dir_all(&alt)?;
    fs::write(&shadow, b"keep")?;
    settings.write().unwrap().alternative_tables_locations = Some(vec![
        ("ram".into(), Some(Path::new("").to_owned())),
        ("*".into(), Some(alt.clone())),
    ]);
    assert_eq!(
        scheme.get_table_path_from_table_name("a")?.as_ref(),
        Some(&first)
    );
    assert_eq!(scheme.get_physical_table_path("a")?.as_ref(), Some(&first));
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b", "ram"])?;
        tx.remove_all_keys_with_recreation("a")?;
        tx.insert("a", 1i32, 2i32)?;
        tx.insert("b", 1i32, 3i32)?;
        tx.insert("ram", 1i32, 4i32)?;
        tx.commit()?;
    }
    assert!(
        scheme
            .get_physical_table_path("b")?
            .unwrap()
            .starts_with(std::path::absolute(&alt)?)
    );
    assert!(scheme.get_physical_table_path("ram")?.is_none());
    assert!(scheme.rename_table("a", "c").is_err());
    scheme.delete_table("a")?;
    assert!(!first.exists());
    assert_eq!(fs::read(&shadow)?, b"keep");
    settings.write().unwrap().alternative_tables_locations = None;
    let mut tx = db.get_transaction()?;
    assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(3));
    assert!(tx.insert("new", 1, 1).is_err());
    assert!(!scheme.if_user_table_exists("new")?);
    Ok(())
}

fn mixed(folder: &std::path::Path) -> Result<DBreezeEngine> {
    DBreezeEngine::with_config(Configuration {
        folder: Some("remote".into()),
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
            folder.join("server"),
        )?))),
        alternative_locations: vec![
            ("local".into(), Some(folder.join("disk"))),
            ("cached".into(), None),
        ],
        ..Default::default()
    })
}

#[test]
fn remote_schema_keeps_local_and_in_memory_overrides_separate() -> Result<()> {
    let folder = root();
    {
        let engine = mixed(&folder)?;
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["local", "cached", "base"])?;
        for name in ["local", "cached", "base"] {
            tx.insert(name, 1i32, 9i32)?;
        }
        tx.commit()?;
        tx.remove_all_keys_with_recreation("local")?;
        tx.insert("local", 1i32, 7i32)?;
        tx.commit()?;
        assert_eq!(tx.count("cached")?, 1);
    }
    let engine = mixed(&folder)?;
    {
        let tx = engine.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("local", 1)?.value()?, Some(7));
        assert_eq!(tx.select::<i32, i32>("base", 1)?.value()?, Some(9));
        assert_eq!(tx.count("cached")?, 0);
    }
    let scheme = engine.scheme();
    assert!(scheme.rename_table("local", "new").is_err());
    let path = scheme.get_physical_table_path("local")?.unwrap();
    assert!(path.starts_with(std::path::absolute(folder.join("disk"))?) && path.is_file());
    scheme.delete_table("local")?;
    assert!(!path.exists());
    assert_eq!(engine.get_transaction()?.count("base")?, 1);
    Ok(())
}

#[cfg(feature = "crash-tests")]
#[test]
fn mixed_participants_recover_on_their_own_backends() -> Result<()> {
    use std::{env, path::Path, process::Command};
    const CHILD: &str = "DBREEZE_MIXED_RECOVERY_CHILD";
    let write = |folder: &Path, value: i32| -> Result<()> {
        let engine = mixed(folder)?;
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["base", "local"])?;
        tx.insert("base", 1i32, value)?;
        tx.insert("local", 1i32, value + 1)?;
        tx.commit()
    };
    if let Some(folder) = env::var_os(CHILD) {
        write(Path::new(&folder), 20)?;
        panic!("missed crash hook");
    }
    for (point, expected) in [("data", 10), ("journal", 20), ("finalized", 20)] {
        let folder = root();
        write(&folder, 10)?;
        let status = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "mixed_participants_recover_on_their_own_backends",
            ])
            .env(CHILD, &folder)
            .env("DBREEZE_CRASH_AT", point)
            .status()?;
        assert_eq!(status.code(), Some(86), "{point}");
        for _ in 0..2 {
            let engine = mixed(&folder)?;
            let tx = engine.get_transaction()?;
            for (name, value) in [("base", expected), ("local", expected + 1)] {
                assert_eq!(
                    tx.select::<i32, i32>(name, 1)?.value()?,
                    Some(value),
                    "{point} {name}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn shared_memory_keeps_its_original_storage_for_new_tables() -> Result<()> {
    use std::sync::RwLock;
    let folder = root();
    let moved = root();
    let server = root();
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        dbreeze_data_folder_name: Some(folder.clone()),
        ri_communicator: Some(Remote(Arc::new(RemoteTablesHandler::new(&server)?))),
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["first", "second", "third"])?;
        tx.insert("first", 1, 1)?;
        settings.write().unwrap().dbreeze_data_folder_name = Some(moved.clone());
        settings.write().unwrap().storage = StorageMode::Disk as i32;
        tx.insert("second", 1, 2)?;
        settings.write().unwrap().storage = StorageMode::RemoteInstance as i32;
        tx.insert("third", 1, 3)?;
        tx.commit()?;
    }
    assert!(db.scheme().get_physical_table_path("first")?.is_none());
    assert!(db.scheme().get_physical_table_path("second")?.is_none());
    assert!(db.scheme().get_physical_table_path("third")?.is_none());
    assert!(!folder.exists());
    assert!(!server.join(&folder).exists());
    assert!(!moved.exists());
    settings.write().unwrap().storage = i32::MIN;
    {
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("second", 1)?.value()?, Some(2));
        tx.insert("unknown", 1, 9)?;
        tx.commit()?;
    }
    assert!(db.scheme().if_user_table_exists("unknown")?);
    assert!(db.scheme().get_physical_table_path("unknown")?.is_none());
    db.scheme().delete_table("second")?;
    assert!(!folder.join("10000002").exists());
    assert_eq!(
        db.get_transaction()?
            .select::<i32, i32>("third", 1)?
            .value()?,
        Some(3)
    );
    Ok(())
}
