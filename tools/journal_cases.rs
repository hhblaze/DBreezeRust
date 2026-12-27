use dbreeze::{
    Configuration, DBreezeEngine, DBreezeRemoteEngine, Net8TransactionsJournal as Journal, Result,
    exceptions::DBreezeException,
    liana_trie::Transactable,
    remote::{Remote, RemoteTablesHandler},
    utils::FieldError,
};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{SystemTime, UNIX_EPOCH},
};

struct Participant {
    name: Option<String>,
    total: Arc<AtomicUsize>,
    code: usize,
}
impl Transactable for Participant {
    fn table_name(&self) -> &str {
        self.name.as_deref().unwrap_or_default()
    }
    fn table_name_net8(&self) -> Option<&str> {
        self.name.as_deref()
    }
    fn set_table_name(&mut self, name: String) {
        self.name = Some(name)
    }
    fn single_commit(&mut self) -> Result<()> {
        unreachable!()
    }
    fn single_rollback(&mut self) -> Result<()> {
        unreachable!()
    }
    fn itr_commit(&mut self) -> Result<()> {
        unreachable!()
    }
    fn itr_rollback(&mut self) -> Result<()> {
        unreachable!()
    }
    fn transaction_is_finished(&mut self, _: i32) -> Result<()> {
        unreachable!()
    }
    fn modification_thread_id(&mut self, _: i32) {
        unreachable!()
    }
    fn itr_commit_finished(&mut self) -> Result<()> {
        if self.code == 0 {
            self.total.fetch_add(1, SeqCst);
        } else {
            self.total
                .store(self.total.load(SeqCst) * 10 + self.code, SeqCst);
        }
        Ok(())
    }
}

fn describe<T>(outcome: Result<T>) -> Result<&'static str> {
    match outcome {
        Ok(_) => Ok("ok"),
        Err(e)
            if e.kind() == io::ErrorKind::Other
                && e.to_string()
                    == "DBreeze.Storage.RemoteInstance.RemoteInstanceCommander supplied IRemoteInstanceCommunicator is null" =>
        {
            Ok("Exception")
        }
        Err(e) if DBreezeException::from_io(&e).is_some() => Ok("DBreezeException"),
        Err(e) if e.kind() == io::ErrorKind::Other && e.to_string() == "retry" => Ok("IOException"),
        Err(e) => {
            if let Some(field) = FieldError::from_io(&e) {
                Ok(field.exception_name())
            } else if e.kind() == io::ErrorKind::InvalidData {
                Ok("InvalidDataException")
            } else {
                Err(e)
            }
        }
    }
}

#[derive(Default)]
struct GuardLink(AtomicUsize);
impl dbreeze::remote::Communicator for GuardLink {
    fn send(&self, _: &[u8]) -> Result<Vec<u8>> {
        self.0.fetch_add(1, SeqCst);
        Err(io::Error::other("foreign transport reached"))
    }
}

fn redirect(base: &str) -> Result<()> {
    use dbreeze::Net8Configuration;
    use std::sync::RwLock;
    for start in [0, 1, 2] {
        for deep in [0, 1] {
            let root = format!("{base}/redirect-{start}-{deep}");
            let folder = if deep == 0 { "one" } else { "nest/путь" };
            let original = Remote(Arc::new(RemoteTablesHandler::new(format!(
                "{root}/original"
            ))?));
            let settings = Arc::new(RwLock::new(Net8Configuration {
                storage: start,
                dbreeze_data_folder_name: Some(if start == 2 {
                    folder.into()
                } else {
                    format!("{root}/{folder}").into()
                }),
                ri_communicator: Some(original.clone()),
                ..Default::default()
            }));
            let lazy;
            let local;
            let db = if start == 2 {
                lazy = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
                lazy.engine()?
            } else {
                local = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
                &local
            };
            for missing in [0i32, 1] {
                let guard = Arc::new(GuardLink::default());
                {
                    let mut cfg = settings.write().unwrap();
                    cfg.storage = 2;
                    cfg.ri_communicator = if missing == 1 {
                        None
                    } else {
                        Some(Remote(guard.clone()))
                    };
                }
                let result = describe(Journal::new(db))?;
                {
                    let mut cfg = settings.write().unwrap();
                    cfg.storage = start;
                    cfg.ri_communicator = Some(original.clone());
                }
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["a", "b"])?;
                tx.insert("a", 1i32, 2 + missing)?;
                tx.insert("b", 1i32, 3 + missing)?;
                tx.commit()?;
                println!(
                    "redirect {start} {deep} {missing} {result} {} {} {} {}",
                    guard.0.load(SeqCst),
                    if db.is_operable() { "True" } else { "False" },
                    tx.select::<i32, i32>("a", 1)?.value()?.unwrap(),
                    tx.select::<i32, i32>("b", 1)?.value()?.unwrap()
                );
            }
        }
    }
    Ok(())
}

