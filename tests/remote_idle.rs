use dbreeze::{
    DBreezeRemoteEngine, Net8Configuration, Result, StorageMode,
    remote::{Communicator, Remote, RemoteTablesHandler},
};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, SystemTime},
};

const TIMEOUT: Duration = Duration::from_secs(12);

struct Link {
    server: Arc<RemoteTablesHandler>,
    names: Mutex<HashMap<[u8; 8], u64>>,
    closes: Sender<u64>,
    opening: AtomicUsize,
    on_close: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
impl Communicator for Link {
    fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let reply = self.server.send(packet)?;
        match packet[1] {
            1 => {
                let name = std::str::from_utf8(&packet[6..])
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap();
                if let Ok(number) = name.parse::<u64>() {
                    self.names
                        .lock()
                        .unwrap()
                        .insert(reply[1..9].try_into().unwrap(), number);
                    self.opening.fetch_add(1, Ordering::SeqCst);
                }
            }
            2 => {
                let id: [u8; 8] = packet[2..10].try_into().unwrap();
                let file = self.names.lock().unwrap().remove(&id);
                if let Some(number) = file {
                    let action = self.on_close.lock().unwrap().take();
                    if let Some(f) = action {
                        f();
                    }
                    let _ = self.closes.send(number);
                }
            }
            _ => {}
        }
        Ok(reply)
    }
}
fn channel(server: Arc<RemoteTablesHandler>) -> (Arc<Link>, Receiver<u64>) {
    let (closes, rx) = mpsc::channel();
    (
        Arc::new(Link {
            server,
            closes,
            names: Default::default(),
            opening: AtomicUsize::new(0),
            on_close: Default::default(),
        }),
        rx,
    )
}
struct TestDb {
    db: Arc<DBreezeRemoteEngine>,
    cfg: Arc<RwLock<Net8Configuration>>,
    a: Arc<Link>,
    closed: Receiver<u64>,
}
fn endpoint() -> Result<(Arc<Link>, Receiver<u64>, std::path::PathBuf)> {
    static ID: AtomicUsize = AtomicUsize::new(0);
    let path = format!(
        ".artifacts/test/remote-idle-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        ID.fetch_add(1, Ordering::Relaxed)
    );
    let (a, closed) = channel(Arc::new(RemoteTablesHandler::new(&path)?));
    Ok((a, closed, path.into()))
}
fn open() -> Result<TestDb> {
    let (a, closed, _) = endpoint()?;
    let cfg = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::RemoteInstance as i32,
        dbreeze_data_folder_name: Some("instance".into()),
        ri_communicator: Some(Remote(a.clone())),
        ..Default::default()
    }));
    let db = Arc::new(DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?);
    Ok(TestDb { db, cfg, a, closed })
}

fn write(db: &DBreezeRemoteEngine, name: &str, key: i32) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.insert(name, key, key + 10)?;
    tx.commit()
}

#[test]
fn shared_route_stays_bound_after_close_and_changed_channel_rejects_new_sessions() -> Result<()> {
    let TestDb { db, cfg, a, closed } = open()?;
    write(&db, "x", 1)?;
    assert_eq!(closed.recv_timeout(TIMEOUT).unwrap(), 10000001);
    cfg.write().unwrap().ri_communicator = None;
    assert!(write(&db, "x", 2).is_err());
    assert!(db.scheme()?.if_user_table_exists("x")?);
    assert!(db.is_operable());
    let (b, _) = channel(a.server.clone());
    cfg.write().unwrap().ri_communicator = Some(Remote(b.clone()));
    assert!(db.get_transaction().is_err());
    cfg.write().unwrap().ri_communicator = Some(Remote(a.clone()));
    let mut tx = db.get_transaction()?;
    cfg.write().unwrap().ri_communicator = Some(Remote(b.clone()));
    assert_eq!(tx.select::<i32, i32>("x", 1)?.value()?, Some(11));
    assert!(!tx.select::<i32, i32>("x", 2)?.exists());
    tx.insert("x", 3, 13)?;
    tx.commit()?;
    assert_eq!(tx.count("x")?, 2);
    assert_eq!(b.opening.load(Ordering::SeqCst), 0);
    drop(tx);
    assert_eq!(closed.recv_timeout(TIMEOUT).unwrap(), 10000001);
    assert_eq!(a.opening.load(Ordering::SeqCst), 2);
    Ok(())
}

#[test]
fn another_reader_protects_the_table_through_peer_commits_and_rollback() -> Result<()> {
    let TestDb { db, cfg, a, closed } = open()?;
    let (seeded, ready) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let peer = db.clone();
    let writer = thread::spawn(move || -> Result<()> {
        let mut tx = peer.get_transaction()?;
        tx.insert("pinned", 1, 11)?;
        tx.commit()?;
        seeded.send(()).unwrap();
        wait.recv_timeout(TIMEOUT).unwrap();
        tx.insert("pinned", 2, 12)?;
        tx.commit()?;
        drop(tx);
        write(&peer, "marker", 3)
    });
    ready.recv_timeout(TIMEOUT).unwrap();
    let mut reader = db.get_transaction()?;
    assert_eq!(reader.count("pinned")?, 1);
    reader.rollback();
    resume.send(()).unwrap();
    writer.join().unwrap()?;
    assert_eq!(closed.recv_timeout(TIMEOUT).unwrap(), 10000002);
    cfg.write().unwrap().ri_communicator = None;
    assert_eq!(reader.count("pinned")?, 2);
    assert_eq!(reader.select::<i32, i32>("pinned", 2)?.value()?, Some(12));
    drop(reader);
    assert_eq!(closed.recv_timeout(TIMEOUT).unwrap(), 10000001);
    assert_eq!(a.opening.load(Ordering::SeqCst), 2);
    Ok(())
}

