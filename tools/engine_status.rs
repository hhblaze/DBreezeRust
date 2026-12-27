//! Public engine observations compared with EngineStatusProbe.cs.
use dbreeze::{
    Configuration, DBreezeEngine, DBreezeRemoteEngine, EngineStatus, LockMode, Net8Configuration,
    Result, StorageMode, VectorLayerConfiguration,
    exceptions::DBreezeException,
    remote::{Remote, RemoteTablesHandler},
    text_search::TextSearchConfiguration,
    utils::FieldError,
};
use std::{
    error::Error,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

fn status(label: &str, s: &EngineStatus) {
    println!(
        "status {label} {} {} [{}]",
        u8::from(s.is_operable()),
        u8::from(s.disposed()),
        s.db_is_operable_reason()
    );
}
fn settings() -> Result<()> {
    let mut config = Configuration::net8();
    let mut text = TextSearchConfiguration::default();
    let vector = VectorLayerConfiguration::default();
    println!(
        "default {} [{}] {} {} {}",
        config.storage() as u8,
        config.database_folder().display(),
        u8::from(config.notify_ahead_when_write_table_possible_deadlock),
        config.alternative_locations.len(),
        u8::from(config.remote.is_none())
    );
    println!(
        "default {} {} {} {} {} {}",
        text.quantity_of_words_in_block,
        text.minimal_block_reserve_in_bytes,
        text.maximal_word_size,
        u8::from(text.use_text_encryptor),
        u8::from(text.text_encryptor.is_none()),
        vector.dense
    );
    text.use_text_encryptor = true;
    text.quantity_of_words_in_block = 7;
    config.text_search_config = text;
    config.vector_layer_config = vector;
    let other = Configuration::net8();
    println!(
        "settings {} {} {} {}",
        other.text_search_config.quantity_of_words_in_block,
        config.text_search_config.quantity_of_words_in_block,
        u8::from(other.text_search_config.use_text_encryptor),
        u8::from(config.text_search_config.use_text_encryptor)
    );
    for path in ["one", "table-Л", "α❄", "a b"] {
        config.set_database_folder(path);
        for mode in [StorageMode::Memory, StorageMode::Disk] {
            config.set_storage(mode)?;
            config.notify_ahead_when_write_table_possible_deadlock = mode == StorageMode::Disk;
            println!(
                "settings {} {} {}",
                config.storage() as u8,
                u8::from(config.database_folder() == Path::new(path)),
                u8::from(config.notify_ahead_when_write_table_possible_deadlock)
            );
        }
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    for n in (i32::from(i16::MIN)..=i32::from(i16::MAX)).chain([i32::MIN, i32::MAX]) {
        config.vector_layer_config.dense = n;
        writeln!(
            out,
            "dense {} {}",
            config.vector_layer_config.dense, other.vector_layer_config.dense
        )?;
    }
    let first = config.backup.clone().unwrap();
    writeln!(
        out,
        "backup [{}] {}",
        first.backup_folder_name()?.display(),
        first.incremental_backup_file_interval_min()?
    )?;
    first.set_incremental_backup_file_interval_min(6)?;
    config.set_backup(None);
    writeln!(
        out,
        "backup {} {}",
        config
            .backup
            .as_ref()
            .unwrap()
            .incremental_backup_file_interval_min()?,
        first.incremental_backup_file_interval_min()?
    )?;
    config.set_backup(Some(first.clone()));
    let assigned = config.backup.as_ref().unwrap();
    writeln!(
        out,
        "backup {}",
        assigned.incremental_backup_file_interval_min()?
    )?;
    for value in (0..=65536).chain([i32::MAX as u32, 1u32 << 31, u32::MAX]) {
        first.set_incremental_backup_file_interval_min(value)?;
        writeln!(
            out,
            "interval {value} {}",
            assigned.incremental_backup_file_interval_min()?
        )?;
    }
    out.flush()
}
fn reject(label: &str, result: Result<DBreezeEngine>) {
    let error = result.err().expect("folder should be rejected");
    if let Some(ex) = DBreezeException::from_io(&error) {
        println!("path {label} {ex} {}", u8::from(ex.source().is_some()));
    } else {
        println!(
            "path {label} {}",
            FieldError::from_io(&error).unwrap().exception_name()
        );
    }
}
fn invalid_paths() -> Result<()> {
    reject("empty", DBreezeEngine::open_net8(Some(Path::new(""))));
    for i in 0..=u16::MAX {
        if let Some(c) = char::from_u32(u32::from(i))
            && c.is_whitespace()
        {
            reject(
                &i.to_string(),
                DBreezeEngine::open_net8(Some(Path::new(&format!(" {c}\t")))),
            );
        }
    }
    reject("config", DBreezeEngine::with_config(Configuration::net8()));
    let file = Path::new("occupied");
    fs::write(file, b"preserve")?;
    reject("file", DBreezeEngine::open_net8(Some(file)));
    reject("child", DBreezeEngine::open_net8(Some(&file.join("child"))));
    let mut config = Configuration::net8();
    config.set_database_folder(file);
    let failed = DBreezeRemoteEngine::new(config);
    let observer = failed.status();
    status("pending", &observer);
    let errors = [
        failed.scheme().err().unwrap(),
        failed.get_transaction().err().unwrap(),
        failed
            .get_transaction_with_lock(LockMode::Exclusive, &["table"])
            .err()
            .unwrap(),
    ];
    let first = DBreezeException::from_io(&errors[0]).unwrap();
    for (i, error) in errors.iter().enumerate() {
        let ex = DBreezeException::from_io(error).unwrap();
        println!(
            "failure {i} {ex} {} {}",
            u8::from(std::ptr::eq(first, ex)),
            u8::from(ex.source().is_some())
        );
        status("failed", &observer);
    }
    drop(failed);
    status("disposed", &observer);
    assert_eq!(fs::read(file)?, b"preserve");
    Ok(())
}
fn exercise(name: &str) -> Result<()> {
    let path = std::env::current_dir()?.join(name);
    let mut config = Configuration::net8();
    config.set_database_folder(&path);
    if name.ends_with("memory") {
        config.set_storage(StorageMode::Memory)?;
    }
    let lazy = name
        .starts_with("lazy-")
        .then(|| DBreezeRemoteEngine::new(config.clone()));
    let local = match name {
        "string" => Some(DBreezeEngine::open_net8(Some(&path))?),
        "lazy-disk" | "lazy-memory" => None,
        _ => Some(DBreezeEngine::with_config(config)?),
    };
    let observer = match &lazy {
        Some(db) => db.status(),
        None => local.as_ref().unwrap().status(),
    };
    status("start", &observer);
    let before = u8::from(path.join("_DBreezeSchema").is_file());
    let scheme = match &lazy {
        Some(db) => db.scheme()?,
        None => local.as_ref().unwrap().scheme(),
    };
    let absent = !scheme.if_user_table_exists("t")?;
    let count = [
        "_DBreezeSchema",
        "_DBreezeResources",
        "_DBreezeTranJrnl",
        "_DBreezeTextIndexer",
    ]
    .into_iter()
    .filter(|n| path.join(n).is_file())
    .count();
    println!("open {name} {before} {count} {}", u8::from(absent));
    let db = match &lazy {
        Some(db) => db.engine()?,
        None => local.as_ref().unwrap(),
    };
    {
        let mut tx = match &lazy {
            Some(remote) => remote.get_transaction()?,
            None => db.get_transaction()?,
        };
        tx.insert("t", 7, 42)?;
        tx.commit()?;
        tx.insert("t", 7, -1)?;
        tx.rollback();
    }
    db.resources().insert("resource", 17)?;
    for mode in [LockMode::Exclusive, LockMode::Shared] {
        let tx = match &lazy {
            Some(remote) => remote.get_transaction_with_lock(mode, &["t"])?,
            None => db.get_transaction_with_lock(mode, &["t"])?,
        };
        println!(
            "read {name} {} {} {} {}",
            mode as u8,
            tx.select::<i32, i32>("t", 7)?.value()?.unwrap(),
            db.resources().select::<i32>("resource")?.unwrap(),
            u8::from(db.scheme().if_user_table_exists("t")?)
        );
    }
    status("open", &observer);
    drop(local);
    drop(lazy);
    status("closed", &observer);
    status("again", &observer);
    Ok(())
}
fn transaction_calls(lazy: bool) -> Result<()> {
    fn ticks() -> i64 {
        621355968000000000
            + (SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                / 100) as i64
    }
    fn error<T>(result: Result<T>) -> String {
        let Err(e) = result else {
            return "ok".to_owned();
        };
        if let Some(ex) = DBreezeException::from_io(&e) {
            format!("{ex}/{}", u8::from(ex.source().is_some()))
        } else {
            FieldError::from_io(&e).unwrap().exception_name().to_owned()
        }
    }
    let label = u8::from(lazy);
    let local = (!lazy).then(DBreezeEngine::memory).transpose()?;
    let remote = lazy.then(|| DBreezeRemoteEngine::new(Default::default()));
    let get = || match &remote {
        Some(db) => db.get_transaction(),
        None => local.as_ref().unwrap().get_transaction(),
    };
    let locked = |mode: i32, names: Option<&[Option<&str>]>| match &remote {
        Some(db) => db.engine()?.get_transaction_with_lock_net8(mode, names),
        None => local
            .as_ref()
            .unwrap()
            .get_transaction_with_lock_net8(mode, names),
    };
    let masks: [Option<&[Option<&str>]>; 13] = [
        None,
        Some(&[]),
        Some(&[None]),
        Some(&[Some("")]),
        Some(&[Some("a")]),
        Some(&[Some("a"), Some("a"), Some("#")]),
        Some(&[Some("a*"), Some("b$")]),
        Some(&[Some("#")]),
        Some(&[Some("z"), None]),
        Some(&[Some("#/x")]),
        Some(&[Some("users/*more")]),
        Some(&[Some("a#")]),
        Some(&[Some("*/test"), None]),
    ];
    for mode in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
        for (i, &names) in masks.iter().enumerate() {
            let mut observed = "-".to_owned();
            let before = ticks();
            let result = error(locked(mode, names).map(|mut tx| {
                let now = ticks();
                let id = tx.managed_thread_id;
                tx.created_udt = if (before..=now).contains(&tx.created_udt) {
                    9
                } else {
                    0
                };
                tx.managed_thread_id = id;
                let nested = error(get());
                let again = error(locked(mode, None));
                observed = format!(
                    "{} {} {nested} {again}",
                    u8::from(id == std::thread::current().id()),
                    tx.created_udt
                );
            }));
            println!("session {label} {mode} {i} {result} {observed}");
        }
    }
    for array in [false, true] {
        for state in 0..6 {
            for (i, &names) in masks.iter().enumerate() {
                let mut tx = get()?;
                if (1..=3).contains(&state) {
                    tx.insert("prior", 1, 1)?;
                }
                match state {
                    2 | 4 => tx.commit()?,
                    3 => tx.rollback(),
                    5 => tx.synchronize_tables(&["prior"])?,
                    _ => {}
                }
                let mut call = |names: Option<&[Option<&str>]>| {
                    error(if array {
                        tx.synchronize_tables_net8(names)
                    } else {
                        tx.synchronize_tables_list_net8(names)
                    })
                };
                let first = call(names);
                let second = call(Some(&[Some("a")]));
                println!(
                    "reserve {label} {} {state} {i} {first} {second}",
                    u8::from(array)
                );
            }
        }
    }
    for mode in [-1, 1, 2] {
        for outer in [2, 4, 5, 7, 8] {
            for inner in [2, 4, 7, 8] {
                let result = match locked(mode, masks[outer]) {
                    Ok(_tx) => std::thread::scope(|s| {
                        s.spawn(|| error(locked(1, masks[inner]))).join().unwrap()
                    }),
                    Err(e) => error::<()>(Err(e)),
                };
                println!("peer {label} {mode} {outer} {inner} {result}");
            }
        }
    }
    Ok(())
}

fn failed_route() -> Result<()> {
    for variant in ["file", "location", "locations"] {
        let folder = format!("ghost-{variant}");
        let file = format!("{folder}.data");
        fs::write(&file, [99])?;
        let config = Net8Configuration {
            dbreeze_data_folder_name: Some(folder.clone().into()),
            alternative_tables_locations: (variant != "locations").then(|| {
                vec![(
                    "engine".into(),
                    (variant == "file").then(|| PathBuf::from(&file)),
                )]
            }),
            ..Default::default()
        };
        {
            let shared = Arc::new(RwLock::new(Net8Configuration {
                dbreeze_data_folder_name: config.dbreeze_data_folder_name.clone(),
                ..Default::default()
            }));
            let db = DBreezeEngine::with_shared_config_net8(Some(shared.clone()))?;
            *shared.write().unwrap() = config;
            let mut tx = db.get_transaction()?;
            let err = tx.insert("engine", 1i32, 12i32).unwrap_err();
            if variant != "file" {
                let ex = DBreezeException::from_io(&err).unwrap();
                assert_eq!(
                    ex.to_string(),
                    "Getting table \"@utengine\" from the schema failed!"
                );
                let cause = ex.source().unwrap().downcast_ref::<io::Error>().unwrap();
                assert_eq!(FieldError::from_io(cause), Some(FieldError::ArgumentNull));
            }
            tx.rollback();
            assert!(!db.scheme().if_user_table_exists("engine")?);
            assert!(db.is_operable());
        }
        assert_eq!(fs::read(&file)?, [99]);
        let db = DBreezeEngine::open(folder)?;
        println!(
            "route {variant} {} {}",
            u8::from(db.scheme().if_user_table_exists("engine")?),
            db.scheme().get_user_table_names_starting_with("en")?.len()
        );
    }
    Ok(())
}

fn clr_settings() -> Result<()> {
    let transport = Remote(Arc::new(RemoteTablesHandler::new("srv")?));
    let mut shared = Net8Configuration {
        ri_communicator: Some(transport.clone()),
        ..Default::default()
    };
    {
        let mut out = io::BufWriter::new(io::stdout().lock());
        for n in (i32::from(i16::MIN)..=i32::from(i16::MAX)).chain([i32::MIN, i32::MAX]) {
            shared.storage = n;
            let text = shared.text_search_config.as_mut().unwrap();
            text.quantity_of_words_in_block = n;
            text.minimal_block_reserve_in_bytes = !n;
            text.maximal_word_size = n;
            let vector = shared.vector_layer_config.as_mut().unwrap();
            vector.dense = n;
            writeln!(
                out,
                "fields {} {} {} {} {} {}",
                shared.storage,
                text.quantity_of_words_in_block,
                text.minimal_block_reserve_in_bytes,
                text.maximal_word_size,
                vector.dense,
                u8::from(Arc::ptr_eq(
                    &transport.0,
                    &shared.ri_communicator.as_ref().unwrap().0
                ))
            )?;
        }
        out.flush()?;
    }
    for path in [
        None,
        Some(""),
        Some(" "),
        Some("\t"),
        Some("D:relative"),
        Some("tmp/../x"),
        Some("Москва/ä"),
        Some("\0"),
    ] {
        shared.dbreeze_data_folder_name = path.map(PathBuf::from);
        for mode in [1, 0, 2] {
            shared.storage = mode;
            let text = shared.dbreeze_data_folder_name.as_deref().map_or_else(
                || "-".into(),
                |path| {
                    path.to_str()
                        .unwrap()
                        .as_bytes()
                        .iter()
                        .map(|b| format!("{b:02X}"))
                        .collect::<String>()
                },
            );
            println!("folder {} {text}", shared.storage);
        }
    }
    for memory in [false, true] {
        let label = u8::from(memory);
        let path = PathBuf::from(format!("changed-{label}"));
        let cfg = Arc::new(RwLock::new(Net8Configuration::default()));
        let lazy = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
        {
            let mut cfg = cfg.write().unwrap();
            cfg.dbreeze_data_folder_name = Some(path.clone());
            if memory {
                cfg.storage = 1;
            }
        }
        let mut tx = lazy.get_transaction()?;
        tx.insert("lazy", 1, 16)?;
        tx.commit()?;
        println!(
            "changed {label} {} {}",
            u8::from(path.join("_DBreezeSchema").is_file()),
            tx.select::<i32, i32>("lazy", 1)?.value()?.unwrap()
        );
    }
    for lazy in [false, true] {
        for first in [false, true] {
            let label = format!("{}{}", u8::from(lazy), u8::from(first));
            let folder = PathBuf::from(format!("locations-{label}"));
            let alt = PathBuf::from(format!("alt-{label}"));
            let mut locations = vec![
                ("item".into(), Some(PathBuf::new())),
                ("item*".into(), Some(alt.clone())),
            ];
            if !first {
                locations.reverse();
            }
            let cfg = Net8Configuration {
                dbreeze_data_folder_name: Some(folder),
                alternative_tables_locations: Some(locations),
                ..Default::default()
            };
            let local;
            let remote;
            let db = if lazy {
                remote = DBreezeRemoteEngine::new_net8(Some(Arc::new(RwLock::new(cfg))))?;
                remote.engine()?
            } else {
                local = DBreezeEngine::with_config_net8(Some(&cfg))?;
                &local
            };
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["item", "items", "base"])?;
                tx.insert("item", 7, 81)?;
                tx.insert("items", 7, 82)?;
                tx.insert("base", 7, 83)?;
                tx.commit()?;
            }
            for name in ["item", "items", "base"] {
                let path = db.scheme().get_table_path_from_table_name(name)?.unwrap();
                let route = if path == Path::new("MEMORY") {
                    "memory"
                } else if path.parent() == Some(&std::path::absolute(&alt)?) {
                    "alt"
                } else {
                    "main"
                };
                println!(
                    "placement {label} {name} {route} {}",
                    u8::from(path.is_file())
                );
            }
        }
    }
    fn code(err: &io::Error) -> String {
        if let Some(ex) = DBreezeException::from_io(err) {
            format!("{ex} {}", u8::from(ex.source().is_some()))
        } else {
            FieldError::from_io(err)
                .unwrap()
                .exception_name()
                .to_owned()
        }
    }
    println!(
        "init null new {}",
        code(&DBreezeEngine::with_config_net8(None).err().unwrap())
    );
    println!(
        "init null-string new {}",
        code(&DBreezeEngine::open_net8(None).err().unwrap())
    );
    println!(
        "init null-remote new {}",
        code(&DBreezeRemoteEngine::new_net8(None).err().unwrap())
    );
    for lazy in [false, true] {
        for label in [
            "null-path",
            "null-hint",
            "missing",
            "remote",
            "memory",
            "disk",
            "vector",
            "text",
            "mode",
            "negative",
            "empty",
            "space",
            "hint",
        ] {
            let key = format!("{label}-{}", u8::from(lazy));
            let mut cfg = Net8Configuration {
                storage: 1,
                dbreeze_data_folder_name: Some(PathBuf::from(&key)),
                ..Default::default()
            };
            match label {
                "null-path" => {
                    cfg.storage = 0;
                    cfg.dbreeze_data_folder_name = None;
                }
                "null-hint" => cfg.dbreeze_data_folder_name = None,
                "missing" => cfg.storage = 2,
                "remote" => {
                    cfg.storage = 2;
                    cfg.ri_communicator = Some(transport.clone());
                }
                "memory" => cfg.ri_communicator = Some(transport.clone()),
                "disk" => {
                    cfg.storage = 0;
                    cfg.ri_communicator = Some(transport.clone());
                }
                "vector" => cfg.vector_layer_config = None,
                "text" => cfg.text_search_config = None,
                "mode" => cfg.storage = 3,
                "negative" => cfg.storage = -1,
                "empty" | "space" | "hint" => {
                    cfg.storage = i32::from(label == "hint");
                    cfg.dbreeze_data_folder_name =
                        Some(PathBuf::from(if label == "space" { " " } else { "" }));
                }
                _ => unreachable!(),
            }
            let mut phase = "new";
            let mut attempt = || -> Result<i32> {
                let local;
                let remote;
                let db = if lazy {
                    remote =
                        DBreezeRemoteEngine::new_net8(Some(Arc::new(RwLock::new(cfg.clone()))))?;
                    phase = "ready";
                    remote.engine()?
                } else {
                    local = DBreezeEngine::with_config_net8(Some(&cfg))?;
                    &local
                };
                phase = "ready";
                let mut tx = db.get_transaction()?;
                phase = "tx";
                tx.insert("engine", 1, 12)?;
                tx.commit()?;
                phase = "ok";
                Ok(tx.select::<i32, i32>("engine", 1)?.value()?.unwrap())
            };
            let result = attempt().map_or_else(|e| code(&e), |n| n.to_string());
            println!("init {key} {phase} {result}");
        }
    }
    Ok(())
}