fn live_config(base: &str) -> Result<()> {
    use dbreeze::Net8Configuration;
    use std::{path::PathBuf, sync::RwLock};
    for start in [0, 1] {
        for storage in [0, 1, 2, -1, 3, i32::MIN, i32::MAX] {
            for moved in [0, 1] {
                let root = PathBuf::from(base).join(format!("config-{start}-{storage}-{moved}"));
                let alternate = root.join("other");
                std::fs::create_dir_all(&alternate)?;
                let settings = Arc::new(RwLock::new(Net8Configuration {
                    dbreeze_data_folder_name: Some(root.clone()),
                    storage: start,
                    ..Default::default()
                }));
                let db = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
                {
                    let mut cfg = settings.write().unwrap();
                    cfg.storage = storage;
                    if moved == 1 {
                        cfg.dbreeze_data_folder_name = Some(alternate.clone());
                    }
                }
                let open = || Journal::new(&db);
                let calls = AtomicUsize::new(0);
                let mut pair = "none";
                let first = describe((|| {
                    let journal = open()?;
                    pair = describe(open())?;
                    let id = journal.get_transaction_number();
                    journal.add_callback(id, "part".into(), || {
                        calls.fetch_add(1, SeqCst);
                        Ok(())
                    })?;
                    journal.finish_transaction(id)
                })())?;
                let next = describe(open())?;
                let exists = |path: PathBuf| {
                    if path.join("_DBreezeTranJrnl").is_file() {
                        "True"
                    } else {
                        "False"
                    }
                };
                println!(
                    "shared {start} {storage} {moved} {first} {pair} {next} {} {} {}",
                    calls.load(SeqCst),
                    exists(root),
                    exists(alternate)
                );
            }
        }
    }
    Ok(())
}

