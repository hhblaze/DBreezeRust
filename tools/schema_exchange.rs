//! Reader and writer for tools/audit-144.ps1. Run only on fresh probe directories.
use dbreeze::{
    Configuration, DBreezeEngine, Result,
    backup::{Backup, restore},
    remote::{Remote, RemoteTablesHandler},
};
use std::{path::Path, sync::Arc};

fn names(folder: &Path, placement: &str, stage: &str) -> Result<()> {
    let mut cfg = Configuration {
        folder: Some(folder.join("db")),
        ..Default::default()
    };
    if placement == "alt" {
        cfg.alternative_locations
            .push(("x*".into(), Some(folder.join("alt"))));
    }
    let db = DBreezeEngine::with_config(cfg)?;
    let literal = "x\u{fffd}";
    let pair = "x\u{10400}";
    let other = "xother";
    let broken = [[120, 0xd801], [120, 0xdc00]];
    if stage == "reject" {
        let s = db.scheme();
        let good = other.encode_utf16().collect::<Vec<_>>();
        for bad in &broken {
            assert!(s.delete_table_net8(Some(bad)).is_err());
            assert!(s.rename_table_net8(Some(&good), Some(bad)).is_err());
            assert!(s.rename_table_net8(Some(bad), Some(&good)).is_err());
        }
        assert!(db.is_operable());
        return Ok(());
    }
    let mut tx = db.get_transaction()?;
    if stage == "seed" {
        tx.synchronize_tables(&["x*"])?;
        for (name, value) in [(literal, 71), (pair, 31), (other, 55)] {
            tx.insert(name, 1, value)?;
        }
        return tx.commit();
    }
    if stage == "edit" {
        tx.insert(literal, 2, 99)?;
        for bad in &broken {
            assert!(db.scheme().if_user_table_exists_net8(Some(bad)).is_err());
        }
        tx.commit()?;
    }
    for (name, key) in [(literal, 1), (pair, 1), (other, 1), (literal, 2)] {
        println!("{}", tx.select::<i32, i32>(name, key)?.value()?.unwrap());
    }
    Ok(())
}

fn transport(folder: &Path, action: &str) -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine, Net8Configuration,
        exceptions::{DBreezeErrorCode, DBreezeException},
        liana_trie::LTrie,
        remote::Communicator,
        storage::{StorageLayer, TrieSettings},
    };
    use std::sync::{
        RwLock, Weak,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };

    if action == "prepare" {
        let home = folder.join("A/db");
        let mut journal = LTrie::new(StorageLayer::new(
            home.join("_DBreezeTranJrnl"),
            TrieSettings::default(),
            Configuration {
                folder: Some(home),
                ..Default::default()
            },
        )?)?;
        journal.add(
            &1u64.to_be_bytes(),
            Some(b"<ArrayOfString><string>a</string><string>b</string></ArrayOfString>"),
            false,
        )?;
        return journal.commit();
    }

    struct Link {
        server: RemoteTablesHandler,
        settings: Weak<RwLock<Net8Configuration>>,
        replacement: Option<Remote>,
        trigger: u8,
        calls: AtomicUsize,
        opens: AtomicUsize,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            self.calls.fetch_add(1, SeqCst);
            let reply = self.server.send(packet)?;
            let first = packet[1] == 14 && self.opens.fetch_add(1, SeqCst) == 0;
            if self.trigger == 14 && packet[1] == 1 && packet.ends_with(b"_DBreezeSchema") {
                // Replace the entire map from another thread during startup.
                // Recovery must keep its validated copy, even for the second file.
                let settings = self.settings.upgrade().unwrap();
                std::thread::spawn(move || {
                    settings
                        .try_write()
                        .expect("settings held during IO")
                        .alternative_tables_locations = Some(vec![("b".into(), Some("".into()))]);
                })
                .join()
                .unwrap();
            }
            if self.trigger == packet[1]
                && (first || (packet[1] == 1 && packet.ends_with(b"_DBreezeSchema")))
            {
                self.settings
                    .upgrade()
                    .unwrap()
                    .try_write()
                    .expect("settings held during IO")
                    .ri_communicator = self.replacement.clone();
            }
            Ok(reply)
        }
    }
    let cfg = Arc::new(RwLock::new(Net8Configuration {
        dbreeze_data_folder_name: Some("db".into()),
        storage: 2,
        ..Default::default()
    }));
    let link = |name: &str, trigger: u8, replacement| -> Result<_> {
        Ok(Arc::new(Link {
            server: RemoteTablesHandler::new(folder.join(name))?,
            settings: Arc::downgrade(&cfg),
            replacement,
            trigger,
            calls: AtomicUsize::new(0),
            opens: AtomicUsize::new(0),
        }))
    };
    let b = link("B", 0, None)?;
    let a = link(
        "A",
        match action {
            "schema" => 1,
            "recover" => 14,
            _ => 0,
        },
        Some(Remote(b.clone())),
    )?;
    let select =
        |target: &Arc<Link>| cfg.write().unwrap().ri_communicator = Some(Remote(target.clone()));
    if matches!(action, "seed" | "read") {
        for (target, initial) in [(&a, 10i32), (&b, 20)] {
            select(target);
            let db = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
            let mut tx = db.get_transaction()?;
            if action == "seed" {
                tx.synchronize_tables(&["a", "b"])?;
                tx.insert("a", 1i32, initial + 1)?;
                tx.insert("b", 1i32, initial + 2)?;
                tx.commit()?;
            }
            println!(
                "{} {}",
                tx.select::<i32, i32>("a", 1)?.value()?.unwrap(),
                tx.select::<i32, i32>("b", 1)?.value()?.unwrap()
            );
        }
        return Ok(());
    }
    select(&b);
    let db = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
    select(&a);
    if action == "commit" {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        tx.insert("a", 1i32, 101i32)?;
        select(&b);
        tx.insert("b", 1i32, 102i32)?;
        tx.commit()?;
    }
    let err = db
        .get_transaction()
        .err()
        .expect("changed channel accepted");
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        DBreezeErrorCode::GetTransaction
    );
    select(&a);
    let read = db.get_transaction()?;
    println!(
        "{} {} {} {}",
        b.calls.load(SeqCst),
        a.opens.load(SeqCst),
        read.select::<i32, i32>("a", 1)?.value()?.unwrap(),
        read.select::<i32, i32>("b", 1)?.value()?.unwrap()
    );
    Ok(())
}

