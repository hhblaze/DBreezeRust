//! New names must never claim another database's files (4.6 and 4.30).
use dbreeze::{
    Configuration, DBreezeEngine, Result,
    backup::{Backup, restore},
    remote::{Communicator, Remote, RemoteTablesHandler},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn root() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "create-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn insert(db: &DBreezeEngine, value: i32) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.insert("orders", 1, value)?;
    tx.commit()
}

#[test]
fn registered_open_does_not_initialize_or_adopt_a_legacy_database() -> Result<()> {
    let path = std::path::absolute(root())?;
    let cfg = Configuration {
        folder: Some(path.clone()),
        ..Default::default()
    };
    assert!(DBreezeEngine::open_registered(Configuration::default()).is_err());
    assert!(DBreezeEngine::open_registered(cfg.clone()).is_err());
    assert!(!path.try_exists()?);
    {
        let db = DBreezeEngine::open(&path)?;
        insert(&db, 71)?;
    }
    let journal = path.join("_DBreezeTranJrnl");
    let saved = path.join("saved");
    fs::rename(&journal, &saved)?;
    let error = DBreezeEngine::open_registered(cfg).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(
        error
            .to_string()
            .contains("missing registered disk placement")
    );
    assert!(!journal.try_exists()?);
    fs::rename(saved, journal)?;
    verify(&DBreezeEngine::open(&path)?, 71, "10000001")
}

fn verify(db: &DBreezeEngine, value: i32, id: &str) -> Result<()> {
    let path = db.scheme().get_physical_table_path("orders")?.unwrap();
    assert_eq!(path.file_name().unwrap(), id);
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<i32, i32>("orders", 1)?.value()?, Some(value));
    Ok(())
}

fn shared(schema: &Path, folder: &Path, backup: Option<Backup>) -> Result<DBreezeEngine> {
    DBreezeEngine::with_config(Configuration {
        folder: Some(schema.into()),
        alternative_locations: vec![("orders".into(), Some(folder.into()))],
        backup,
        ..Default::default()
    })
}

#[test]
fn shared_directory_conflict_reserves_only_the_number_across_restart() -> Result<()> {
    for logged in [false, true] {
        let base = root();
        let common = base.join("shared");
        let first = base.join("first");
        let second = base.join("second");
        let log = base.join("archive");
        let backup = logged.then(|| Backup::new(&log)).transpose()?;
        {
            let a = shared(&first, &common, None)?;
            insert(&a, 71)?;
            let b = shared(&second, &common, backup.clone())?;
            assert!(insert(&b, 93).is_err());
            assert!(!b.scheme().if_user_table_exists("orders")?);
            assert!(b.is_operable());
            verify(&a, 71, "10000001")?;
        }
        {
            let b = shared(&second, &common, backup.clone())?;
            assert!(!b.scheme().if_user_table_exists("orders")?);
            insert(&b, 93)?;
            verify(&b, 93, "10000002")?;
        }
        verify(&shared(&first, &common, None)?, 71, "10000001")?;
        if let Some(backup) = backup {
            backup.dispose()?;
            let restored = base.join("restored");
            restore(&log, &restored)?;
            assert!(!restored.join("10000001").exists());
            verify(&DBreezeEngine::open(restored)?, 93, "10000002")?;
        }
    }
    Ok(())
}

#[test]
fn any_occupied_member_consumes_one_number_without_creating_its_siblings() -> Result<()> {
    let folder = root();
    let db = DBreezeEngine::open(&folder)?;
    for (i, suffix) in ["", ".rol", ".rhp"].into_iter().enumerate() {
        let number = 10000001 + i;
        let path = folder.join(format!("{number}{suffix}"));
        fs::write(&path, b"unrelated")?;
        assert!(insert(&db, 93).is_err());
        assert!(!db.scheme().if_user_table_exists("orders")?);
        assert_eq!(fs::read(path)?, b"unrelated");
        for other in ["", ".rol", ".rhp"] {
            assert_eq!(
                folder.join(format!("{number}{other}")).exists(),
                other == suffix
            );
        }
    }
    insert(&db, 93)?;
    verify(&db, 93, "10000004")
}

struct RejectFirstOpen {
    host: RemoteTablesHandler,
    failed: AtomicBool,
}

impl Communicator for RejectFirstOpen {
    fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
        if packet[1] == 1
            && packet.ends_with(b"/10000001")
            && !self.failed.swap(true, Ordering::Relaxed)
        {
            return Err(io::Error::other("Open failed"));
        }
        self.host.send(packet)
    }
}

#[test]
fn failed_remote_open_reserves_number_but_never_publishes_name() -> Result<()> {
    let link = Arc::new(RejectFirstOpen {
        host: RemoteTablesHandler::new(root())?,
        failed: AtomicBool::new(false),
    });
    let config = Configuration {
        folder: Some("db".into()),
        remote: Some(Remote(link.clone())),
        ..Default::default()
    };
    {
        let db = DBreezeEngine::with_config(config.clone())?;
        assert!(insert(&db, 93).is_err());
        assert!(link.failed.load(Ordering::Relaxed));
        assert!(!db.scheme().if_user_table_exists("orders")?);
    }
    let db = DBreezeEngine::with_config(config)?;
    assert!(!db.scheme().if_user_table_exists("orders")?);
    insert(&db, 93)?;
    verify(&db, 93, "10000002")
}

#[test]
fn remote_root_read_failure_preserves_the_unpublished_files() -> Result<()> {
    struct RejectRoot {
        host: RemoteTablesHandler,
        id: std::sync::OnceLock<[u8; 8]>,
        failed: AtomicBool,
    }
    impl Communicator for RejectRoot {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            let response = self.host.send(packet)?;
            if packet[1] == 1 && packet.ends_with(b"/10000001") {
                self.id.set(response[1..9].try_into().unwrap()).unwrap();
            } else if packet[1] == 7 && self.id.get().is_some_and(|id| packet[2..10] == *id) {
                self.failed.store(true, Ordering::Relaxed);
                return Err(io::Error::other("read failed"));
            }
            Ok(response)
        }
    }
    let path = root();
    let link = Arc::new(RejectRoot {
        host: RemoteTablesHandler::new(&path)?,
        id: Default::default(),
        failed: AtomicBool::new(false),
    });
    let config = Configuration {
        folder: Some("db".into()),
        remote: Some(Remote(link.clone())),
        ..Default::default()
    };
    let db = DBreezeEngine::with_config(config.clone())?;
    assert!(insert(&db, 71).is_err());
    assert!(link.failed.load(Ordering::Relaxed));
    assert!(!db.scheme().if_user_table_exists("orders")?);
    drop(db);
    let db = DBreezeEngine::with_config(config)?;
    assert!(!db.scheme().if_user_table_exists("orders")?);
    insert(&db, 93)?;
    verify(&db, 93, "10000002")?;
    assert_eq!(fs::read(path.join("db/10000001"))?, [0; 64]);
    Ok(())
}