fn live_failures(base: &str) -> Result<()> {
    use dbreeze::Net8Configuration;
    use std::sync::RwLock;

    struct LiveLink {
        server: RemoteTablesHandler,
        failure: AtomicUsize,
        opens: AtomicUsize,
        name: Mutex<String>,
    }
    impl dbreeze::remote::Communicator for LiveLink {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            let mode = self.failure.load(SeqCst);
            if mode != 0 && packet[1] == 1 {
                self.opens.fetch_add(1, SeqCst);
                *self.name.lock().unwrap() = String::from_utf8(packet[6..].to_vec()).unwrap();
                return match mode {
                    1 => Err(io::Error::other("unavailable")),
                    2 => Ok(vec![255]),
                    3 => Ok(vec![1]),
                    _ => Ok(vec![]),
                };
            }
            Ok(self.server.parse_protocol(packet))
        }
    }

    for folder in ["", "one", "nest/путь"] {
        let n = folder.encode_utf16().count();
        for failure in 1..=4 {
            let link = Arc::new(LiveLink {
                server: RemoteTablesHandler::new(format!("{base}/live-{n}-{failure}"))?,
                failure: AtomicUsize::new(0),
                opens: AtomicUsize::new(0),
                name: Mutex::default(),
            });
            let settings = Arc::new(RwLock::new(Net8Configuration {
                storage: 2,
                dbreeze_data_folder_name: Some(folder.into()),
                ri_communicator: Some(Remote(link.clone())),
                ..Default::default()
            }));
            let engine = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
            let db = engine.engine()?;
            settings.write().unwrap().dbreeze_data_folder_name = Some("moved".into());
            link.failure.store(failure, SeqCst);
            let opened = Journal::from_remote(&engine);
            let attempt = describe(opened.and_then(|j| j.dispose()))?;
            link.failure.store(0, SeqCst);
            {
                let mut t = db.get_transaction()?;
                t.synchronize_tables(&["a", "b"])?;
                t.insert("a", 1_i32, 2_i32)?;
                t.insert("b", 1_i32, 3_i32)?;
                t.commit()?;
            }
            let t = db.get_transaction()?;
            assert_eq!(t.select::<i32, i32>("a", 1)?.value()?, Some(2));
            assert_eq!(t.select::<i32, i32>("b", 1)?.value()?, Some(3));
            println!(
                "live-failure {n} {failure} {attempt} {} {} {} ok ok",
                link.opens.load(SeqCst),
                link.name.lock().unwrap(),
                if db.is_operable() { "True" } else { "False" }
            );
        }
    }
    Ok(())
}
fn remote_reset(base: &str) -> Result<()> {
    let boolean = |value| if value { "True" } else { "False" };
    for folder in ["", "one", "nest/путь"] {
        for seeded in [false, true] {
            for pair in [false, true] {
                for which in 0..3 {
                    let tag = format!(
                        "{} {} {} {which}",
                        folder.encode_utf16().count(),
                        seeded as u8,
                        1 + pair as u8
                    );
                    let server = Arc::new(RemoteTablesHandler::new(format!("{base}/reset-{tag}"))?);
                    let connect = || {
                        DBreezeRemoteEngine::new(Configuration {
                            folder: Some(folder.into()),
                            remote: Some(Remote(server.clone())),
                            ..Default::default()
                        })
                    };
                    {
                        let db = connect();
                        {
                            let mut t = db.get_transaction()?;
                            if seeded {
                                t.synchronize_tables(&["a", "b"])?;
                                t.insert("a", 1_i32, 12_i32)?;
                                t.insert("b", 1_i32, 13_i32)?;
                                t.commit()?;
                            }
                        }
                        let events = AtomicUsize::new(0);
                        let opened = if which == 0 {
                            "skipped"
                        } else {
                            describe((|| {
                                let journal = Journal::from_remote(&db)?;
                                if which == 2 {
                                    let id = journal.get_transaction_number();
                                    journal.add_callback(id, "a".into(), || {
                                        events.fetch_add(1, SeqCst);
                                        Ok(())
                                    })?;
                                    journal.finish_transaction(id)?;
                                }
                                journal.dispose()
                            })())?
                        };
                        let result = (|| {
                            let mut t = db.get_transaction()?;
                            if pair {
                                t.synchronize_tables(&["a", "b"])?;
                            }
                            t.insert("a", 1_i32, 2_i32)?;
                            if pair {
                                t.insert("b", 1_i32, 3_i32)?;
                            }
                            t.commit()
                        })();
                        let after = match result {
                            Ok(()) => "ok".to_owned(),
                            Err(e)
                                if e.get_ref().is_some_and(|cause| {
                                    cause.is::<dbreeze::exceptions::TableNotOperableException>()
                                }) =>
                            {
                                format!("TableNotOperableException={e}")
                            }
                            Err(e) => format!("Unexpected={e}"),
                        };
                        let reason = if db.is_operable() {
                            "-"
                        } else {
                            db.db_is_operable_reason()
                        };
                        println!(
                            "remote-reset {tag} {opened} {} {after} {} {reason}",
                            events.load(SeqCst),
                            boolean(db.is_operable())
                        );
                    }
                    let next = connect();
                    let read = next.get_transaction()?;
                    let a = read.select::<i32, i32>("a", 1)?;
                    let b = read.select::<i32, i32>("b", 1)?;
                    println!(
                        "remote-reopen {tag} {} {} {} {}",
                        boolean(a.exists()),
                        a.value()?.unwrap_or_default(),
                        boolean(b.exists()),
                        b.value()?.unwrap_or_default()
                    );
                }
            }
        }
    }
    Ok(())
}