fn rules(root: &Path) -> Result<()> {
    use dbreeze::{Net8Configuration, exceptions::DBreezeException, utils::FieldError};
    use std::{error::Error, io, sync::RwLock};
    fn cause(error: &io::Error) -> &'static str {
        if let Some(field) = FieldError::from_io(error) {
            return field.exception_name();
        }
        let ex = DBreezeException::from_io(error).expect("unexpected location error");
        match ex.source().and_then(|e| e.downcast_ref::<io::Error>()) {
            Some(inner) => cause(inner),
            None => "DBreezeException",
        }
    }
    for mode in [0, 1] {
        for late in [false, true] {
            for (label, mask, path) in [
                ("missing", "", None),
                ("null", "orders*", None),
                ("space", "orders*", Some(" \t")),
                ("empty", "", Some("")),
                ("hash", "orders#", Some("")),
                ("slash", "orders#/", Some("")),
                ("segment", "orders#/id", Some("")),
                ("star", "orders*#", Some("")),
                ("dollar", "orders$#", Some("")),
                ("unrelated", "other", None),
                ("disk", "orders*", Some("disk")),
                ("shadow", "orders#", Some("")),
            ] {
                let key = format!("{mode}{}-{label}", u8::from(late));
                let home = root.join(&key);
                let alt = root.join(format!("{key}-disk"));
                let cfg = Arc::new(RwLock::new(Net8Configuration {
                    dbreeze_data_folder_name: Some(home.clone()),
                    storage: mode,
                    ..Default::default()
                }));
                let set = || {
                    let mut rules = Vec::new();
                    if label == "shadow" {
                        rules.push(("orders*".into(), Some("".into())));
                    }
                    rules.push((
                        mask.into(),
                        path.map(|p| if p == "disk" { alt.clone() } else { p.into() }),
                    ));
                    cfg.write().unwrap().alternative_tables_locations =
                        (label != "missing").then_some(rules);
                };
                if !late {
                    set();
                }
                let result = match DBreezeEngine::with_shared_config_net8(Some(cfg.clone())) {
                    Err(e) if !late && !home.exists() => cause(&e),
                    Err(e) => return Err(e),
                    Ok(db) => {
                        if late {
                            set();
                        }
                        let insert = |value: i32| -> Result<()> {
                            let mut tx = db.get_transaction()?;
                            tx.insert("orders1/id", 1i32, value)?;
                            tx.commit()
                        };
                        if let Err(e) = insert(22) {
                            assert!(
                                !db.scheme().if_user_table_exists("orders1/id")?
                                    && db.is_operable()
                            );
                            cfg.write().unwrap().alternative_tables_locations = Some(vec![]);
                            insert(23)?;
                            assert_eq!(
                                db.scheme().try_get_table_number("orders1/id")?,
                                Some(10000001)
                            );
                            cause(&e)
                        } else {
                            "ok"
                        }
                    }
                };
                println!(
                    "{key} {result} {} {}",
                    u8::from(home.is_dir()),
                    u8::from(alt.is_dir())
                );
            }
        }
    }
    Ok(())
}

fn working_directory(root: &Path, mode: &str, stage: &str) -> Result<()> {
    use dbreeze::{DBreezeRemoteEngine, Net8Configuration};
    use std::{env, sync::RwLock};
    let home = root.join("first");
    env::set_current_dir(&home)?;
    let mut cfg = Net8Configuration {
        dbreeze_data_folder_name: Some("base".into()),
        alternative_tables_locations: Some(vec![
            ("ram".into(), Some("".into())),
            ("local".into(), Some("alt".into())),
        ]),
        ..Default::default()
    };
    match mode {
        "remote" => {
            cfg.storage = 2;
            cfg.ri_communicator = Some(Remote(Arc::new(RemoteTablesHandler::new(
                root.join("server"),
            )?)));
        }
        "memory" => {
            cfg.storage = 1;
            cfg.backup = Backup::new(root.join("archive"))?;
        }
        "disk" => {}
        _ => panic!("invalid storage"),
    }
    let cfg = Arc::new(RwLock::new(cfg));
    let (lazy, local);
    let db = if mode == "remote" {
        lazy = DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?;
        lazy.engine()?
    } else {
        local = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))?;
        &local
    };
    let scheme = db.scheme();
    env::set_current_dir(root.join("second"))?;
    let rule = |name: &str, path: &str| {
        let mut cfg = cfg.write().unwrap();
        let locations = cfg.alternative_tables_locations.as_mut().unwrap();
        locations.retain(|(n, _)| n != name);
        locations.push((name.into(), Some(path.into())));
    };
    rule("late", "later");
    let names = ["заказы-甲", "local", "late", "ram"];
    let mut tx = db.get_transaction()?;
    if stage == "write" {
        tx.synchronize_tables(&names)?;
        for (i, name) in names.iter().enumerate() {
            tx.insert(name, 1i32, 21 + i as i32)?;
        }
        tx.commit()?;
    }
    for name in names {
        let value = tx.select::<i32, i32>(name, 1)?.value()?.unwrap_or(0);
        let number = scheme.try_get_table_number(name)?.unwrap();
        rule(name, "wrong");
        let path = scheme.get_table_path_from_table_name(name)?.unwrap();
        let physical = scheme.get_physical_table_path(name)?;
        if name == "ram" || (name == names[0] && mode == "memory") {
            assert!(physical.is_none());
        } else {
            assert_eq!(physical.as_ref(), Some(&path));
        }
        let show = if path.is_absolute() {
            Path::new("abs").join(path.strip_prefix(&home).unwrap())
        } else {
            path
        };
        println!(
            "{name} {number} {} {value}",
            show.to_str().unwrap().replace('\\', "/")
        );
    }
    assert!(scheme.try_get_table_number("absent")?.is_none());
    assert!(scheme.get_table_path_from_table_name("absent")?.is_none());
    Ok(())
}

