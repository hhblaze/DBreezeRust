//! DBreeze.Net8 1.144, audit 4.18–4.20. The matching .NET probe is
//! tools/oracle/SchemaCompatibility.cs. The host outlives both engines.
use dbreeze::{
    Configuration, DBreezeEngine, Result,
    exceptions::{DBreezeErrorCode, DBreezeException},
    remote::{Communicator, FileKind, Remote, RemoteInstanceCommander, RemoteTablesHandler},
};
use std::{
    collections::HashMap,
    error::Error,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Trace {
    names: HashMap<[u8; 8], u64>,
    events: Vec<String>,
    active: bool,
    fail_on: Option<u64>,
}

struct Link {
    host: RemoteTablesHandler,
    trace: Mutex<Trace>,
}

impl Communicator for Link {
    fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let reply = self.host.send(packet)?;
        let cmd = packet[1];
        if matches!(cmd, 1..=3) {
            assert_eq!(reply[0], 1);
            let mut trace = self.trace.lock().unwrap();
            let id: [u8; 8] = if cmd == 1 {
                let id = reply[1..9].try_into().unwrap();
                let name = std::str::from_utf8(&packet[6..]).unwrap();
                if let Ok(number) = name.rsplit('/').next().unwrap().parse() {
                    trace.names.insert(id, number);
                }
                id
            } else {
                packet[2..10].try_into().unwrap()
            };
            if trace.active
                && let Some(number) = trace.names.get(&id).copied()
            {
                trace.events.push(format!("{cmd}/{number}"));
                if cmd == 2 && trace.fail_on == Some(number) {
                    trace.fail_on = None;
                    return Err(io::Error::other("Missing Close reply"));
                }
            }
        }
        Ok(reply)
    }
}

fn root() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "remote-schema-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

fn open(link: &Arc<Link>) -> Result<DBreezeEngine> {
    DBreezeEngine::with_config(Configuration {
        folder: Some("db".into()),
        remote: Some(Remote(link.clone())),
        ..Default::default()
    })
}

fn seed(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["source", "target"])?;
    tx.insert("source", 1, 101)?;
    tx.insert("target", 1, 202)?;
    tx.commit()
}

fn rows(db: &DBreezeEngine) -> Result<String> {
    let tx = db.get_transaction()?;
    let row = |name| -> Result<String> {
        if !db.scheme().if_user_table_exists(name)? {
            return Ok("-".into());
        }
        Ok(tx
            .select::<i32, i32>(name, 1)?
            .value()?
            .unwrap()
            .to_string())
    };
    Ok(format!("{},{}", row("source")?, row("target")?))
}

fn unlocked_files(folder: &Path, number: u64) -> Result<usize> {
    let mut count = 0;
    for suffix in ["", ".rol", ".rhp"] {
        let path = folder.join("db").join(format!("{number}{suffix}"));
        if !path.try_exists()? {
            continue;
        }
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let file = options.open(path)?;
        #[cfg(unix)]
        file.try_lock().map_err(io::Error::from)?;
        drop(file);
        count += 1;
    }
    Ok(count)
}

fn observe(op: &str) -> Result<String> {
    let folder = root();
    let link = Arc::new(Link {
        host: RemoteTablesHandler::new(&folder)?,
        trace: Mutex::default(),
    });
    let mut db = open(&link)?;
    seed(&db)?;
    if op.ends_with("-cold") {
        drop(db);
        db = open(&link)?;
    }
    {
        let mut trace = link.trace.lock().unwrap();
        trace.fail_on = match op {
            "delete-fail" | "rename-source" => Some(10000001),
            "rename-target" => Some(10000002),
            _ => None,
        };
        trace.active = true;
    }
    let delete = op.starts_with("delete");
    let result = if delete {
        db.scheme()
            .delete_table("source")
            .and_then(|_| db.scheme().delete_table("source"))
    } else {
        db.scheme().rename_table("source", "target")
    };
    let events = {
        let mut trace = link.trace.lock().unwrap();
        trace.active = false;
        trace.events.join(",")
    };
    let status = match result {
        Ok(()) => "ok",
        Err(e) => {
            let ex = DBreezeException::from_io(&e).unwrap();
            assert_eq!(
                ex.code,
                if delete {
                    DBreezeErrorCode::SchemeDeleteTable
                } else {
                    DBreezeErrorCode::SchemeRenameTable
                }
            );
            assert_eq!(ex.source().unwrap().to_string(), "Missing Close reply");
            "close-error"
        }
    };
    let live = rows(&db)?;
    drop(db);
    let reopened = rows(&open(&link)?)?;
    let a = unlocked_files(&folder, 10000001)?;
    let b = unlocked_files(&folder, 10000002)?;
    Ok(format!(
        "{op} {status} {live} {reopened} {a},{b} [{events}]"
    ))
}