fn resource_fields() -> Result<()> {
    for disk in [false, true] {
        for choice in 0..3 {
            for explicit in [false, true] {
                let id = format!("{}{}{}", u8::from(disk), choice, u8::from(explicit));
                let open = |suffix: &str| {
                    if disk {
                        DBreezeEngine::open(format!("binding-{id}{suffix}"))
                    } else {
                        DBreezeEngine::memory()
                    }
                };
                let donor = open("other")?;
                let mut engine = open("own")?.into_net8_engine()?;
                engine.original_resources().insert("marker", 15)?;
                donor.resources_net8()?.insert("marker", 26)?;
                let read = |source: Option<dbreeze::Resources<'_>>| -> Result<String> {
                    let Some(resources) = source else {
                        return Ok("-".into());
                    };
                    match resources.select::<i32>("marker") {
                        Ok(n) => Ok(n.unwrap_or_default().to_string()),
                        Err(e)
                            if e.get_ref()
                                .is_some_and(|inner| inner.is::<dbreeze::ResourcesDisposed>()) =>
                        {
                            Ok("closed".into())
                        }
                        Err(e) => Err(e),
                    }
                };
                let show = |e: &dbreeze::Net8Engine<'_>, op: &str| -> Result<()> {
                    println!(
                        "binding {id} {op} {} {} {}",
                        read(e.resources())?,
                        read(Some(e.original_resources()))?,
                        read(Some(donor.resources()))?
                    );
                    Ok(())
                };
                show(&engine, "initial")?;
                engine.set_resources(None);
                show(&engine, "null")?;
                engine.set_resources(Some(donor.resources()));
                show(&engine, "redirect")?;
                engine.resources().unwrap().insert("marker", 37)?;
                show(&engine, "edit")?;
                engine.restore_resources();
                show(&engine, "restore")?;
                if choice == 1 {
                    engine.set_resources(None);
                }
                if choice == 2 {
                    engine.set_resources(Some(donor.resources()));
                }
                show(&engine, "final")?;
                if explicit {
                    engine.dispose()?;
                } else {
                    drop(engine);
                }
                let mut tx = donor.get_transaction()?;
                tx.insert("active", 1, 9)?;
                tx.commit()?;
                println!(
                    "binding {id} closed {} {}",
                    read(Some(donor.resources()))?,
                    tx.select::<i32, i32>("active", 1)?.value()?.unwrap()
                );
            }
        }
    }
    Ok(())
}
fn notifications() -> Result<()> {
    use dbreeze::BackgroundNotifier;
    use std::{
        sync::{Mutex, mpsc::channel},
        thread,
        time::Duration,
    };
    let timeout = Duration::from_secs(20);
    for mode in ["memory", "disk", "lazy", "remote"] {
        let lazy;
        let local;
        let engine = match mode {
            "lazy" | "remote" => {
                let mut cfg = Configuration::default();
                if mode == "remote" {
                    cfg.folder = Some("notify".into());
                    cfg.remote = Some(Remote(Arc::new(RemoteTablesHandler::new(
                        "notify-server-remote",
                    )?)));
                }
                lazy = DBreezeRemoteEngine::new(cfg);
                lazy.engine()?
            }
            _ => {
                local = if mode == "memory" {
                    DBreezeEngine::memory()?
                } else {
                    DBreezeEngine::open("notifications-disk")?
                };
                &local
            }
        };
        let caller = thread::current().id();
        let (events, queued) = channel();
        let (release, gate) = channel();
        let (finished, done) = channel();
        let gate = Arc::new(Mutex::new(gate));
        let observer = |index: i32| -> BackgroundNotifier {
            let events = events.clone();
            let gate = gate.clone();
            let finished = finished.clone();
            Arc::new(move |name, error| {
                events
                    .send(format!(
                        "{index} {name} {} {}",
                        u8::from(error.is_some()),
                        u8::from(thread::current().id() == caller)
                    ))
                    .unwrap();
                if index == 1 {
                    let _ = gate.lock().unwrap().recv_timeout(timeout);
                    finished.send(()).unwrap();
                }
            })
        };
        let first = observer(1);
        let second = observer(2);
        let current = |callback: &BackgroundNotifier| -> Result<u8> {
            Ok(u8::from(
                engine
                    .background_tasks_external_notifier()?
                    .is_some_and(|c| Arc::ptr_eq(&c, callback)),
            ))
        };
        println!(
            "notify {mode} default {}",
            u8::from(engine.background_tasks_external_notifier()?.is_none())
        );
        engine.set_background_tasks_external_notifier_net8(Some(first.clone()))?;
        {
            let mut tx = engine.get_transaction()?;
            tx.text_insert_deferred("work", &[1], "", "apple")?;
            tx.commit()?;
            println!(
                "notify {mode} start {} {}",
                current(&first)?,
                queued.recv_timeout(timeout).unwrap()
            );
            engine.set_background_tasks_external_notifier_net8(Some(second.clone()))?;
        }
        let event = queued.recv_timeout(timeout).unwrap();
        println!(
            "notify {mode} end {} {event} {}",
            current(&second)?,
            u8::from(done.try_recv().is_ok())
        );
        release.send(()).unwrap();
        done.recv_timeout(timeout).unwrap();
        engine.set_background_tasks_external_notifier_net8(None)?;
        let reader = engine.get_transaction()?;
        println!(
            "notify {mode} clear {} {}",
            u8::from(engine.background_tasks_external_notifier()?.is_none()),
            reader
                .text_search("work", "", "apple", false)?
                .document_ids()
                .count()
        );
    }
    Ok(())
}
fn owner_field(lazy: bool) -> Result<()> {
    use dbreeze::Transaction;
    use std::{sync::mpsc::channel, time::Duration};
    let local;
    let deferred;
    let engine = if lazy {
        deferred = DBreezeRemoteEngine::new(Default::default());
        deferred.engine()?
    } else {
        local = DBreezeEngine::memory()?;
        &local
    };
    {
        let mut tx = engine.get_transaction()?;
        tx.insert("active", 1, 11)?;
        tx.commit()?;
    }
    let (release, gate) = channel();
    let (ready, rx) = channel();
    std::thread::scope(|s| -> Result<()> {
        let peer = s.spawn(move || -> Result<()> {
            let observer = engine.get_transaction()?;
            ready.send(observer.managed_thread_id_net8).unwrap();
            let _ = gate.recv_timeout(Duration::from_secs(30));
            Ok(())
        });
        let peer_id = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        for (choice, changed) in [0, -1, i32::MIN, i32::MAX, peer_id].into_iter().enumerate() {
            for draft in [false, true] {
                for dirty in [false, true] {
                    for fresh in [false, true] {
                        let mut tx = engine.get_transaction()?;
                        let owner = tx.managed_thread_id_net8;
                        assert_eq!(owner, Transaction::current_managed_thread_id_net8());
                        if draft {
                            tx.insert("active", 1, 23)?;
                        }
                        tx.read_visibility_scope_modifier_generate_new_table_for_read = fresh;
                        tx.read_visibility_scope_modifier_dirty_read = dirty;
                        tx.managed_thread_id_net8 = changed;
                        let show = |name: &str, result: Result<String>| {
                            let status = result.unwrap_or_else(|e| {
                                if let Some(ex) = DBreezeException::from_io(&e) {
                                    format!("{ex}/{}", u8::from(ex.source().is_some()))
                                } else {
                                    FieldError::from_io(&e).unwrap().exception_name().into()
                                }
                            });
                            println!(
                                "owner {} {choice} {}{}{} {name} {status}",
                                u8::from(lazy),
                                u8::from(draft),
                                u8::from(dirty),
                                u8::from(fresh)
                            );
                        };
                        show(
                            "id",
                            Ok(
                                u8::from(tx.managed_thread_id_net8 == changed && changed != owner)
                                    .to_string(),
                            ),
                        );
                        show(
                            "point",
                            tx.select::<i32, i32>("active", 1)
                                .and_then(|row| Ok(row.value()?.unwrap_or_default().to_string())),
                        );
                        show(
                            "scope",
                            tx.select_with_read_visibility_scope::<i32, i32>("active", 1)
                                .and_then(|row| Ok(row.value()?.unwrap_or_default().to_string())),
                        );
                        show("count", tx.count("active").map(|n| n.to_string()));
                        show(
                            "rows",
                            tx.scan::<i32, i32>("active", dbreeze::Scan::default())
                                .and_then(|rows| {
                                    let values = rows
                                        .map(|r| Ok(r?.value()?.unwrap().to_string()))
                                        .collect::<Result<Vec<_>>>()?;
                                    Ok(values.join(","))
                                }),
                        );
                        show(
                            "empty",
                            tx.select::<i32, i32>("absent", 1)
                                .map(|row| u8::from(row.exists()).to_string()),
                        );
                        show("write", tx.insert("active", 1, 9).map(|_| "ok".into()));
                        show("commit", tx.commit().map(|_| "ok".into()));
                        show("rollback", tx.rollback_net8().map(|_| "ok".into()));
                        show(
                            "sync",
                            tx.synchronize_tables(&["active"]).map(|_| "ok".into()),
                        );
                        show(
                            "null",
                            tx.synchronize_tables_net8(None).map(|_| "ok".into()),
                        );
                        tx.managed_thread_id_net8 = owner;
                        show(
                            "restored",
                            tx.select::<i32, i32>("active", 1)
                                .and_then(|row| Ok(row.value()?.unwrap_or_default().to_string())),
                        );
                        show(
                            "reserve",
                            tx.synchronize_tables(&["active"]).map(|_| "ok".into()),
                        );
                        tx.rollback_net8()?;
                    }
                }
            }
        }
        release.send(()).unwrap();
        peer.join().unwrap()
    })
}