fn write(folder: &Path) -> Result<()> {
    let backup = Backup::new(folder.join("archive"))?;
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some("db".into()),
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
            folder.join("server"),
        )?))),
        backup: Some(backup.clone()),
        ..Default::default()
    })?;
    for (name, value) in [("source", 101), ("target", 202), ("trash", 303)] {
        let mut tx = db.get_transaction()?;
        tx.insert(name, 1, value)?;
        tx.commit()?;
    }
    db.scheme().rename_table("source", "target")?;
    db.scheme().delete_table("trash")?;
    drop(db);
    backup.dispose()
}

fn verify(folder: &Path) -> Result<()> {
    let db = DBreezeEngine::open(folder)?;
    assert!(!db.scheme().if_user_table_exists("source")?);
    assert!(!db.scheme().if_user_table_exists("trash")?);
    assert!(db.scheme().if_user_table_exists("target")?);
    let tx = db.get_transaction()?;
    assert_eq!(tx.count("target")?, 1);
    assert_eq!(tx.select::<i32, i32>("target", 1)?.value()?, Some(101));
    Ok(())
}

fn create(folder: &Path, stage: &str) -> Result<()> {
    let db = DBreezeEngine::open(folder)?;
    let name = "orders";
    match stage {
        "reject" => {
            assert!(db.get_transaction()?.insert(name, 1, 93).is_err());
            assert!(!db.scheme().if_user_table_exists(name)?);
        }
        "retry" => {
            assert!(!db.scheme().if_user_table_exists(name)?);
            let mut tx = db.get_transaction()?;
            tx.insert(name, 1, 93)?;
            tx.commit()?;
        }
        "read" => {
            assert_eq!(
                db.scheme().get_physical_table_path(name)?,
                Some(folder.join("10000002"))
            );
            assert_eq!(
                db.get_transaction()?.select::<i32, i32>(name, 1)?.value()?,
                Some(93)
            );
        }
        _ => panic!("unknown creation stage"),
    }
    Ok(())
}