#[test]
fn close_allows_unrelated_reads_and_serializes_reopen_of_the_same_name() -> Result<()> {
    let TestDb { db, a, closed, .. } = open()?;
    let (entered, ready) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let weak = Arc::downgrade(&db);
    *a.on_close.lock().unwrap() = Some(Box::new(move || {
        let db = weak.upgrade().unwrap();
        let tx = db.get_transaction().unwrap();
        assert_eq!(tx.count("other").unwrap(), 0);
        assert_eq!(
            tx.count("blocked").unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(tx);
        entered.send(()).unwrap();
        wait.recv_timeout(TIMEOUT).unwrap();
    }));
    write(&db, "blocked", 1)?;
    ready.recv_timeout(TIMEOUT).unwrap();
    let peer = db.clone();
    let (started, waiting) = mpsc::channel();
    let writer = thread::spawn(move || -> Result<()> {
        let mut tx = peer.get_transaction()?;
        tx.synchronize_tables(&["blocked"])?;
        started.send(()).unwrap();
        tx.insert("blocked", 2, 12)?;
        tx.commit()?;
        assert_eq!(tx.count("blocked")?, 2);
        Ok(())
    });
    waiting.recv_timeout(TIMEOUT).unwrap();
    write(&db, "other", 3)?;
    assert_eq!(a.opening.load(Ordering::SeqCst), 2);
    resume.send(()).unwrap();
    writer.join().unwrap()?;
    assert_eq!(closed.recv_timeout(TIMEOUT).unwrap(), 10000001);
    assert_eq!(a.opening.load(Ordering::SeqCst), 3);
    Ok(())
}

#[test]
fn released_handles_do_not_leave_duplicate_closes_after_shutdown() -> Result<()> {
    let TestDb { db, a, closed, .. } = open()?;
    let mut tx = db.get_transaction()?;
    let names: Vec<_> = (0..12).map(|i| format!("closed-{i}")).collect();
    tx.synchronize_tables(&names.iter().map(String::as_str).collect::<Vec<_>>())?;
    for name in &names {
        tx.insert(name, 1, 1)?;
    }
    tx.commit()?;
    drop(tx);
    let first = closed.recv_timeout(TIMEOUT).unwrap();
    drop(db);
    let mut numbers = vec![first];
    numbers.extend(closed.try_iter());
    numbers.sort_unstable();
    assert_eq!(numbers, (10000001..=10000012).collect::<Vec<_>>());
    assert!(a.names.lock().unwrap().is_empty());
    Ok(())
}

fn native_routes(lazy: bool, logged: bool) -> Result<()> {
    use dbreeze::{Configuration, DBreezeEngine, backup::Backup};
    let (a, closed, root) = endpoint()?;
    let disk = root.join("local");
    let config = Configuration {
        folder: Some("instance".into()),
        remote: Some(Remote(a.clone())),
        alternative_locations: vec![("ram".into(), None), ("client".into(), Some(disk.clone()))],
        backup: logged
            .then(|| Backup::new(root.join("archive")))
            .transpose()?,
        ..Default::default()
    };
    let (direct, remote);
    let engine = if lazy {
        remote = DBreezeRemoteEngine::new(config);
        remote.engine()?
    } else {
        direct = DBreezeEngine::with_config(config)?;
        &direct
    };
    {
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["r", "ram", "client"])?;
        for (i, t) in ["r", "ram", "client"].iter().enumerate() {
            tx.insert(t, 0i32, i as i32 + 17)?;
        }
        tx.commit()?;
    }
    assert_eq!(
        closed
            .recv_timeout(TIMEOUT)
            .expect("no Close after native transaction"),
        10000001
    );
    assert_eq!(a.opening.load(Ordering::SeqCst), 1);
    assert!(disk.join("10000003").is_file());
    {
        let mut tx = engine.get_transaction()?;
        for (i, t) in ["ram", "client", "r"].iter().enumerate() {
            assert_eq!(
                tx.select::<i32, i32>(t, 0)?.value()?,
                Some(17 + ((i + 1) % 3) as i32)
            );
        }
        assert_eq!(a.opening.load(Ordering::SeqCst), 2);
        tx.insert("r", 1, 35)?;
        tx.rollback();
    }
    assert_eq!(
        closed
            .recv_timeout(TIMEOUT)
            .expect("no Close after rollback"),
        10000001
    );
    engine.scheme().rename_table("r", "moved")?;
    let tx = engine.get_transaction()?;
    assert_eq!(tx.count("moved")?, 1);
    assert_eq!(tx.select::<i32, i32>("moved", 0)?.value()?, Some(17));
    assert_eq!(a.opening.load(Ordering::SeqCst), 3);
    Ok(())
}

#[test]
fn eager_remote_configuration_releases_only_server_handles() -> Result<()> {
    native_routes(false, false)
}

#[test]
fn lazy_remote_configuration_releases_only_server_handles() -> Result<()> {
    native_routes(true, false)
}

#[test]
fn backup_preserves_remote_handle_detection() -> Result<()> {
    native_routes(true, true)
}