fn reset_failures(redirected: bool) -> Result<()> {
    use std::sync::atomic::AtomicBool;
    let boolean = |value| if value { "True" } else { "False" };
    struct Link {
        server: RemoteTablesHandler,
        active: AtomicBool,
        requests: Mutex<Vec<(u8, String)>>,
        command: u8,
        skip: usize,
        fault: u8,
    }
    impl dbreeze::remote::Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if self.active.load(SeqCst) {
                let mut requests = self.requests.lock().unwrap();
                let fail = packet[1] == self.command
                    && requests.iter().filter(|(n, _)| *n == self.command).count() == self.skip;
                let position = || u64::from_le_bytes(packet[10..18].try_into().unwrap());
                let details = match packet[1] {
                    op @ (7 | 9) => format!(
                        "{op}.{}.{}",
                        position(),
                        u32::from_le_bytes(packet[18..22].try_into().unwrap())
                    ),
                    4 => format!("4.{}.{}.{}", position(), packet.len() - 19, packet[18]),
                    op => op.to_string(),
                };
                requests.push((packet[1], details));
                drop(requests);
                if fail {
                    if self.fault == 2 {
                        self.server.parse_protocol(packet);
                    }
                    if self.fault == 3 {
                        return Ok(vec![255]);
                    }
                    return Err(io::Error::other("reset transport"));
                }
            }
            Ok(self.server.parse_protocol(packet))
        }
    }
    let group = if redirected {
        "reset-redirect"
    } else {
        "reset-error"
    };
    let base = format!(
        ".artifacts/journal-cases/{group}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (command, skip) in [
        (0, 0),
        (1, 0),
        (9, 0),
        (7, 0),
        (3, 0),
        (1, 1),
        (4, 0),
        (7, 1),
        (7, 2),
        (2, 0),
    ] {
        for fault in if command == 0 { 0..=0 } else { 1..=3 } {
            let link = Arc::new(Link {
                server: RemoteTablesHandler::new(format!("{base}/{command}-{skip}-{fault}"))?,
                active: AtomicBool::new(false),
                requests: Mutex::default(),
                command,
                skip,
                fault,
            });
            let connect = || {
                DBreezeRemoteEngine::new(Configuration {
                    folder: Some("db".into()),
                    remote: Some(Remote(link.clone())),
                    ..Default::default()
                })
            };
            {
                let db = connect();
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["a", "b"])?;
                    tx.insert("a", 1i32, 12i32)?;
                    tx.insert("b", 1i32, 13i32)?;
                    tx.commit()?;
                }
                let (result, operable, reason) = if redirected {
                    drop(db);
                    let config = Arc::new(std::sync::RwLock::new(dbreeze::Net8Configuration {
                        storage: 2,
                        dbreeze_data_folder_name: Some("db".into()),
                        ri_communicator: Some(Remote(Arc::new(RemoteTablesHandler::new(
                            format!("{base}/replacement-{command}-{skip}-{fault}"),
                        )?))),
                        ..Default::default()
                    }));
                    let owner = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
                    drop(owner.get_transaction()?);
                    config.write().unwrap().ri_communicator = Some(Remote(link.clone()));
                    link.active.store(true, SeqCst);
                    let result = describe(Journal::from_remote(&owner).and_then(|j| j.dispose()))?;
                    link.active.store(false, SeqCst);
                    (result, owner.is_operable(), owner.db_is_operable_reason())
                } else {
                    link.active.store(true, SeqCst);
                    let result = describe(Journal::from_remote(&db).and_then(|j| j.dispose()))?;
                    link.active.store(false, SeqCst);
                    (result, db.is_operable(), db.db_is_operable_reason())
                };
                let trace = link
                    .requests
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(_, details)| details.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                let reason = if operable { "-" } else { reason };
                println!(
                    "{group} {command} {skip} {fault} {trace} {} {reason} {result}",
                    boolean(operable)
                );
            }
            let next = connect();
            let read = next.get_transaction()?;
            assert_eq!(read.select::<i32, i32>("a", 1)?.value()?, Some(12));
            assert_eq!(read.select::<i32, i32>("b", 1)?.value()?, Some(13));
        }
    }
    Ok(())
}