fn released_owner() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.managed_thread_id_net8 = -1;
    }
    let _next = db.get_transaction()?;
    println!("released opened");
    Ok(())
}
fn dense_binding() -> Result<()> {
    use dbreeze::vector::Net8VectorTableParameters as Params;
    let choices = [
        None,
        Some(i32::MIN),
        Some(-1),
        Some(0),
        Some(1),
        Some(1000),
        Some(i32::MAX),
    ];
    let setting =
        |i: usize| choices[i % choices.len()].map(|dense| VectorLayerConfiguration { dense });
    for lazy in [false, true] {
        for i in 0..choices.len() {
            let cfg = Arc::new(RwLock::new(Net8Configuration {
                storage: StorageMode::Memory as i32,
                vector_layer_config: setting(i),
                ..Default::default()
            }));
            let local;
            let deferred;
            let db = if lazy {
                deferred = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
                deferred.engine()?
            } else {
                local = DBreezeEngine::with_config_net8(Some(&cfg.read().unwrap()))?;
                &local
            };
            for phase in 0..3 {
                if phase != 0 {
                    cfg.write().unwrap().vector_layer_config = setting(i + phase);
                }
                for single in [false, true] {
                    let name = if single { "single" } else { "double" };
                    macro_rules! run {
                        ($ty:ty) => {{
                            let p = Params::<$ty> {
                                quantity_of_logical_processors_to_compute: 1,
                                ..Default::default()
                            };
                            if phase < 2 {
                                let mut t = db.get_transaction()?;
                                t.vectors_insert_net8(
                                    name,
                                    Some(&mut [(
                                        phase as i64 + 1,
                                        if phase == 0 {
                                            vec![1., 0.]
                                        } else {
                                            vec![0., 1.]
                                        },
                                    )]),
                                    Some(&p),
                                )?;
                                t.commit()?;
                            }
                            let mut t = db.get_transaction()?;
                            let n = t.vectors_count_net8(name, Some(&p), false)?;
                            let hits = t.vectors_search_similar_net8(
                                name,
                                &mut [1., 0.],
                                8,
                                Some(&p),
                                true,
                            )?;
                            (
                                n,
                                hits.iter()
                                    .map(|(id, _)| id.to_string())
                                    .collect::<Vec<_>>()
                                    .join(","),
                            )
                        }};
                    }
                    let (count, ids) = if single { run!(f32) } else { run!(f64) };
                    let dense = cfg
                        .read()
                        .unwrap()
                        .vector_layer_config
                        .map(|v| v.dense.to_string())
                        .unwrap_or_default();
                    println!(
                        "dense-binding {} {i} {phase} {} {dense} {count} [{ids}]",
                        u8::from(lazy),
                        u8::from(single)
                    );
                }
            }
        }
    }
    Ok(())
}
fn text_binding() -> Result<()> {
    use dbreeze::text_search::{Net8TextSearchConfiguration as Settings, WabiStreamCrypto};
    fn show<T>(value: Result<T>, map: impl FnOnce(T) -> String) -> String {
        match value {
            Ok(t) => map(t),
            Err(e) => FieldError::from_io(&e)
                .unwrap_or_else(|| panic!("{e}"))
                .exception_name()
                .into(),
        }
    }
    let call = |r| show(r, |()| "ok".into());
    let settings = |width, encrypted| Settings {
        maximal_word_size: width,
        quantity_of_words_in_block: 4,
        minimal_block_reserve_in_bytes: 128,
        use_text_encryptor: encrypted,
        text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[0; 16], [0; 16]).unwrap())),
    };
    for lazy in [false, true] {
        for start in 0..3 {
            let cfg = Arc::new(RwLock::new(Net8Configuration {
                storage: StorageMode::Memory as i32,
                text_search_config: (start != 0).then(|| settings(5, start == 2)),
                ..Default::default()
            }));
            let local;
            let deferred;
            let db = if lazy {
                deferred = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
                deferred.engine()?
            } else {
                local = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))?;
                &local
            };
            for phase in 0..5 {
                {
                    let mut cfg = cfg.write().unwrap();
                    match phase {
                        1 => cfg.text_search_config = Some(settings(4, false)),
                        2 => cfg.text_search_config.as_mut().unwrap().maximal_word_size = 8,
                        3 => cfg.text_search_config = Some(settings(6, true)),
                        4 => cfg.text_search_config = None,
                        _ => (),
                    }
                }
                let emit = |key: &str, result: String| {
                    println!(
                        "text-binding {} {start} {phase} {key} {result}",
                        u8::from(lazy)
                    )
                };
                let table = format!("words{phase}");
                let name = Some(table.as_str());
                let id = Some(&[1u8][..]);
                {
                    let mut tx = db.get_transaction()?;
                    emit(
                        "null-key",
                        call(tx.text_insert_net8(name, None, Some("alpha"), None, false, 3)),
                    );
                    emit(
                        "empty-append",
                        call(tx.text_append_net8(name, id, None, None, false, 3, false)),
                    );
                    emit(
                        "empty-remove",
                        call(tx.text_remove_net8(name, id, Some(""), false, 3)),
                    );
                    emit(
                        "insert",
                        call(tx.text_insert_net8(
                            name,
                            id,
                            Some("abcdefghijk"),
                            Some("red"),
                            false,
                            3,
                        )),
                    );
                    if cfg.read().unwrap().text_search_config.is_none() {
                        emit(
                            "append",
                            call(tx.text_append_net8(
                                name,
                                id,
                                Some("alpha"),
                                None,
                                false,
                                3,
                                false,
                            )),
                        );
                        emit(
                            "remove",
                            call(tx.text_remove_net8(name, id, Some("alpha"), false, 3)),
                        );
                        emit("clear", call(tx.text_remove_all_net8(name, id, false)));
                        emit(
                            "migrate",
                            call(tx.support_migration_encrypt_text_search_table(
                                Some("words2"),
                                Some("target"),
                            )),
                        );
                    }
                    emit("finish", call(tx.commit()));
                }
                let read = db.get_transaction()?;
                emit(
                    "table",
                    u8::from(db.scheme().if_user_table_exists(&table)?).to_string(),
                );
                emit(
                    "marker",
                    read.select::<_, i32>(&table, 14u8)?
                        .value()?
                        .unwrap_or_default()
                        .to_string(),
                );
                for j in 0..=phase {
                    let n = format!("words{j}");
                    emit(
                        &format!("get{j}"),
                        show(
                            read.text_get_documents_searchables_net8(Some(&n), Some(&[id])),
                            |rows| {
                                rows.into_iter()
                                    .flat_map(|(_, v)| v)
                                    .collect::<Vec<_>>()
                                    .join(",")
                            },
                        ),
                    );
                    emit(
                        &format!("query{j}"),
                        show(read.text_search(&n, "", "red", false), |r| {
                            r.document_ids().count().to_string()
                        }),
                    );
                }
            }
        }
    }
    Ok(())
}
fn remote_binding() -> Result<()> {
    use dbreeze::remote::Communicator;
    use std::{
        collections::{BTreeSet, HashMap},
        sync::Mutex,
    };
    struct Route {
        server: Arc<RemoteTablesHandler>,
        names: Mutex<HashMap<[u8; 8], String>>,
        traffic: Mutex<BTreeSet<String>>,
        closed: std::sync::mpsc::Sender<()>,
    }
    impl Route {
        fn take(&self) -> String {
            let traffic = std::mem::take(&mut *self.traffic.lock().unwrap());
            format!("[{}]", traffic.into_iter().collect::<Vec<_>>().join(","))
        }
    }
    impl Communicator for Route {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            let reply = self.server.send(packet)?;
            let mut names = self.names.lock().unwrap();
            let mut traffic = self.traffic.lock().unwrap();
            match packet[1] {
                1 => {
                    let path = std::str::from_utf8(&packet[6..]).unwrap();
                    let name = path.rsplit('/').next().unwrap();
                    names.insert(reply[1..9].try_into().unwrap(), name.into());
                    if name.parse::<u64>().is_ok() {
                        traffic.insert(format!("open{name}"));
                    }
                }
                2 => {
                    let id: [u8; 8] = packet[2..10].try_into().unwrap();
                    if names.remove(&id).is_some_and(|s| s.parse::<u64>().is_ok()) {
                        let _ = self.closed.send(());
                    }
                }
                4..=6 => {
                    let id: [u8; 8] = packet[2..10].try_into().unwrap();
                    let name = &names[&id];
                    if name.parse::<u64>().is_ok() || name == "_DBreezeSchema" {
                        traffic.insert(format!("write{name}"));
                    }
                }
                _ => {}
            }
            Ok(reply)
        }
    }
    let route = |server: &Arc<RemoteTablesHandler>, closed| {
        Arc::new(Route {
            server: server.clone(),
            names: Default::default(),
            traffic: Default::default(),
            closed,
        })
    };
    {
        let server = Arc::new(RemoteTablesHandler::new("channel")?);
        let a = route(&server, std::sync::mpsc::channel().0);
        let b = route(&server, std::sync::mpsc::channel().0);
        let channel = |i: i32| match i % 3 {
            0 => Some(Remote(b.clone())),
            1 => Some(Remote(a.clone())),
            _ => None,
        };
        let config = Arc::new(RwLock::new(Net8Configuration {
            storage: StorageMode::RemoteInstance as i32,
            dbreeze_data_folder_name: Some("routes".into()),
            ri_communicator: channel(0),
            ..Default::default()
        }));
        let engine = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
        config.write().unwrap().ri_communicator = channel(1);
        drop(engine.get_transaction()?);
        a.take();
        b.take();
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["r0", "r1", "r3", "r7"])?;
        for i in 0..9 {
            config.write().unwrap().ri_communicator = channel(i);
            let table = format!(
                "r{}",
                match i {
                    2 | 4 | 6 => 0,
                    5 | 8 => 1,
                    _ => i,
                }
            );
            if i == 2 {
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            tx.insert(&table, i, i + 62)?;
            tx.commit()?;
            println!(
                "remote-binding {i} {table} {} {} {} {}",
                tx.select::<i32, i32>(&table, i)?.value()?.unwrap(),
                tx.count(&table)?,
                a.take(),
                b.take()
            );
        }
        for i in 0..2 {
            config.write().unwrap().ri_communicator = channel(1 - i);
            let table = format!("r{i}");
            tx.remove_all_keys_with_recreation(&table)?;
            tx.insert(&table, 1i32, 7i32)?;
            tx.commit()?;
            println!(
                "remote-binding recreate {i} {} {} {}",
                tx.count(&table)?,
                a.take(),
                b.take()
            );
        }
        drop(tx);
        config.write().unwrap().ri_communicator = None;
        let error = engine.get_transaction().err().expect("missing channel");
        let ex = DBreezeException::from_io(&error).unwrap();
        println!(
            "remote-binding missing {ex} {} {}",
            u8::from(ex.source().is_some()),
            u8::from(engine.is_operable())
        );
        println!(
            "channel-name {}",
            u8::from(engine.scheme()?.if_user_table_exists("missing")?)
        );
    }
    let server = Arc::new(RemoteTablesHandler::new("channel-idle")?);
    let (sa, ra) = std::sync::mpsc::channel();
    let (sb, _rb) = std::sync::mpsc::channel();
    let (a, b) = (route(&server, sa), route(&server, sb));
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::RemoteInstance as i32,
        dbreeze_data_folder_name: Some("idle".into()),
        ri_communicator: Some(Remote(a.clone())),
        ..Default::default()
    }));
    let engine = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
    for i in 0i32..3 {
        config.write().unwrap().ri_communicator = Some(Remote(a.clone()));
        {
            let mut tx = engine.get_transaction()?;
            if i == 1 {
                config.write().unwrap().ri_communicator = Some(Remote(b.clone()));
            }
            tx.insert("r0", i, i + 40)?;
            tx.commit()?;
            println!(
                "remote-idle {i} {} {} {} {}",
                tx.select::<i32, i32>("r0", 0)?.value()?.unwrap(),
                tx.count("r0")?,
                a.take(),
                b.take()
            );
        }
        ra.recv_timeout(std::time::Duration::from_secs(10))
            .expect("Remote table did not close");
        config.write().unwrap().ri_communicator = None;
        let err = engine.get_transaction().err().expect("missing channel");
        let ex = DBreezeException::from_io(&err).unwrap();
        assert!(ex.source().is_some());
        println!(
            "remote-idle missing {i} {ex} {} {}",
            u8::from(engine.is_operable()),
            u8::from(engine.scheme()?.if_user_table_exists("r0")?)
        );
    }
    let server = Arc::new(RemoteTablesHandler::new("channel-fixed")?);
    let (send, closed) = std::sync::mpsc::channel();
    let link = route(&server, send);
    let fixed = DBreezeRemoteEngine::new(dbreeze::Configuration {
        folder: Some("fixed".into()),
        remote: Some(Remote(link.clone())),
        alternative_locations: vec![
            ("ram".into(), None),
            ("client".into(), Some("channel-client".into())),
        ],
        ..Default::default()
    });
    for i in 0i32..4 {
        {
            let mut tx = fixed.get_transaction()?;
            tx.synchronize_tables(&["r", "ram", "client"])?;
            tx.insert("r", i, i + 40)?;
            tx.insert("ram", i, i + 50)?;
            tx.insert("client", i, i + 60)?;
            if i == 1 {
                tx.rollback()
            } else {
                tx.commit()?;
            }
            println!(
                "remote-fixed {i} {} {} {} {} {}",
                tx.select::<i32, i32>("r", 0)?.value()?.unwrap(),
                tx.count("r")?,
                tx.count("ram")?,
                tx.count("client")?,
                link.take()
            );
        }
        closed
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("Mixed remote table did not close");
    }
    Ok(())
}
fn placement_binding() -> Result<()> {
    for lazy in [false, true] {
        for memory in [false, true] {
            let label = format!("{}{}", u8::from(lazy), u8::from(memory));
            let folder = PathBuf::from(format!("locations-binding-{label}"));
            let alt = PathBuf::from(format!("locations-binding-{label}-alternate"));
            let second = PathBuf::from(format!("locations-binding-{label}-other"));
            let cfg = Arc::new(RwLock::new(Net8Configuration {
                backup: if memory {
                    dbreeze::backup::Backup::new(format!("locations-binding-{label}-backup"))?
                } else {
                    Default::default()
                },
                dbreeze_data_folder_name: Some(folder.clone()),
                storage: if memory {
                    StorageMode::Memory
                } else {
                    StorageMode::Disk
                } as i32,
                ..Default::default()
            }));
            let local;
            let delayed;
            let db = if lazy {
                delayed = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
                delayed.engine()?
            } else {
                local = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))?;
                &local
            };
            let names = ["data-a", "data-b", "data-c", "data-d", "data-e"];
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&names)?;
            for i in 0..names.len() {
                {
                    let mut cfg = cfg.write().unwrap();
                    let locations = cfg.alternative_tables_locations.as_mut().unwrap();
                    match i {
                        1 => locations.push(("data-*".into(), Some(alt.clone()))),
                        2 => {
                            *locations = vec![
                                ("other".into(), None),
                                ("data-c".into(), Some(PathBuf::new())),
                                ("data-*".into(), Some(second.clone())),
                            ]
                        }
                        3 => locations[2].1 = Some(alt.clone()),
                        4 => locations.clear(),
                        _ => {}
                    }
                }
                for (j, &name) in names[..=i].iter().enumerate() {
                    tx.insert(name, i as i32, (j + 10 * i) as i32)?;
                }
                tx.commit()?;
                for (j, &name) in names[..=i].iter().enumerate() {
                    let path = db.scheme().get_table_path_from_table_name(name)?.unwrap();
                    let reported = if path == Path::new("MEMORY") {
                        "memory"
                    } else if path.parent() == Some(&std::path::absolute(&alt)?) {
                        "alt"
                    } else if path.parent() == Some(&std::path::absolute(&second)?) {
                        "second"
                    } else {
                        "main"
                    };
                    let file = (10000001 + j).to_string();
                    let physical = if alt.join(&file).is_file() {
                        "alt"
                    } else if second.join(&file).is_file() {
                        "second"
                    } else if folder.join(&file).is_file() {
                        "main"
                    } else {
                        "memory"
                    };
                    let value = tx.select::<i32, i32>(name, i as i32)?.value()?.unwrap();
                    println!(
                        "location-binding {label} {i} {j} {reported} {physical} {} {value}",
                        tx.count(name)?
                    );
                }
            }
        }
    }
    Ok(())
}
fn mixed_routes() -> Result<()> {
    for late in [false, true] {
        let label = u8::from(late);
        let folder = format!("mixed-{label}");
        let server_path = PathBuf::from(format!("mixed-server-{label}"));
        let alt = PathBuf::from(format!("mixed-alt-{label}"));
        let remote = Remote(Arc::new(RemoteTablesHandler::new(&server_path)?));
        let names = ["base", "cached", "local"];
        for phase in 0..2 {
            let settings = Arc::new(RwLock::new(Net8Configuration {
                storage: StorageMode::RemoteInstance as i32,
                dbreeze_data_folder_name: Some(folder.clone().into()),
                ri_communicator: Some(remote.clone()),
                ..Default::default()
            }));
            let engine = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
            if late {
                drop(engine.get_transaction()?);
            }
            settings.write().unwrap().alternative_tables_locations = Some(vec![
                ("cached".into(), Some(PathBuf::new())),
                ("local".into(), Some(alt.clone())),
            ]);
            let mut tx = engine.get_transaction()?;
            let observe = |tx: &dbreeze::Transaction<'_>, op: &str| -> Result<()> {
                for (i, &name) in names.iter().enumerate() {
                    let file = (10000001 + i).to_string();
                    let row = tx.select::<i32, i32>(name, 1)?;
                    let path = engine
                        .scheme()?
                        .get_table_path_from_table_name(name)?
                        .unwrap();
                    let route = if path == Path::new("MEMORY") {
                        "memory"
                    } else if path.parent() == Some(&std::path::absolute(&alt)?) {
                        "alt"
                    } else {
                        "remote"
                    };
                    println!(
                        "mixed-route {label} {phase} {op} {name} {route} {} {} {} {} {}",
                        u8::from(alt.join(&file).is_file()),
                        u8::from(server_path.join(&folder).join(&file).is_file()),
                        tx.count(name)?,
                        u8::from(row.exists()),
                        row.value()?.unwrap_or_default()
                    );
                }
                Ok(())
            };
            if phase == 0 {
                tx.synchronize_tables(&names)?;
                for name in names {
                    tx.insert(name, 1i32, 7i32)?;
                }
                tx.commit()?;
                observe(&tx, "commit")?;
                for name in names {
                    tx.insert(name, 1i32, 9i32)?;
                }
                tx.rollback();
                observe(&tx, "rollback")?;
            } else {
                observe(&tx, "reopen")?;
            }
        }
    }
    Ok(())
}
fn write_guard() -> Result<()> {
    fn show<T>(result: Result<T>) -> String {
        let Err(error) = result else {
            return "ok".to_owned();
        };
        if let Some(ex) = DBreezeException::from_io(&error) {
            let cause = ex.source().map(ToString::to_string).unwrap_or_default();
            format!("DBreezeException|{ex}|{cause}")
        } else {
            FieldError::from_io(&error)
                .unwrap()
                .exception_name()
                .to_owned()
        }
    }
    for lazy in [false, true] {
        for start in [false, true] {
            for notify in [false, true] {
                for reserve in [false, true] {
                    for finish in 0..3 {
                        let config = Arc::new(RwLock::new(Net8Configuration {
                            storage: StorageMode::Memory as i32,
                            notify_ahead_when_write_table_possible_deadlock: start,
                            ..Default::default()
                        }));
                        let local;
                        let delayed;
                        let db = if lazy {
                            delayed = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
                            delayed.engine()?
                        } else {
                            local = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
                            &local
                        };
                        let label = format!(
                            "{}{}{}{}{finish}",
                            u8::from(lazy),
                            u8::from(start),
                            u8::from(notify),
                            u8::from(reserve)
                        );
                        {
                            let mut tx = db.get_transaction()?;
                            if reserve {
                                tx.synchronize_tables(&["first"])?;
                            }
                            tx.insert("first", 1i32, 12i32)?;
                            if finish == 1 {
                                tx.commit()?;
                            }
                            if finish == 2 {
                                tx.rollback_net8()?;
                            }
                            config
                                .write()
                                .unwrap()
                                .notify_ahead_when_write_table_possible_deadlock = notify;
                            println!(
                                "write-guard {label} insert {}",
                                show(tx.insert("next", 1i32, 14i32))
                            );
                            println!("write-guard {label} commit {}", show(tx.commit()));
                            println!("write-guard {label} rollback {}", show(tx.rollback_net8()));
                        }
                        let read = db.get_transaction()?;
                        println!(
                            "write-guard {label} rows {} {}",
                            read.count("first")?,
                            read.count("next")?
                        );
                    }
                }
            }
        }
    }
    Ok(())
}
fn mode_binding() -> Result<()> {
    for lazy in [false, true] {
        for start in 0..if lazy { 3 } else { 2 } {
            let label = format!("{}{start}", u8::from(lazy));
            let folder = PathBuf::from(format!("mode-root-{label}"));
            let server = PathBuf::from(format!("mode-server-{label}"));
            fs::create_dir_all(&folder)?;
            let settings = Arc::new(RwLock::new(Net8Configuration {
                storage: start,
                dbreeze_data_folder_name: Some(folder.clone()),
                ri_communicator: Some(Remote(Arc::new(RemoteTablesHandler::new(&server)?))),
                ..Default::default()
            }));
            let local;
            let delayed;
            let db = if lazy {
                delayed = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
                delayed.engine()?
            } else {
                local = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
                &local
            };
            let mut tx = db.get_transaction()?;
            let names = ["m0", "m1", "m2", "m3"];
            tx.synchronize_tables(&names)?;
            for i in 0..names.len() {
                let mode = (i as i32 + start) % 3;
                {
                    let mut cfg = settings.write().unwrap();
                    cfg.storage = mode;
                    cfg.dbreeze_data_folder_name = Some(format!("moved-{label}-{i}").into());
                }
                for (j, &name) in names[..=i].iter().enumerate() {
                    tx.insert(name, i as i32, (j + 10 * i) as i32)?;
                }
                tx.commit()?;
                for (j, &name) in names[..=i].iter().enumerate() {
                    let path = db.scheme().get_table_path_from_table_name(name)?.unwrap();
                    let original = if start == 0 {
                        std::path::absolute(&folder)?
                    } else {
                        folder.clone()
                    };
                    let reported = if path.parent() == Some(&original) {
                        "original"
                    } else {
                        "changed"
                    };
                    let file = (10000001 + j).to_string();
                    let physical = if folder.join(&file).is_file() {
                        "disk"
                    } else if server.join(&folder).join(&file).is_file() {
                        "remote"
                    } else {
                        "memory"
                    };
                    let value = tx.select::<i32, i32>(name, i as i32)?.value()?.unwrap();
                    println!(
                        "mode-binding {label} {i} {j} {mode} {reported} {physical} {} {value}",
                        tx.count(name)?
                    );
                }
            }
        }
    }
    Ok(())
}
fn remote_shadow() -> Result<()> {
    let folder = Path::new("shadow-client");
    let server = Path::new("shadow-server");
    fs::create_dir_all(folder)?;
    let names = ["10000001", "10000001.rol", "10000001.rhp"];
    for name in names {
        fs::write(folder.join(name), b"keep")?;
    }
    let remote = Remote(Arc::new(RemoteTablesHandler::new(server)?));
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::RemoteInstance as i32,
        dbreeze_data_folder_name: Some(folder.into()),
        ri_communicator: Some(remote),
        ..Default::default()
    }));
    let engine = DBreezeRemoteEngine::new_net8(Some(config))?;
    let report = |label: &str| -> Result<()> {
        let unchanged = names
            .iter()
            .filter(|name| fs::read(folder.join(name)).is_ok_and(|v| v == b"keep"))
            .count();
        println!(
            "shadow {label} {unchanged} {} {}",
            u8::from(server.join(folder).join(names[0]).is_file()),
            u8::from(engine.scheme()?.if_user_table_exists("orders")?)
        );
        Ok(())
    };
    {
        let mut tx = engine.get_transaction()?;
        tx.insert("orders", 1i32, 7i32)?;
        tx.commit()?;
    }
    report("create")?;
    engine.scheme()?.delete_table("orders")?;
    report("delete")?;
    drop(engine);
    println!(
        "shadow close {}",
        u8::from(server.join(folder).join(names[0]).is_file())
    );
    Ok(())
}
fn commit_cycles() -> Result<()> {
    for mode in ["memory", "disk", "mixed", "remote"] {
        let mut cfg = Net8Configuration {
            storage: StorageMode::Memory as i32,
            dbreeze_data_folder_name: Some(format!("cycles-{mode}").into()),
            ..Default::default()
        };
        if matches!(mode, "disk" | "mixed") {
            cfg.storage = StorageMode::Disk as i32;
        }
        if mode == "mixed" {
            cfg.alternative_tables_locations = Some(vec![("right*".into(), Some(PathBuf::new()))]);
        }
        let local;
        let delayed;
        let db = if mode == "remote" {
            cfg.storage = StorageMode::RemoteInstance as i32;
            cfg.dbreeze_data_folder_name = Some("cycles".into());
            cfg.ri_communicator = Some(Remote(Arc::new(RemoteTablesHandler::new("cycle-server")?)));
            delayed = DBreezeRemoteEngine::new_net8(Some(Arc::new(RwLock::new(cfg))))?;
            delayed.engine()?
        } else {
            local = DBreezeEngine::with_config_net8(Some(&cfg))?;
            &local
        };
        for width in [1, 2] {
            for queued in [false, true] {
                for mask in 0..8 {
                    let label = format!("{mode} {width} {} {mask}", u8::from(queued));
                    let id = format!("{width}{}{mask}", u8::from(queued));
                    let (left, right) = (format!("left{id}"), format!("right{id}"));
                    let names = &[left.as_str(), right.as_str()][..width];
                    let state = |t: &dbreeze::Transaction<'_>, phase: &str| -> Result<()> {
                        for &name in names {
                            let read = |key: i32, scope: bool| -> Result<String> {
                                let row = if scope {
                                    t.select_with_read_visibility_scope::<i32, i32>(name, key)?
                                } else {
                                    t.select::<i32, i32>(name, key)?
                                };
                                Ok(row.value()?.map_or_else(|| "-".into(), |v| v.to_string()))
                            };
                            println!(
                                "cycles {label} {phase} {name} {} {} {} {} {}",
                                t.count(name)?,
                                read(1, false)?,
                                read(2, false)?,
                                read(1, true)?,
                                read(2, true)?
                            );
                        }
                        Ok(())
                    };
                    {
                        let mut tx = db.get_transaction()?;
                        if width > 1 {
                            tx.synchronize_tables(names)?;
                        }
                        tx.commit()?;
                        tx.rollback_net8()?;
                        for i in 0..3 {
                            for &name in names {
                                let value = if name.starts_with("left") {
                                    40 + i
                                } else {
                                    70 + i
                                };
                                if queued {
                                    tx.insert_random_key_sorter(name, 1i32, value)?;
                                } else {
                                    tx.insert(name, 1i32, value)?;
                                }
                                if i == 1 {
                                    if queued {
                                        tx.remove_random_key_sorter(name, 2i32)?;
                                    } else {
                                        tx.remove_key(name, 2i32)?;
                                    }
                                } else if queued {
                                    tx.insert_random_key_sorter(name, 2i32, value + 20)?;
                                } else {
                                    tx.insert(name, 2i32, value + 20)?;
                                }
                            }
                            state(&tx, &format!("draft{i}"))?;
                            if (mask & (1 << i)) != 0 {
                                tx.commit()?;
                            } else {
                                tx.rollback_net8()?;
                            }
                            state(&tx, &format!("done{i}"))?;
                            if i == 0 {
                                tx.commit()?;
                            } else {
                                tx.rollback_net8()?;
                            }
                            state(&tx, &format!("empty{i}"))?;
                        }
                        tx.insert(names[0], 1i32, 99i32)?;
                    }
                    let read = db.get_transaction()?;
                    state(&read, "released")?;
                }
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let root = Path::new(".artifacts/test");
    fs::create_dir_all(root)?;
    let dir = root.join(format!(
        "engine-status-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    std::env::set_current_dir(dir)?;
    failed_route()?;
    released_owner()?;
    owner_field(false)?;
    owner_field(true)?;
    resource_fields()?;
    notifications()?;
    text_binding()?;
    remote_shadow()?;
    commit_cycles()?;
    mode_binding()?;
    write_guard()?;
    mixed_routes()?;
    placement_binding()?;
    remote_binding()?;
    dense_binding()?;
    clr_settings()?;
    transaction_calls(false)?;
    transaction_calls(true)?;
    settings()?;
    invalid_paths()?;
    let unopened = DBreezeRemoteEngine::new(Default::default());
    let s = unopened.status();
    drop(unopened);
    status("unopened", &s);
    for name in ["memory", "disk", "string", "lazy-memory", "lazy-disk"] {
        exercise(name)?;
    }
    Ok(())
}