fn bound_routes(folder: &Path, alt: bool, action: &str) -> Result<()> {
    use dbreeze::Net8Configuration;
    use std::{path::PathBuf, sync::RwLock};
    let main = folder.join("db");
    let other = folder.join("other");
    let alternate = folder.join("alt");
    let rules = if alt {
        vec![("b".into(), Some(alternate.clone()))]
    } else {
        vec![]
    };
    let cfg = Arc::new(RwLock::new(Net8Configuration {
        dbreeze_data_folder_name: Some(main.clone()),
        alternative_tables_locations: Some(rules.clone()),
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(cfg.clone()))?;
    fn put(db: &DBreezeEngine, name: &str, value: i32) -> Result<()> {
        let mut tx = db.get_transaction()?;
        tx.insert(name, 1, value)?;
        tx.commit()
    }
    let read = |name: &str| -> Result<i32> {
        Ok(db
            .get_transaction()?
            .select::<i32, i32>(name, 1)?
            .value()?
            .unwrap_or_default())
    };
    if action == "write" {
        put(&db, "a", 11)?;
        put(&db, "b", 12)?;
        put(&db, "later", 13)?;
        {
            let neighbor = DBreezeEngine::open(&other)?;
            put(&neighbor, "a", 51)?;
            put(&neighbor, "b", 52)?;
        }
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        tx.insert("a", 1, 111)?;
        tx.insert("b", 1, 112)?;
        tx.commit()?;
        panic!("missed durable group");
    }
    assert_eq!(read("a")?, 111);
    if let Some(op) = action.strip_prefix("check-") {
        assert_eq!(
            read("b")?,
            match op {
                "delete" => 0,
                "edit" => 92,
                _ => 112,
            }
        );
        assert_eq!(read("later")?, 13);
        return Ok(());
    }
    let schema = db.scheme();
    let expected = if alt { &alternate } else { &main }.join("10000002");
    let locations = vec![
        ("b".into(), Some(other.clone())),
        ("elsewhere".into(), Some(other)),
        ("later".into(), Some(PathBuf::new())),
    ];
    cfg.write().unwrap().alternative_tables_locations = Some(locations);
    assert_eq!(
        schema.get_physical_table_path("b")?.as_ref(),
        Some(&expected)
    );
    assert_eq!(
        schema.get_table_path_from_table_name("later")?,
        Some("MEMORY".into())
    );
    if action == "delete" {
        schema.delete_table("b")?;
        assert!(!expected.exists() && !schema.if_user_table_exists("b")?);
        cfg.write().unwrap().alternative_tables_locations =
            Some(vec![("b".into(), Some(PathBuf::new()))]);
        put(&db, "b", 72)?;
        assert_eq!(read("b")?, 72);
        assert_eq!(
            schema.get_table_path_from_table_name("b")?,
            Some("MEMORY".into())
        );
        return Ok(());
    }
    assert_eq!(read("b")?, 112);
    if action == "read" {
        return Ok(());
    }
    put(&db, "b", 92)?;
    assert!(schema.rename_table("b", "elsewhere").is_err());
    if alt {
        cfg.write()
            .unwrap()
            .alternative_tables_locations
            .as_mut()
            .unwrap()
            .push(("renamed".into(), Some(alternate)));
    }
    schema.rename_table("b", "renamed")?;
    assert_eq!(read("renamed")?, 92);
    assert_eq!(schema.get_physical_table_path("renamed")?, Some(expected));
    cfg.write().unwrap().alternative_tables_locations = Some(rules);
    schema.rename_table("renamed", "b")
}

fn routes(folder: &Path, remote: bool, action: &str) -> Result<()> {
    let actual = folder.join("зал-ß-ı-µ-ſ-簡-ƛ-ᾀ");
    let other = folder.join("other");
    let mut routes = vec![("cache".into(), None)];
    match action {
        "reject-other" => routes.push(("b".into(), Some(other))),
        "reject-memory" => routes.push(("b".into(), None)),
        "reject-default" => (),
        _ => routes.push(("b".into(), Some(actual))),
    }
    if action == "reject-cache" {
        routes.remove(0);
    }
    let config = Configuration {
        folder: Some(if remote {
            "db".into()
        } else {
            folder.join("db")
        }),
        remote: if remote {
            Some(Remote(Arc::new(RemoteTablesHandler::new(
                folder.join("server"),
            )?)))
        } else {
            None
        },
        alternative_locations: routes,
        ..Default::default()
    };
    let opened = DBreezeEngine::with_config(config);
    if action.starts_with("reject-") {
        let err = opened.err().expect("accepted changed route");
        assert!(err.to_string().contains("committed participant"), "{err}");
        return Ok(());
    }
    let db = opened?;
    let mut tx = db.get_transaction()?;
    if action == "write" {
        tx.synchronize_tables(&["a", "b", "cache"])?;
        tx.insert("a", 1, 7)?;
        tx.insert("b", 1, 9)?;
        tx.insert("cache", 1, 11)?;
        tx.commit()?;
        panic!("journal crash point missed");
    }
    assert_eq!(action, "read");
    assert_eq!(tx.select::<i32, i32>("a", 1)?.value()?, Some(7));
    assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(9));
    assert_eq!(tx.count("cache")?, 0);
    Ok(())
}

fn transfer(folder: &Path, action: &str) -> Result<()> {
    let clean_writer = matches!(action, "clean-file" | "clean-table");
    let action = action.strip_prefix("clean-").unwrap_or(action);
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(folder.join("db")),
        backup: matches!(action, "seed" | "file" | "table" | "collision")
            .then(|| Backup::new(folder.join("archive")))
            .transpose()?,
        ..Default::default()
    })?;
    let mut tx = db.get_transaction()?;
    if action.starts_with("log-") {
        if action == "log-read" {
            println!(
                "{} {}",
                tx.select::<_, String>("RestoreLog", "orders")?
                    .value()?
                    .unwrap(),
                tx.select::<i32, i32>("orders", 1)?.value()?.unwrap()
            );
            return Ok(());
        }
        tx.synchronize_tables(&["RestoreLog", "orders", "stage"])?;
        tx.insert("RestoreLog", "orders", "Started")?;
        tx.commit()?;
        if action == "log-start" {
            return Ok(());
        }
        tx.restore_table_from_the_other_file("orders", dbreeze::TableSource::Table("stage"))?;
        tx.insert("RestoreLog", "orders", "Done")?;
        if action == "log-done" {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        return Ok(());
    }
    if action == "read" {
        println!("{}", tx.select::<i32, i32>("orders", 1)?.value()?.unwrap());
        return Ok(());
    }
    if action == "read-pair" {
        let state = |name| -> Result<String> {
            let first = tx.select::<i32, i32>(name, 1)?.value()?.unwrap_or(-1);
            let second = tx.select::<i32, Vec<u8>>(name, 2)?.value()?;
            Ok(format!("{first} {}", second.as_ref().map_or(0, Vec::len)))
        };
        println!("{} {}", state("orders")?, state("stage")?);
        return Ok(());
    }
    tx.synchronize_tables(&["orders", "stage"])?;
    match action {
        "reuse" => {
            tx.insert("stage", 1, 93)?;
            tx.commit()?;
        }
        "seed" => {
            tx.insert("orders", 1, 41)?;
            tx.insert("stage", 1, 71)?;
            tx.insert("stage", 2, vec![0u8; 150000])?;
            tx.commit()?;
            println!(
                "{} {}",
                db.scheme().try_get_table_number("orders")?.unwrap(),
                db.scheme().try_get_table_number("stage")?.unwrap()
            );
        }
        "edit" => {
            assert_eq!(tx.select::<i32, i32>("orders", 1)?.value()?, Some(71));
            assert_eq!(
                tx.select::<i32, Vec<u8>>("orders", 2)?
                    .value()?
                    .unwrap()
                    .len(),
                150000
            );
            tx.insert("orders", 1, 92)?;
            tx.commit()?;
        }
        _ => {
            let external = folder.join("external");
            let source = if action == "table" {
                dbreeze::TableSource::Table("stage")
            } else {
                dbreeze::TableSource::File(&external)
            };
            if action == "collision" {
                tx.count("orders")?;
                let e = tx
                    .restore_table_from_the_other_file("orders", source)
                    .unwrap_err();
                use dbreeze::utils::FieldError;
                assert_eq!(FieldError::from_io(&e), Some(FieldError::Argument));
                assert_eq!(tx.select::<i32, i32>("orders", 1)?.value()?, Some(41));
                return Ok(());
            }
            if clean_writer {
                assert!(!tx.remove_key("orders", 987654)?);
            }
            tx.restore_table_from_the_other_file("orders", source)?;
            assert_eq!(tx.count("orders")?, 2);
            assert_eq!(tx.select::<i32, i32>("orders", 1)?.value()?, Some(71));
        }
    }
    Ok(())
}