fn constructors() -> Result<()> {
    let base = format!(
        ".artifacts/journal-cases/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    live_config(&base)?;
    live_failures(&base)?;
    redirect(&base)?;
    remote_reset(&base)?;
    let file = DBreezeEngine::open(format!("{base}/disk"))?;
    println!("open disk {}", describe(Journal::new(&file))?);
    let remote = DBreezeRemoteEngine::new(Configuration {
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(format!(
            "{base}/remote"
        ))?))),
        folder: Some("scan".into()),
        ..Default::default()
    });
    println!("open remote {}", describe(Journal::from_remote(&remote))?);
    drop(remote.get_transaction()?);
    let events = AtomicUsize::new(0);
    let connected = (|| {
        let j = Journal::from_remote(&remote)?;
        let number = j.get_transaction_number();
        j.add_callback(number, "a".into(), || {
            events.fetch_add(1, SeqCst);
            Ok(())
        })?;
        j.finish_transaction(number)?;
        j.dispose()
    })();
    println!(
        "open connected {} {}",
        describe(connected)?,
        events.load(SeqCst)
    );
    println!("open null {}", describe(Journal::new_net8(None))?);
    Ok(())
}

fn compact() -> Result<()> {
    const LIMIT: u64 = 10 * 1024 * 1024;
    fn size(path: &std::path::Path) -> Result<&'static str> {
        Ok(match std::fs::metadata(path)?.len() {
            n if n > LIMIT => "large",
            64 => "root",
            _ => "small",
        })
    }

    let boolean = |value| if value { "True" } else { "False" };
    for remote in [false, true] {
        for queued in [false, true] {
            let root = std::path::PathBuf::from(".artifacts/journal-cases").join(format!(
                "compact-{}-{}-{remote}-{queued}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let path = root.join("test/_DBreezeTranJrnl");
            if !remote {
                let db = DBreezeEngine::open(root.join("test"))?;
                drop(db.get_transaction()?);
                println!(
                    "compact False {} {} {}",
                    boolean(queued),
                    describe(Journal::new(&db))?,
                    boolean(db.is_operable())
                );
                continue;
            }
            let db = DBreezeRemoteEngine::new(Configuration {
                remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&root)?))),
                folder: Some("test".into()),
                ..Default::default()
            });
            drop(db.get_transaction()?);
            let calls = Arc::new(AtomicUsize::new(0));
            let journal = Arc::new(Journal::from_remote(&db)?);
            let weak = Arc::downgrade(&journal);
            let inside = Arc::new(Mutex::new(""));
            let during = inside.clone();
            let count = calls.clone();
            let file = path.clone();
            journal.add_callback(1, "x".repeat(LIMIT as usize), move || {
                count.fetch_add(1, SeqCst);
                *during.lock().unwrap() = size(&file)?;
                if queued {
                    let count = count.clone();
                    weak.upgrade()
                        .unwrap()
                        .add_callback(2, "next".into(), move || {
                            count.fetch_add(1, SeqCst);
                            Ok(())
                        })?;
                }
                Ok(())
            })?;
            journal.finish_transaction(1)?;
            let first = size(&path)?;
            journal.finish_transaction(2)?;
            let last = size(&path)?;
            let count = calls.clone();
            journal.add_callback(3, "after".into(), move || {
                count.fetch_add(1, SeqCst);
                Ok(())
            })?;
            journal.finish_transaction(3)?;
            println!(
                "compact {} {} {} {first} {last} {} {}",
                boolean(remote),
                boolean(queued),
                inside.lock().unwrap(),
                size(&path)?,
                calls.load(SeqCst)
            );
        }
    }
    Ok(())
}

fn copy_files(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        std::fs::copy(entry.path(), to.join(entry.file_name()))?;
    }
    Ok(())
}

fn read_pair(dir: &std::path::Path) -> Result<String> {
    assert!(dir.join("_DBreezeSchema").is_file());
    let next = DBreezeEngine::open(dir)?;
    let tx = next.get_transaction()?;
    let read = |name| -> Result<String> {
        let row = tx.select::<u8, u8>(name, 11)?;
        if row.exists() {
            Ok(row.value()?.unwrap().to_string())
        } else {
            Ok("missing".into())
        }
    };
    Ok(format!(
        "{},{}",
        read("b<&>Я\tdoc")?,
        read("b&lt;&amp;&gt;Я\tdoc")?
    ))
}