#[test]
fn remote_schema_matches_144() -> Result<()> {
    let cases = include_str!("fixtures/remote-schema-1.144.txt");
    let observed = cases
        .lines()
        .map(|line| observe(line.split_once(' ').unwrap().0))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(observed.len(), 7);
    assert_eq!(observed, cases.lines().collect::<Vec<_>>());
    Ok(())
}

#[test]
fn delete_only_closes_its_own_opening_and_reuse_gets_another_number() -> Result<()> {
    let folder = root();
    let link = Arc::new(Link {
        host: RemoteTablesHandler::new(&folder)?,
        trace: Mutex::default(),
    });
    let db = open(&link)?;
    seed(&db)?;
    let mut peer = RemoteInstanceCommander::new(Remote(link.clone()));
    peer.open_remote_table("db/10000001")?;
    let mut before = vec![0; peer.length(FileKind::Data) as usize];
    assert_eq!(peer.read(FileKind::Data, &mut before)?, before.len());
    db.scheme().delete_table("source")?;
    db.scheme().delete_table("source")?;
    let mut tx = db.get_transaction()?;
    tx.insert("source", 1, 303)?;
    tx.commit()?;
    drop(tx);
    assert_eq!(
        db.scheme().get_physical_table_path("source")?,
        Some(PathBuf::from("db/10000003"))
    );
    peer.set_position(FileKind::Data, 0);
    let mut after = vec![0; before.len()];
    assert_eq!(peer.read(FileKind::Data, &mut after)?, after.len());
    assert_eq!(before, after);
    peer.close_remote_table()?;
    assert_eq!(unlocked_files(&folder, 10000001)?, 3);
    assert_eq!(rows(&db)?, "303,202");
    Ok(())
}

#[test]
fn idle_close_failure_stops_maintenance_without_losing_the_table() -> Result<()> {
    use std::time::{Duration, Instant};
    let folder = root();
    let link = Arc::new(Link {
        host: RemoteTablesHandler::new(&folder)?,
        trace: Mutex::new(Trace {
            active: true,
            fail_on: Some(10000001),
            ..Default::default()
        }),
    });
    let db = open(&link)?;
    seed(&db)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while db.is_operable() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(db.db_is_operable_reason(), "Scheme.CloseDiskTables");
    assert!(db.scheme().delete_table("source").is_err());
    drop(db);
    {
        let mut trace = link.trace.lock().unwrap();
        trace.active = false;
        assert_eq!(
            trace.events.iter().filter(|s| *s == "2/10000001").count(),
            1
        );
        assert!(!trace.events.iter().any(|s| s.starts_with("3/")));
    }
    assert_eq!(rows(&open(&link)?)?, "101,202");
    assert_eq!(unlocked_files(&folder, 10000001)?, 3);
    Ok(())
}

#[test]
fn remote_schema_changes_leave_same_named_client_files_untouched() -> Result<()> {
    let server = root();
    let client = root().join("client");
    fs::create_dir_all(&client)?;
    let mut held = Vec::new();
    for number in [10000001, 10000002] {
        for suffix in ["", ".rol", ".rhp"] {
            let path = client.join(format!("{number}{suffix}"));
            fs::write(&path, b"client data")?;
            let mut options = fs::OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0);
            }
            held.push((options.open(&path)?, path));
        }
    }
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(client.clone()),
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&server)?))),
        ..Default::default()
    })?;
    seed(&db)?;
    db.scheme().rename_table("source", "target")?;
    db.scheme().delete_table("target")?;
    drop(db);
    for (file, path) in held {
        drop(file);
        assert_eq!(fs::read(&path)?, b"client data");
        assert!(server.join(&path).is_file());
    }
    Ok(())
}