fn fixed_backup(root: &Path) -> Result<()> {
    use dbreeze::backup::BackupRestorer;
    use std::{env::set_current_dir, fs};
    let first = root.join("first");
    let second = root.join("second");
    fs::create_dir_all(&first)?;
    fs::create_dir_all(second.join("archive"))?;
    fs::create_dir_all(second.join("dest"))?;
    set_current_dir(&first)?;
    let backup = Backup::new("archive")?;
    set_current_dir(&second)?;
    {
        let db = DBreezeEngine::with_config(Configuration {
            folder: Some(root.join("source")),
            backup: Some(backup.clone()),
            ..Default::default()
        })?;
        {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["orders", "obsolete"])?;
            tx.insert("orders", 1, 71)?;
            tx.insert("obsolete", 1, 41)?;
            tx.commit()?;
        }
        backup.dispose()?;
        backup.set_incremental_backup_file_interval_min(5)?;
        db.scheme().delete_table("obsolete")?;
    }
    backup.dispose()?;
    assert_eq!(backup.backup_folder_name()?, Path::new("archive"));
    assert!(fs::read_dir(second.join("archive"))?.next().is_none());
    set_current_dir(&first)?;
    let restorer = BackupRestorer::new("archive", "dest");
    let mut switched = false;
    restorer.restore_with_progress(|p| {
        if !switched && !p.finished {
            switched = true;
            set_current_dir(&second).unwrap();
            assert!(restorer.start_restoration().is_err());
        }
    })?;
    assert!(switched);
    let db = DBreezeEngine::open(first.join("dest"))?;
    assert_eq!(
        db.get_transaction()?
            .select::<i32, i32>("orders", 1)?
            .value()?,
        Some(71)
    );
    assert!(!db.scheme().if_user_table_exists("obsolete")?);
    assert!(!first.join("dest/10000002").exists());
    backup.set_backup_folder_name("archive")?;
    drop(DBreezeEngine::with_config(Configuration {
        folder: Some(root.join("fresh")),
        backup: Some(backup.clone()),
        ..Default::default()
    })?);
    backup.dispose()?;
    assert!(fs::read_dir(second.join("archive"))?.next().is_some());
    Ok(())
}

fn closed(root: &Path, action: &str, source: &Path) -> Result<()> {
    use dbreeze::VerifiedDiskPlacement;
    let op = action.strip_prefix("ibp-").unwrap_or(action);
    let alt = root.join("зал-ƛ-ᾀ");
    let rules = |base: &Path| {
        vec![
            ("cold".to_owned(), Some(base.join("зал-ƛ-ᾀ"))),
            ("cache".to_owned(), None),
        ]
    };
    let mut list = rules(root);
    if op.starts_with("flat-") {
        list[0].1 = Some(root.join("db"));
    }
    let op = op.strip_prefix("flat-").unwrap_or(op);
    match op {
        "to-memory" => list[0].1 = None,
        "to-disk" => list[1].1 = Some(root.join("db")),
        "shared" => list[0].1 = Some(source.join("зал-ƛ-ᾀ")),
        _ => {}
    }
    let old = VerifiedDiskPlacement::new(source.join("db"), rules(source))?;
    let next = VerifiedDiskPlacement::new(root.join("db"), list)?;
    let backup = action
        .starts_with("ibp-")
        .then(|| Backup::new(root.join("archive")))
        .transpose()?;
    let mut cfg = next.configuration();
    cfg.backup = backup.clone();
    match op {
        "create" => next.create_registered()?,
        "register" => next.register(backup.as_ref())?,
        "unregister" => next.unregister(backup.as_ref())?,
        "replace" | "to-memory" | "to-disk" => next.replace_registration(&old, backup.as_ref())?,
        "copy" | "shared" => next.register_copy_of(&old, backup.as_ref())?,
        "capture" => {
            for byte in next.capture_closed_file_set()? {
                print!("{byte:02X}");
            }
            println!();
            return Ok(());
        }
        "move" => next.register_moved_file_set(
            &old,
            &std::fs::read(root.join("snapshot"))?,
            backup.as_ref(),
        )?,
        "wrong" => {
            cfg.alternative_locations.reverse();
            next.open(cfg)?;
        }
        "seed" | "legacy" | "read" | "edit" => {
            if op == "seed" {
                std::fs::create_dir_all(alt)?;
            }
            let db = if op == "seed" || op == "legacy" {
                next.open(cfg)?
            } else {
                next.open_registered(cfg)?
            };
            let mut tx = db.get_transaction()?;
            if op == "seed" {
                tx.synchronize_tables(&["orders", "cold", "cache", "заказ𐐀"])?;
                tx.insert("orders", 1, 71)?;
                tx.insert("cold", 1, 91)?;
                tx.insert("cache", 1, 66)?;
                tx.insert("заказ𐐀", 1, vec![0u8; 150000])?;
                tx.commit()?;
            } else if op == "edit" {
                tx.insert("orders", 1, 92)?;
                tx.commit()?;
            } else {
                assert!(!tx.select::<i32, i32>("cache", 1)?.exists());
                println!(
                    "{} {} {}",
                    tx.select::<i32, i32>("orders", 1)?.value()?.unwrap(),
                    tx.select::<i32, i32>("cold", 1)?.value()?.unwrap(),
                    tx.select::<i32, Vec<u8>>("заказ𐐀", 1)?
                        .value()?
                        .unwrap()
                        .len()
                );
                return Ok(());
            }
        }
        _ => panic!("unknown closed action"),
    }
    println!("ok");
    Ok(())
}