fn routed_recovery(source: &std::path::Path) -> Result<()> {
    use std::{fs, path::PathBuf, sync::RwLock};
    for (from, to) in [(false, true), (true, false), (true, true)] {
        for seed in ["all", "order-reverse", "partial", "order-end", "empty"] {
            let name = format!("route-{}{}-{seed}", u8::from(from), u8::from(to));
            let root = PathBuf::from(".artifacts/journal-cases").join(format!(
                "{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let local = root.join("test");
            let a = root.join("a");
            let b = root.join("b");
            let original = if from { a.join(&local) } else { local.clone() };
            let target = if to { b.join(&local) } else { local.clone() };
            copy_files(&source.join("empty"), &original)?;
            copy_files(&source.join(seed), &target)?;
            let link = Arc::new(GuardLink::default());
            let (state, operable) = {
                let config = Arc::new(RwLock::new(dbreeze::Net8Configuration {
                    storage: if from { 2 } else { 0 },
                    dbreeze_data_folder_name: Some(local),
                    ri_communicator: Some(Remote(Arc::new(RemoteTablesHandler::new(&a)?))),
                    ..Default::default()
                }));
                let redirect = || {
                    let mut cfg = config.write().unwrap();
                    cfg.storage = if to { 2 } else { 0 };
                    cfg.ri_communicator = Some(Remote(link.clone()));
                };
                if from {
                    let owner = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
                    drop(owner.get_transaction()?);
                    redirect();
                    let result = describe(Journal::from_remote(&owner))?;
                    (result, owner.is_operable())
                } else {
                    let owner = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
                    drop(owner.get_transaction()?);
                    redirect();
                    let result = describe(Journal::new(&owner))?;
                    (result, owner.is_operable())
                }
            };
            let expected = source.join(seed);
            assert_eq!(
                fs::read_dir(&target)?.count(),
                fs::read_dir(&expected)?.count()
            );
            for file in fs::read_dir(&expected)? {
                let file = file?;
                assert_eq!(
                    fs::read(file.path())?,
                    fs::read(target.join(file.file_name()))?,
                    "{name}"
                );
            }
            println!(
                "route {name} {state} {} {} {}",
                if operable { "True" } else { "False" },
                link.0.load(SeqCst),
                read_pair(&original)?
            );
        }
    }
    Ok(())
}

fn recover(source: &std::path::Path, recheck: bool) -> Result<()> {
    let folder = if recheck {
        source.to_owned()
    } else {
        source.join("rust")
    };
    let mut cases = std::fs::read_dir(&folder)?
        .map(|e| e.map(|entry| entry.path()))
        .collect::<Result<Vec<_>>>()?;
    cases.sort();
    for path in cases {
        let name = path.file_name().unwrap().to_str().unwrap();
        if recheck {
            println!("{name} {}", read_pair(&path)?);
            continue;
        }
        let open = || -> Result<()> {
            if name.starts_with("r-") {
                let db = DBreezeRemoteEngine::new(Configuration {
                    folder: Some(name.into()),
                    remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&folder)?))),
                    ..Default::default()
                });
                drop(db.get_transaction()?);
            } else {
                let db = DBreezeEngine::open(&path)?;
                drop(db.get_transaction()?);
            }
            Ok(())
        };
        println!("{name} {}", describe(open())?);
    }
    if !recheck {
        routed_recovery(source)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--ownership") {
        let base = format!(
            ".artifacts/journal-ownership/{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        live_config(&base)?;
        return live_failures(&base);
    }
    if std::env::args().nth(1).as_deref() == Some("--reset-failures") {
        reset_failures(false)?;
        return reset_failures(true);
    }
    if let Some(action @ ("--recover" | "--recheck")) = std::env::args().nth(1).as_deref() {
        return recover(
            std::path::Path::new(&std::env::args_os().nth(2).unwrap()),
            action == "--recheck",
        );
    }
    if std::env::args().nth(1).as_deref() == Some("--compact") {
        return compact();
    }
    if std::env::args().nth(1).as_deref() != Some("--groups") {
        constructors()?;
    }
    let db = DBreezeEngine::memory()?;
    let seen = Arc::new(AtomicUsize::new(0));
    let count = AtomicUsize::new(0);
    let j = Arc::new(Journal::new(&db)?);
    let other = Journal::new(&db)?;
    println!(
        "open memory {} {} {} {}",
        j.get_transaction_number(),
        other.get_transaction_number(),
        j.get_transaction_number(),
        other.get_transaction_number()
    );
    other.dispose()?;
    for i in 0..32 {
        let calls = Arc::new(AtomicUsize::new(0));
        let num = match i {
            0 => 0,
            1 => u64::MAX,
            _ => j.get_transaction_number(),
        };
        let register = |name: &str, code| {
            let p = Arc::new(Mutex::new(Participant {
                name: Some(name.into()),
                total: calls.clone(),
                code,
            }));
            j.add_table_for_transaction(num, Some(p.clone())).map(|_| p)
        };
        register("b", 1)?;
        register("A", 2)?;
        register("b", 3)?;
        register("a", 4)?;
        register("é<&>\n", 5)?
            .lock()
            .unwrap()
            .set_table_name("moved".into());
        register("é<&>\n", 6)?;
        register("moved", 7)?;
        match i % 4 {
            0 => j.remove_transaction_from_dictionary(num)?,
            1 => {
                j.remove_transaction_from_dictionary(num)?;
                register("new", 8)?;
            }
            2 => j.finish_transaction(num + 1)?,
            _ => {}
        }
        j.finish_transaction(num)?;
        let after = calls.load(SeqCst);
        j.finish_transaction(num)?;
        register("again", 9)?;
        j.finish_transaction(num)?;
        println!("group {i} {num} {after} {}", calls.load(SeqCst));
    }
    let mut values = std::thread::scope(|s| {
        let handles = (0..8)
            .map(|_| {
                s.spawn(|| {
                    (0..64)
                        .map(|_| j.get_transaction_number())
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    values.sort_unstable();
    values.dedup();
    println!(
        "numbers {} {} {}",
        values.first().unwrap(),
        values.last().unwrap(),
        values.len()
    );
    for (i, name) in [
        None,
        Some(""),
        Some("\0"),
        Some("\u{1f}"),
        Some("\u{fffe}"),
        Some("\u{ffff}"),
        Some(" "),
        Some("a\tb"),
        Some("\r\n"),
        Some("💡"),
        Some("&amp;"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = Arc::new(Mutex::new(Participant {
            name: name.map(str::to_owned),
            total: seen.clone(),
            code: 0,
        }));
        let add = describe(j.add_table_for_transaction(3, Some(p)))?;
        let finish = describe(j.finish_transaction(3))?;
        let repeat = describe(j.finish_transaction(3))?;
        j.remove_transaction_from_dictionary(3)?;
        println!("name {i} {add} {finish} {repeat} {}", seen.load(SeqCst));
    }
    println!(
        "bad-target {}",
        describe(j.add_table_for_transaction(4, None))?
    );
    let weak = Arc::downgrade(&j);
    let first = seen.clone();
    j.add_callback(4, "late".into(), move || {
        first.fetch_add(1, SeqCst);
        let extra = first.clone();
        weak.upgrade()
            .unwrap()
            .add_callback(4, "extra".into(), move || {
                extra.fetch_add(100, SeqCst);
                Ok(())
            })
    })?;
    let late = describe(j.finish_transaction(4))?;
    println!(
        "late {late} {} {}",
        describe(j.remove_transaction_from_dictionary(4))?,
        seen.load(SeqCst)
    );
    j.add_callback(5, "ok".into(), || {
        count.fetch_add(10, SeqCst);
        Ok(())
    })?;
    j.add_callback(5, "retry".into(), || {
        if count.fetch_add(1, SeqCst) == 10 {
            return Err(io::Error::other("retry"));
        }
        Ok(())
    })?;
    for _ in 0..2 {
        let result = describe(j.finish_transaction(5))?;
        println!(
            "retry {result} {} {}",
            count.load(SeqCst),
            if db.is_operable() { "True" } else { "False" }
        );
    }
    j.add_callback(6, "x".into(), || {
        seen.fetch_add(500, SeqCst);
        Ok(())
    })?;
    j.dispose()?;
    j.dispose()?;
    println!(
        "closed {} {} {}",
        describe(j.finish_transaction(6))?,
        seen.load(SeqCst),
        j.get_transaction_number()
    );
    println!(
        "closed {}",
        describe(j.add_callback(6, "new".into(), || {
            seen.fetch_add(1, SeqCst);
            Ok(())
        }))?
    );
    println!(
        "closed {} {}",
        describe(j.finish_transaction(6))?,
        seen.load(SeqCst)
    );
    j.remove_transaction_from_dictionary(6)
}