fn pinned(folder: &Path, config: Configuration, action: &str) -> Result<()> {
    use std::fs;
    fn capture(db: &DBreezeEngine, version: u8) -> Result<()> {
        for b in db.capture_windows_file_set(version)? {
            print!("{b:02X}");
        }
        println!();
        Ok(())
    }
    fn read(db: &DBreezeEngine, name: &str) -> Result<i32> {
        Ok(db
            .get_transaction()?
            .select::<i32, i32>(name, 1)?
            .value()?
            .unwrap())
    }
    fn put(db: &DBreezeEngine, name: &str, value: i32, recreate: bool) -> Result<()> {
        let mut tx = db.get_transaction()?;
        if recreate {
            tx.remove_all_keys_with_recreation(name)?;
        }
        tx.insert(name, 1, value)?;
        tx.commit()
    }
    if action == "pin-capture" {
        let db = DBreezeEngine::open_registered(config)?;
        for version in 1..=4 {
            capture(&db, version)?;
        }
        return Ok(());
    }
    let ids = fs::read(folder.join("approved"))?;
    let opened = DBreezeEngine::open_pinned(config, &ids);
    if action == "pin-reject" {
        let e = opened.err().expect("changed files accepted");
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData, "{e}");
        println!("rejected");
        return Ok(());
    }
    let db = opened?;
    let version = ids[0];
    match action {
        "pin-read" => {
            println!("{} {}", read(&db, "orders")?, read(&db, "cold")?);
            return Ok(());
        }
        "pin-recreate" => put(&db, "orders", 83, true)?,
        "pin-add" => put(&db, "заказ𐐀", 73, false)?,
        "pin-restore" => {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["orders", "cold"])?;
            tx.restore_table_from_the_other_file_net8(Some("orders"), Some("cold"), true)?;
            tx.commit()?;
            assert_eq!(
                db.capture_windows_file_set(1).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
            tx.insert("cold", 1, 94)?;
            tx.commit()?;
        }
        _ if action.starts_with("pin-late-") || action.starts_with("pin-new-") => {
            let create = action.starts_with("pin-new-");
            let name = if create { "новая𐐀" } else { "orders" };
            let schema = db.scheme();
            if create {
                put(&db, "draft", 72, false)?;
                schema.rename_table("draft", name)?;
            }
            let ext = ["", "rol", "rhp"][(action.as_bytes().last().unwrap() - b'0') as usize];
            let file = schema
                .get_physical_table_path(name)?
                .unwrap()
                .with_extension(ext);
            let saved = folder.join("saved");
            fs::rename(&file, &saved)?;
            fs::copy(&saved, &file)?;
            assert!(read(&db, name).is_err());
            assert!(put(&db, name, 95, false).is_err());
            assert!(schema.delete_table(name).is_err());
            assert!(schema.rename_table(name, "moved").is_err());
            assert!(db.capture_windows_file_set(1).is_err());
            assert!(db.capture_windows_file_set(version).is_err());
            assert_eq!(fs::read(&file)?, fs::read(&saved)?);
            fs::rename(&saved, &file)?;
            assert_eq!(read(&db, name)?, 72);
            if create {
                schema.delete_table(name)?;
            }
            println!("6 rejected, restored");
            return Ok(());
        }
        _ => panic!("unknown pin action"),
    }
    capture(&db, version)
}

fn placement(folder: &Path, action: &str) -> Result<()> {
    let remote = action == "reject-remote";
    let mut config = Configuration {
        folder: Some(if remote {
            "db".into()
        } else {
            folder.join("db")
        }),
        alternative_locations: vec![
            ("cold".into(), Some(folder.join("зал-ƛ-ᾀ"))),
            ("cache".into(), None),
        ],
        ..Default::default()
    };
    if action.starts_with("pin-") {
        return pinned(folder, config, action);
    }
    if action.starts_with("rename-") {
        let db = if action.ends_with("-strict") {
            DBreezeEngine::open_registered(config)?
        } else {
            DBreezeEngine::with_config(config)?
        };
        let schema = db.scheme();
        if action.starts_with("rename-read") {
            assert!(!schema.if_user_table_exists("incoming")?);
            let tx = db.get_transaction()?;
            println!("{}", tx.select::<i32, i32>("live", 1)?.value()?.unwrap());
        } else {
            let src = schema.try_get_table_number("incoming")?.unwrap();
            let dst = schema.try_get_table_number("live")?.unwrap();
            if schema.rename_table("incoming", "live").is_err() {
                assert_eq!(schema.try_get_table_number("incoming")?, Some(src));
                assert_eq!(schema.try_get_table_number("live")?, Some(dst));
                println!("rejected");
            } else {
                assert!(!schema.if_user_table_exists("incoming")?);
                assert_eq!(schema.try_get_table_number("live")?, Some(src));
                println!("ok");
            }
        }
        return Ok(());
    }
    if action.starts_with("donor-") {
        let db = DBreezeEngine::open_registered(config)?;
        let path = db.scheme().get_physical_table_path("cold")?.unwrap();
        let mut tx = db.get_transaction()?;
        if action == "donor-read" {
            println!(
                "{} {} {} {}",
                tx.count("orders")?,
                tx.select::<i32, i32>("orders", 1)?.value()?.unwrap(),
                tx.select::<i32, i32>("orders", 2)?.value()?.unwrap(),
                tx.select::<i32, i32>("log", 1)?.value()?.unwrap()
            );
            return Ok(());
        }
        tx.synchronize_tables(&["orders", "cold", "log"])?;
        tx.insert("log", 1, 35)?;
        tx.restore_table_from_the_other_file_net8(Some("orders"), Some("cold"), true)?;
        assert_eq!(tx.count("cold")?, 0);
        assert!(!tx.select::<i32, i32>("cold", 1)?.exists());
        assert!(tx.select_forward::<i32, i32>("cold")?.next().is_none());
        assert!(!path.exists());
        assert_eq!(tx.select::<i32, i32>("orders", 1)?.value()?, Some(91));
        assert_eq!(
            tx.restore_table_from_the_other_file_net8(Some("orders"), Some("cold"), true)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::NotFound
        );
        tx.insert("orders", 2, 92)?;
        tx.commit()?;
        if action == "donor-reuse" {
            tx.insert("cold", 1, 98)?;
            tx.commit()?;
        }
        println!("{}", path.file_name().unwrap().to_string_lossy());
        return Ok(());
    }
    if let Some(name) = action.strip_prefix("strict-") {
        let report = |phase: &str, error: std::io::Error| {
            let kind = match error.kind() {
                std::io::ErrorKind::NotFound => "missing",
                std::io::ErrorKind::InvalidData => "invalid",
                _ => panic!("{phase}: {error}"),
            };
            println!("{phase} {kind}");
        };
        match DBreezeEngine::open_registered(config) {
            Err(error) => report("open", error),
            Ok(db) => {
                let tx = db.get_transaction()?;
                match tx.select::<i32, i32>(name, 1) {
                    Ok(row) if row.exists() => println!("{}", row.value()?.unwrap()),
                    Ok(_) => println!("absent"),
                    Err(error) => report("table", error),
                }
            }
        }
        return Ok(());
    }
    if matches!(action, "decide" | "decide-queue") {
        use dbreeze::{
            liana_trie::LTrie,
            storage::{StorageLayer, TrieSettings},
        };
        let journal = config.database_folder().join("_DBreezeTranJrnl");
        let mut table = LTrie::new(StorageLayer::new(journal, TrieSettings::default(), config)?)?;
        let flag = if action == "decide-queue" {
            " dbreezeTextQueue=\"1\""
        } else {
            ""
        };
        let xml = format!("<ArrayOfString{flag}><string>orders</string></ArrayOfString>");
        table.add(&1u64.to_be_bytes(), Some(xml.as_bytes()), false)?;
        return table.commit();
    }
    match action {
        "reject-default" => config.alternative_locations.clear(),
        "reject-order" => config.alternative_locations.reverse(),
        "reject-memory" => config.alternative_locations[0].1 = None,
        "reject-remote" => {
            config.remote = Some(Remote(Arc::new(RemoteTablesHandler::new(folder)?)))
        }
        _ => {}
    }
    let open = if action == "shared" {
        let binding = Arc::new(std::sync::RwLock::new(dbreeze::Net8Configuration {
            dbreeze_data_folder_name: config.folder,
            alternative_tables_locations: Some(vec![
                ("cold".into(), Some(folder.join("зал-ƛ-ᾀ"))),
                ("cache".into(), Some(Default::default())),
            ]),
            ..Default::default()
        }));
        let db = DBreezeEngine::with_shared_config_net8(Some(binding.clone()))?;
        let mut settings = binding.write().unwrap();
        settings.alternative_tables_locations =
            Some(vec![("cold".into(), Some(Default::default()))]);
        settings.storage = 1;
        drop(settings);
        Ok(db)
    } else if matches!(action, "change" | "read" | "reject-undo") {
        DBreezeEngine::open_registered(config)
    } else {
        DBreezeEngine::with_config(config)
    };
    let db = match open {
        Err(e) if action.starts_with("reject-") && action != "reject-undo" => {
            assert!(e.to_string().contains("registered"), "{e}");
            println!("rejected");
            return Ok(());
        }
        result => result?,
    };
    let mut tx = db.get_transaction()?;
    if action == "reject-undo" {
        let error = tx
            .select::<i32, i32>("orders", 1)
            .err()
            .expect("invalid undo accepted");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        println!("rejected");
        return Ok(());
    }
    assert!(!action.starts_with("reject-"));
    let value = tx.select::<i32, i32>("orders", 1)?.value()?.unwrap();
    assert_eq!(tx.select::<i32, i32>("cold", 1)?.value()?, Some(91));
    assert!(!tx.select::<i32, i32>("cache", 1)?.exists());
    if action == "change" {
        tx.synchronize_tables(&["orders", "extra"])?;
        tx.insert("orders", 1, 73)?;
        tx.insert("extra", 1, 45)?;
        tx.commit()?;
    }
    println!("{value}");
    Ok(())
}

// Dedicated process. Changing the working directory in a shared test runner
// would invalidate unrelated path checks and could touch real table files.
#[cfg(windows)]
fn memory_files(root: &Path) -> Result<()> {
    use dbreeze::StorageMode;
    use std::{env, fs, os::windows::fs::OpenOptionsExt};

    fs::create_dir(root)?;
    for mode in ["relative", "named", "mask"] {
        let home = root.join(mode);
        fs::create_dir(&home)?;
        env::set_current_dir(&home)?;
        let folder = if mode == "relative" {
            None
        } else {
            Some(home.join("base"))
        };
        let path = folder.as_ref().unwrap_or(&home);
        if folder.is_some() {
            fs::create_dir(path)?;
        }
        let mut cfg = Configuration {
            folder: folder.clone(),
            ..Default::default()
        };
        if mode == "mask" {
            cfg.alternative_locations.push(("orders".into(), None));
        } else {
            cfg.set_storage(StorageMode::Memory)?;
        }
        let files = ["10000001", "10000001.rol", "10000001.rhp"].map(|name| path.join(name));
        for file in &files {
            fs::write(file, b"unrelated")?;
        }
        let locks = files
            .iter()
            .map(|file| fs::OpenOptions::new().read(true).share_mode(0).open(file))
            .collect::<Result<Vec<_>>>()?;
        let db = DBreezeEngine::with_config(cfg)?;
        {
            let mut tx = db.get_transaction()?;
            tx.insert("orders", 1, 11)?;
            tx.commit()?;
            assert_eq!(tx.select::<_, i32>("orders", 1)?.value()?, Some(11));
        }
        let scheme = db.scheme();
        let display = match mode {
            "mask" => "MEMORY".into(),
            "relative" => "10000001".into(),
            _ => files[0].clone(),
        };
        assert_eq!(
            scheme.get_table_path_from_table_name("orders")?,
            Some(display)
        );
        assert!(scheme.get_physical_table_path("orders")?.is_none());
        scheme.delete_table("orders")?;
        scheme.delete_table("orders")?;
        assert!(!scheme.if_user_table_exists("orders")?);
        drop(db);
        drop(locks);
        for file in files {
            assert_eq!(fs::read(file)?, b"unrelated");
        }
    }
    Ok(())
}

fn table_opening(folder: &Path, operation: &str) -> Result<()> {
    fn number(db: &DBreezeEngine) -> Result<String> {
        let path = db
            .scheme()
            .get_table_path_from_table_name("items")?
            .expect("missing registration");
        Ok(path.file_name().unwrap().to_str().unwrap().to_string())
    }
    if operation == "seed-empty" {
        let db = DBreezeEngine::open(folder)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["items", "donor"])?;
        tx.insert("items", 7, 71)?;
        tx.insert("donor", 9, 99)?;
        tx.commit()?;
        assert!(tx.remove_key("donor", 9)?);
        tx.commit()?;
        let donor = db
            .scheme()
            .get_table_path_from_table_name("donor")?
            .unwrap();
        println!(
            "{} {}",
            number(&db)?,
            donor.file_name().unwrap().to_str().unwrap()
        );
        return Ok(());
    }
    if operation == "seed" {
        let db = DBreezeEngine::open(folder)?;
        let mut tx = db.get_transaction()?;
        tx.insert("items", 7, 71)?;
        tx.commit()?;
        println!("{}", number(&db)?);
        return Ok(());
    }
    let mut cases = std::fs::read_dir(folder)?.collect::<Result<Vec<_>>>()?;
    cases.sort_by_key(|e| e.file_name());
    for dir in cases {
        if !dir.file_type()?.is_dir() {
            continue;
        }
        let db = DBreezeEngine::open(dir.path())?;
        let mut tx = db.get_transaction()?;
        let name = dir.file_name();
        let name = name.to_str().unwrap();
        let id = number(&db)?;
        if operation == "replace" {
            tx.synchronize_tables(&["items", "donor"])?;
            let result =
                tx.restore_table_from_the_other_file_net8(Some("items"), Some("donor"), true);
            tx.rollback();
            match result {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    assert_eq!(db.scheme().if_user_table_exists("donor")?, name != "absent");
                    print!("missing ");
                }
                Ok(()) => {
                    assert_eq!(tx.count("items")?, 0);
                    assert!(!tx.select::<_, i32>("items", 7)?.exists());
                    tx.insert("items", 8, 82)?;
                    tx.commit()?;
                    print!("replaced ");
                }
                Err(e) => return Err(e),
            }
        }
        if operation == "append" {
            tx.insert("items", 8, 82)?;
            tx.commit()?;
        }
        let count = match tx.count("items") {
            Ok(n) => n,
            Err(e) if operation == "open" && e.kind() == std::io::ErrorKind::InvalidData => {
                println!("{name} {id} rejected");
                continue;
            }
            Err(e) => return Err(e),
        };
        let read = |key: i32| -> Result<String> {
            Ok(tx
                .select::<_, i32>("items", key)?
                .value()?
                .map_or_else(|| "-".into(), |v| v.to_string()))
        };
        println!("{name} {id} {count} {} {}", read(7)?, read(8)?);
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let folder = Path::new(&args[2]);
    match args[1].as_str() {
        #[cfg(windows)]
        "memory-files" => memory_files(folder),
        "table-opening" => table_opening(folder, &args[3]),
        "backup-actions" => fixed_backup(folder),
        "closed" => {
            if let Err(e) = closed(folder, &args[3], Path::new(&args[4])) {
                if std::env::var_os("DBREEZE_PROBE_ERRORS").is_some() {
                    eprintln!("{e}");
                }
                println!("rejected");
            }
            Ok(())
        }
        "transport" => transport(folder, &args[3]),
        "transfer" => transfer(folder, &args[3]),
        "working-directory" => working_directory(folder, &args[3], &args[4]),
        "location-rules" => rules(folder),
        "schema-backup" => write(folder),
        "schema-verify" => verify(folder),
        "schema-create" => create(folder, &args[3]),
        "schema-utf16" => names(folder, &args[3], &args[4]),
        "placement" => placement(folder, &args[3]),
        "journal-routes" => routes(folder, args[3] == "remote", &args[4]),
        "bound-routes" => bound_routes(folder, args[3] == "alt", &args[4]),
        "restore" => restore(Path::new(&args[3]), folder),
        _ => panic!("unknown schema operation"),
    }
}
