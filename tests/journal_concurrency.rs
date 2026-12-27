use dbreeze::{
    Configuration, DBreezeEngine, Net8TransactionsJournal as Standalone, Result,
    TransactionsJournal,
    liana_trie::{LTrie, Transactable},
    storage::{StorageLayer, TrieSettings},
};
use std::{
    io::Error,
    path::PathBuf,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

fn path() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "journal-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}
fn journal_table(dir: &std::path::Path) -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        dir.join("_DBreezeTranJrnl"),
        TrieSettings::default(),
        Configuration {
            folder: Some(dir.to_owned()),
            ..Default::default()
        },
    )?)
}

struct Participant<F> {
    name: String,
    finish: F,
}
impl<F: FnMut() -> Result<()>> Transactable for Participant<F> {
    fn table_name(&self) -> &str {
        &self.name
    }
    fn set_table_name(&mut self, name: String) {
        self.name = name;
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
    fn itr_commit_finished(&mut self) -> Result<()> {
        (self.finish)()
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
}

fn handler<'a>(
    name: &str,
    f: impl FnMut() -> Result<()> + Send + 'a,
) -> Arc<Mutex<dyn Transactable + Send + 'a>> {
    Arc::new(Mutex::new(Participant {
        name: name.into(),
        finish: f,
    }))
}

#[test]
fn callbacks_run_after_marker_and_outside_registry_and_engine_locks() -> Result<()> {
    let dir = path();
    let engine = DBreezeEngine::open(&dir)?;
    let calls = Mutex::new(Vec::new());
    let j = TransactionsJournal::new(&engine);
    let id = j.get_transaction_number()?;
    j.add_table_for_transaction(
        id,
        handler("before", || {
            calls.lock().unwrap().push(1);
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&["x", "y"])?;
            tx.insert("x", 1u8, 3u8)?;
            tx.insert("y", 1u8, 4u8)?;
            tx.commit()
        }),
    )?;
    j.add_table_for_transaction(id, handler("before", || panic!("duplicate")))?;
    j.add_table_for_transaction(
        id,
        handler("after", || {
            calls.lock().unwrap().push(2);
            Ok(())
        }),
    )?;
    j.finish_transaction(id)?;
    j.finish_transaction(id)?;
    assert_eq!(j.get_transaction_number()?, 3);
    assert_eq!(*calls.lock().unwrap(), [1, 2]);
    drop(j);
    drop(engine);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    let engine = DBreezeEngine::open(dir)?;
    let tx = engine.get_transaction()?;
    assert_eq!(tx.select::<u8, u8>("x", 1)?.value()?, Some(3));
    assert_eq!(tx.select::<u8, u8>("y", 1)?.value()?, Some(4));
    Ok(())
}

#[test]
fn participant_failure_preserves_only_the_outstanding_decision() -> Result<()> {
    let dir = path();
    let id = 0x0102_0304_0506_0708;
    {
        let engine = DBreezeEngine::open(&dir)?;
        for name in ["a<&>ß\t\r\n", "z"] {
            let mut tx = engine.get_transaction()?;
            tx.insert(name, 1, 1)?;
            tx.commit()?;
        }
        let j = TransactionsJournal::new(&engine);
        j.add_table_for_transaction(
            id,
            handler("a<&>ß\t\r\n", || {
                let other = TransactionsJournal::new(&engine);
                other.add_table_for_transaction(1, handler("other", || Ok(())))?;
                other.finish_transaction(1)?;
                Err(Error::other("injected finalization error"))
            }),
        )?;
        j.add_table_for_transaction(id, handler("z", || panic!("late participant")))?;
        assert_eq!(
            j.finish_transaction(id).unwrap_err().to_string(),
            "injected finalization error"
        );
        assert!(engine.is_operable());
        assert!(j.remove_transaction_from_dictionary(id).is_err());
        assert!(
            j.add_table_for_transaction(id, handler("new", || Ok(())))
                .is_err()
        );
    }
    {
        let journal = journal_table(&dir)?;
        assert_eq!(journal.count(true), 1);
        let row = journal.get_key(&id.to_be_bytes(), true, true)?;
        assert_eq!(row.get_full_value(true)?.unwrap(),"<ArrayOfString>\n<string>a&lt;&amp;&gt;ß&#x9;&#xD;&#xA;</string>\n<string>z</string>\n</ArrayOfString>".as_bytes());
    }
    drop(DBreezeEngine::open(&dir)?);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Ok(())
}

#[test]
fn simultaneous_public_journal_decisions_keep_distinct_numbers() -> Result<()> {
    let dir = path();
    let engine = DBreezeEngine::open(&dir)?;
    let barrier = Barrier::new(4);
    let journal = TransactionsJournal::new(&engine);
    let mut ids = std::thread::scope(|s| {
        let handles = (0..4)
            .map(|_| {
                s.spawn(|| -> Result<u64> {
                    let id = journal.get_transaction_number()?;
                    journal.add_table_for_transaction(
                        id,
                        handler("event", || {
                            barrier.wait();
                            Ok(())
                        }),
                    )?;
                    journal.finish_transaction(id)?;
                    Ok(id)
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Result<Vec<_>>>()
    })?;
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3, 4]);
    drop(journal);
    drop(engine);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Ok(())
}
#[test]
fn prepare_remains_manual_and_unregistered_participants_do_not_finish() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let j = TransactionsJournal::new(&engine);
    let mut t = LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?;
    t.table_name = "data".into();
    t.add(b"k", Some(b"v"), false)?;
    t.itr_commit()?;
    let t = Arc::new(Mutex::new(t));
    j.add_table_for_transaction(1, t.clone())?;
    j.remove_transaction_from_dictionary(1)?;
    j.finish_transaction(1)?;
    assert_eq!(t.lock().unwrap().count(true), 0);
    j.add_table_for_transaction(2, t.clone())?;
    j.finish_transaction(2)?;
    assert_eq!(t.lock().unwrap().count(true), 1);
    for name in ["", "bad\0", "\u{ffff}", "\u{fffe}"] {
        j.add_table_for_transaction(3, handler(name, || panic!("invalid name")))?;
        assert!(j.finish_transaction(3).is_err());
        assert!(engine.is_operable());
    }
    Ok(())
}
#[test]
fn standalone_compaction_never_removes_an_unfinished_commit_decision() -> Result<()> {
    use dbreeze::Net8Configuration;
    use std::sync::RwLock;
    let dir = path();
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("_DBreezeTranJrnl");
    const LIMIT: u64 = 10 * 1024 * 1024;
    std::fs::File::create_new(&file)?.set_len(LIMIT)?;
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        dbreeze_data_folder_name: Some(dir.to_str().unwrap().into()),
        ..Default::default()
    }));
    let engine = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
    settings.write().unwrap().storage = 0;
    {
        let journal = Standalone::open_standalone_replay_net8(&engine)?;
        journal.add_callback(1, "retained".into(), || Err(Error::other("retry")))?;
        assert_eq!(
            journal.finish_transaction(1).unwrap_err().to_string(),
            "retry"
        );
        assert!(journal.remove_transaction_from_dictionary(1).is_err());
        journal.add_callback(2, "other".into(), || Ok(()))?;
        journal.finish_transaction(2)?;
    }
    assert!(std::fs::metadata(&file)?.len() > LIMIT);
    {
        let table = journal_table(&dir)?;
        assert_eq!(table.count(true), 1);
        assert_eq!(
            table
                .get_key(&1_u64.to_be_bytes(), true, true)?
                .get_full_value(true)?
                .unwrap(),
            b"<ArrayOfString>\n<string>retained</string>\n</ArrayOfString>"
        );
    }
    // The standalone journal has no schema for "retained". The owner
    // must keep its decision until a matching schema is available.
    assert!(DBreezeEngine::open(&dir).is_err());
    assert_eq!(journal_table(&dir)?.count(true), 1);
    Ok(())
}

#[test]
fn standalone_compaction_failure_closes_the_failed_handle_and_releases_the_lease() -> Result<()> {
    use dbreeze::{
        Net8Configuration,
        remote::{Communicator, Remote, RemoteTablesHandler},
        utils::FieldError,
    };
    use std::sync::RwLock;
    struct RejectDelete(dbreeze::remote::RemoteConnection);
    impl Communicator for RejectDelete {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if packet[1] == 3 {
                return Err(Error::other("refused reset"));
            }
            Ok(self.0.parse_protocol(packet))
        }
    }
    let dir = path();
    let folder = dir.join("original");
    std::fs::create_dir_all(&folder)?;
    let file = folder.join("_DBreezeTranJrnl");
    std::fs::File::create_new(&file)?.set_len(10 * 1024 * 1024)?;
    let server = Arc::new(RemoteTablesHandler::new(&dir)?);
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        dbreeze_data_folder_name: Some("original".into()),
        ..Default::default()
    }));
    let engine = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
    {
        let mut cfg = settings.write().unwrap();
        cfg.storage = 2;
        cfg.ri_communicator = Some(Remote(Arc::new(RejectDelete(server.connection()))));
    }
    let calls = AtomicUsize::new(0);
    let journal = Standalone::open_standalone_replay_net8(&engine)?;
    journal.add_callback(1, "a".into(), || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })?;
    assert_eq!(
        journal.finish_transaction(1).unwrap_err().to_string(),
        "refused reset"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    journal.finish_transaction(1)?;
    journal.add_callback(2, "b".into(), || panic!("expected a closed journal"))?;
    let err = journal.finish_transaction(2).unwrap_err();
    assert_eq!(
        FieldError::from_io(&err).unwrap().exception_name(),
        "NullReferenceException"
    );
    drop(Standalone::open_standalone_replay_net8(&engine)?);
    // The failed Delete was not delivered. The client cannot tell that
    // from a lost reply. Disconnect releases the extra server reference.
    settings.write().unwrap().ri_communicator = None;
    assert_eq!(journal_table(&folder)?.count(true), 0);
    Ok(())
}

#[test]
fn compact_only_when_last_active_marker_disappears() -> Result<()> {
    let dir = path();
    let file = dir.join("_DBreezeTranJrnl");
    drop(DBreezeEngine::open(&dir)?);
    let limit = 10 * 1024 * 1024;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&file)?
        .set_len(limit)?;
    {
        let engine = DBreezeEngine::open(&dir)?;
        for name in ["outer", "inner", "after"] {
            let mut tx = engine.get_transaction()?;
            tx.insert(name, 1, 1)?;
            tx.commit()?;
        }
        let j = TransactionsJournal::new(&engine);
        j.add_table_for_transaction(
            1,
            handler("outer", || {
                let other = TransactionsJournal::new(&engine);
                other.add_table_for_transaction(2, handler("inner", || Ok(())))?;
                other.finish_transaction(2)
            }),
        )?;
        j.finish_transaction(1)?;
        j.add_table_for_transaction(3, handler("after", || Ok(())))?;
        j.finish_transaction(3)?;
    }
    let size = std::fs::metadata(&file)?.len();
    assert!((64..limit).contains(&size));
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Ok(())
}
#[test]
fn decisions_validate_all_names_stores_and_paths_before_any_helper_is_cleared() -> Result<()> {
    use std::fs;
    let dir = path();
    let other = dir.join("other");
    fs::create_dir_all(&other)?;
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        tx.insert("a", 1, 7)?;
        tx.insert("b", 1, 8)?;
        tx.commit()?;
    }
    let first = dir.join("10000001.rhp");
    let second = dir.join("10000002.rhp");
    let prepared = ((1u64 << 63) | 9).to_be_bytes();
    fs::write(&first, prepared)?;
    fs::write(&second, prepared)?;
    for suffix in ["", ".rol", ".rhp"] {
        let name = format!("10000002{suffix}");
        fs::copy(dir.join(&name), other.join(&name))?;
    }
    let decision = |attrs: &str, name: &str| -> Result<()> {
        let mut journal = journal_table(&dir)?;
        journal.add(
            &1u64.to_be_bytes(),
            Some(b"<string>a</string><string>b</string>"),
            false,
        )?;
        let text = format!("<ArrayOfString {attrs}><string>{name}</string></ArrayOfString>");
        journal.add(&2u64.to_be_bytes(), Some(text.as_bytes()), false)?;
        journal.commit()
    };
    let reject = |settings: Configuration| -> Result<()> {
        let file = dir.join("_DBreezeTranJrnl");
        let bytes = fs::read(&file)?;
        assert!(DBreezeEngine::with_config(settings).is_err());
        assert_eq!(fs::read(file)?, bytes);
        for path in [&first, &second, &other.join("10000002.rhp")] {
            assert_eq!(fs::read(path)?, prepared);
        }
        Ok(())
    };
    let config = Configuration {
        folder: Some(dir.clone()),
        ..Default::default()
    };
    for (attrs, name) in [
        ("", "unknown"),
        ("dbreezeStores='X'", "b"),
        ("dbreezeStores='DD'", "b"),
        ("dbreezeStores='M'", "b"),
        ("dbreezeFiles='10000002'", "b"),
        ("dbreezeClientFiles='10000002'", "b"),
        ("dbreezeStores='D' dbreezeClientFiles='10000002'", "b"),
        ("dbreezeStores='D' dbreezeFiles='10000002 10000003'", "b"),
        ("dbreezeStores='D' dbreezeFiles='10000001'", "b"),
        ("dbreezeStores='D' dbreezeFiles='../other/10000002'", "b"),
        ("dbreezeTextQueue='0'", "b"),
    ] {
        decision(attrs, name)?;
        reject(config.clone())?;
    }
    decision("dbreezeStores='D' dbreezeFiles='10000002'", "b")?;
    for route in [None, Some(other.clone())] {
        reject(Configuration {
            alternative_locations: vec![("b".into(), route)],
            ..config.clone()
        })?;
    }
    drop(DBreezeEngine::open(&dir)?);
    for path in [&first, &second] {
        assert_eq!(fs::read(path)?, i64::MIN.to_be_bytes());
    }
    assert_eq!(fs::read(other.join("10000002.rhp"))?, prepared);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Ok(())
}

#[test]
fn only_a_completely_absent_unmarked_donor_can_be_skipped() -> Result<()> {
    use std::fs;
    for (store, suffix) in [("", ""), ("D", ""), ("", "rol"), ("", "rhp")] {
        let dir = path();
        {
            let db = DBreezeEngine::with_config(Configuration {
                folder: Some(dir.clone()),
                alternative_locations: vec![("donor".into(), None)],
                ..Default::default()
            })?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["a", "donor"])?;
            tx.insert("a", 1, 7)?;
            tx.insert("donor", 1, 9)?;
            tx.commit()?;
        }
        let helper = dir.join("10000001.rhp");
        let prepared = ((1u64 << 63) | 9).to_be_bytes();
        fs::write(&helper, prepared)?;
        let missing = dir.join("10000002");
        if !suffix.is_empty() {
            fs::write(missing.with_extension(suffix), [])?;
        }
        {
            let mut journal = journal_table(&dir)?;
            journal.add(
                &1u64.to_be_bytes(),
                Some(b"<string>a</string><string>donor</string>"),
                false,
            )?;
            if store == "D" {
                journal.add(
                    &2u64.to_be_bytes(),
                    Some(
                        b"<ArrayOfString dbreezeStores='D'><string>donor</string></ArrayOfString>",
                    ),
                    false,
                )?;
            }
            journal.commit()?;
        }
        let marker = dir.join("_DBreezeTranJrnl");
        let snapshot = fs::read(&marker)?;
        let open = DBreezeEngine::open(&dir);
        if store.is_empty() && suffix.is_empty() {
            drop(open?);
            assert_eq!(fs::read(&helper)?, i64::MIN.to_be_bytes());
            assert_eq!(journal_table(&dir)?.count(true), 0);
        } else {
            assert!(open.is_err());
            assert_eq!(fs::read(&helper)?, prepared);
            assert_eq!(fs::read(marker)?, snapshot);
        }
        assert!(!missing.exists());
        for ext in ["rol", "rhp"] {
            assert_eq!(missing.with_extension(ext).exists(), suffix == ext);
        }
    }
    Ok(())
}

#[test]
fn queue_is_a_separate_required_file_even_when_a_user_table_has_its_name() -> Result<()> {
    use std::fs;
    const QUEUE: &str = "_DBreezeTextIndexer";
    let dir = path();
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.insert(QUEUE, 1, 7)?;
        tx.commit()?;
    }
    {
        let mut journal = journal_table(&dir)?;
        let xml = format!(
            "<ArrayOfString dbreezeStores='D' dbreezeFiles='10000001' dbreezeTextQueue='1'><string>{QUEUE}</string></ArrayOfString>"
        );
        journal.add(&1u64.to_be_bytes(), Some(xml.as_bytes()), false)?;
        journal.commit()?;
    }
    let helper = dir.join("10000001.rhp");
    let prepared = ((1u64 << 63) | 9).to_be_bytes();
    fs::write(&helper, prepared)?;
    let file = dir.join(QUEUE);
    let saved = dir.join("saved");
    fs::rename(&file, &saved)?;
    for _ in 0..2 {
        assert!(DBreezeEngine::open(&dir).is_err());
        assert!(!file.exists());
        assert_eq!(fs::read(&helper)?, prepared);
        assert_eq!(journal_table(&dir)?.count(true), 1);
    }
    fs::rename(saved, &file)?;
    fs::write(file.with_extension("rhp"), [1; 3])?;
    let db = DBreezeEngine::open(&dir)?;
    assert_eq!(db.pending_index_tasks()?, 0);
    assert_eq!(
        db.get_transaction()?
            .select::<i32, i32>(QUEUE, 1)?
            .value()?,
        Some(7)
    );
    drop(db);
    assert_eq!(
        fs::read(file.with_extension("rhp"))?,
        i64::MIN.to_be_bytes()
    );
    assert_eq!(fs::read(helper)?, i64::MIN.to_be_bytes());
    Ok(())
}

#[test]
fn invalid_journal_payload_is_preserved_if_open_fails() -> Result<()> {
    for value in [
        "<ArrayOfString><string>bad</string>",
        "<ArrayOfString><string foo='x'>a</string></ArrayOfString>",
        "<ArrayOfString><string>a</string></ArrayOfString>garbage",
        "<ArrayOfString><string/></ArrayOfString>",
        "<ArrayOfString xmlns='other'><string>a</string></ArrayOfString>",
        "<?xml version='1.0'?><!DOCTYPE ArrayOfString [<!ENTITY x 'test'>]><ArrayOfString><string>&x;</string></ArrayOfString>",
        "<string>x</string><string>",
        "",
    ] {
        let dir = path();
        drop(DBreezeEngine::open(&dir)?);
        {
            let mut table = journal_table(&dir)?;
            table.add(&1u64.to_be_bytes(), Some(value.as_bytes()), false)?;
            table.commit()?;
        }
        assert!(DBreezeEngine::open(&dir).is_err(), "accepted {value}");
        let journal = journal_table(&dir)?;
        assert_eq!(
            journal
                .get_key(&1u64.to_be_bytes(), true, true)?
                .get_full_value(true)?
                .unwrap(),
            value.as_bytes()
        );
    }
    Ok(())
}

#[test]
fn recovery_resets_journal_and_recycles_only_logs_with_a_marker() -> Result<()> {
    use dbreeze::remote::{Remote, RemoteTablesHandler};
    use std::fs;
    for remote in [false, true] {
        let root = path();
        let dir = root.join("tenant");
        let tables = ["small", "limit", "zero", "bare", "short"];
        {
            let db = DBreezeEngine::open(&dir)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&tables)?;
            for name in tables {
                tx.insert(name, 1, 77)?;
            }
            tx.commit()?;
        }
        let mut files = Vec::new();
        {
            let db = DBreezeEngine::open(&dir)?;
            for name in tables {
                files.push(db.scheme().get_table_path_from_table_name(name)?.unwrap());
            }
        }
        {
            let mut journal = journal_table(&dir)?;
            let names: String = tables
                .iter()
                .map(|name| format!("<string>{name}</string>"))
                .collect();
            journal.add(&1u64.to_be_bytes(), Some(names.as_bytes()), false)?;
            journal.commit()?;
        }
        let active = ((1u64 << 63) | 9).to_be_bytes();
        let zero = i64::MIN.to_be_bytes();
        let markers: [&[u8]; 5] = [&active, &active, &zero, &[], &active[..3]];
        for (i, file) in files.iter().enumerate() {
            let size = [131_071, 131_072, 131_073, 131_073, 131_073][i];
            fs::write(file.with_extension("rol"), vec![0x5a; size])?;
            fs::write(file.with_extension("rhp"), markers[i])?;
        }
        let db = if remote {
            DBreezeEngine::with_config(Configuration {
                folder: Some("tenant".into()),
                remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&root)?))),
                ..Default::default()
            })?
        } else {
            DBreezeEngine::open(&dir)?
        };
        drop(db);
        // Inspect before lazy user-table opens can themselves recycle logs.
        for (i, file) in files.iter().enumerate() {
            let size = [131_071, 0, 0, 131_073, 0][i];
            assert_eq!(fs::read(file.with_extension("rol"))?, vec![0x5a; size]);
            let expected: &[u8] = if i == 3 { &[] } else { &zero };
            assert_eq!(fs::read(file.with_extension("rhp"))?, expected);
        }
        let journal = dir.join("_DBreezeTranJrnl");
        assert_eq!(fs::read(&journal)?, [0; 64]);
        for extension in ["rol", "rhp"] {
            assert_eq!(fs::metadata(journal.with_extension(extension))?.len(), 0);
        }
        let db = DBreezeEngine::open(&dir)?;
        let tx = db.get_transaction()?;
        for name in tables {
            assert_eq!(tx.select::<i32, i32>(name, 1)?.value()?, Some(77));
        }
    }
    Ok(())
}

#[test]
fn damaged_committed_roots_leave_all_helpers_and_the_decision_intact() -> Result<()> {
    use dbreeze::remote::{Remote, RemoteTablesHandler};
    use std::fs;
    let base = path();
    let dir = base.join("tenant");
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        for name in ["a", "b"] {
            tx.insert(name, 1, 77)?;
        }
        tx.commit()?;
    }
    // Reconstruct the state after the durable decision but before the
    // helper clears. The prepared data is still the most recent commit.
    {
        let mut journal = journal_table(&dir)?;
        journal.add(
            &1u64.to_be_bytes(),
            Some(b"<ArrayOfString><string>a</string><string>b</string></ArrayOfString>"),
            false,
        )?;
        journal.commit()?;
    }
    let marker = dir.join("_DBreezeTranJrnl");
    let decision = fs::read(&marker)?;
    let mut helpers = Vec::new();
    for file in ["10000001", "10000002"] {
        let len = fs::metadata(dir.join(format!("{file}.rol")))?.len();
        assert!(len > 0);
        let path = dir.join(format!("{file}.rhp"));
        let bytes = (len ^ (1u64 << 63)).to_be_bytes();
        fs::write(&path, bytes)?;
        helpers.push((path, bytes));
    }
    let remote = Arc::new(RemoteTablesHandler::new(&base)?);
    let open_remote = || {
        DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(remote.connection()))),
            folder: Some("tenant".into()),
            ..Default::default()
        })
    };
    for file in ["10000001", "10000002"] {
        let path = dir.join(file);
        let original = fs::read(&path)?;
        let mut corrupt = original.clone();
        corrupt[0] = 255;
        for data in [&[][..], &original[..63], corrupt.as_slice()] {
            fs::write(&path, data)?;
            for use_remote in [false, true] {
                let result = if use_remote {
                    open_remote()
                } else {
                    DBreezeEngine::open(&dir)
                };
                assert!(
                    result.is_err(),
                    "accepted {file} length {} remote {use_remote}",
                    data.len()
                );
                assert_eq!(fs::read(&path)?, data);
                assert_eq!(fs::read(&marker)?, decision);
                for (helper, bytes) in &helpers {
                    assert_eq!(fs::read(helper)?, *bytes);
                }
            }
        }
        fs::write(&path, original)?;
    }
    {
        let db = open_remote()?;
        let tx = db.get_transaction()?;
        for name in ["a", "b"] {
            assert_eq!(tx.select::<i32, i32>(name, 1)?.value()?, Some(77));
        }
    }
    for (helper, _) in helpers {
        assert_eq!(fs::read(helper)?, i64::MIN.to_be_bytes());
    }
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Ok(())
}

#[test]
fn unprepared_last_tree_is_rejected_before_marker_or_first_callback() -> Result<()> {
    use dbreeze::utils::FieldError;
    let dir = path();
    let paths = {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        tx.insert("a", 1_u8, 11_u8)?;
        tx.insert("b", 1_u8, 12_u8)?;
        tx.commit()?;
        [
            db.scheme().get_physical_table_path("a")?.unwrap(),
            db.scheme().get_physical_table_path("b")?.unwrap(),
        ]
    };
    let tree = |i: usize, name: &str, value: u8| -> Result<_> {
        let mut tree = LTrie::new(StorageLayer::new(
            &paths[i],
            TrieSettings::default(),
            Configuration {
                folder: Some(dir.clone()),
                ..Default::default()
            },
        )?)?;
        tree.set_table_name(name.into());
        tree.add(&[1], Some(&[value]), false)?;
        Ok(Arc::new(Mutex::new(tree)))
    };
    let db = DBreezeEngine::open(&dir)?;
    let first = tree(0, "a", 21)?;
    let last = tree(1, "b", 22)?;
    first.lock().unwrap().itr_commit()?;
    let calls = AtomicUsize::new(0);
    {
        let j = TransactionsJournal::new(&db);
        let id = j.get_transaction_number()?;
        j.add_table_for_transaction(
            id,
            handler("callback", || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        )?;
        j.add_table_for_transaction(id, first.clone())?;
        j.add_table_for_transaction(id, last.clone())?;
        let err = j.finish_transaction(id).unwrap_err();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            first.lock().unwrap().get_key(&[1], true, false)?.value,
            Some(vec![11])
        );
        assert_eq!(
            last.lock().unwrap().get_key(&[1], false, false)?.value,
            Some(vec![22])
        );
        j.remove_transaction_from_dictionary(id)?;
        let id = j.get_transaction_number()?;
        j.add_table_for_transaction(id, first.clone())?;
        j.add_table_for_transaction(id, last.clone())?;
        last.lock().unwrap().itr_commit()?;
        j.finish_transaction(id)?;
    }
    drop(first);
    drop(last);
    drop(db);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<u8, u8>("a", 1)?.value()?, Some(21));
    assert_eq!(tx.select::<u8, u8>("b", 1)?.value()?, Some(22));
    Ok(())
}

#[test]
fn standalone_journal_can_retry_the_same_group_after_missing_prepare() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let calls = AtomicUsize::new(0);
    let j = Standalone::new(&db)?;
    let tree = Arc::new(Mutex::new(LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?));
    {
        let mut t = tree.lock().unwrap();
        t.set_table_name("last".into());
        t.add(&[1], Some(&[5]), false)?;
    }
    j.add_callback(7, "first".into(), || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })?;
    j.add_table_for_transaction(7, Some(tree.clone()))?;
    assert!(j.finish_transaction(7).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    j.add_callback(7, "late".into(), || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })?;
    tree.lock().unwrap().itr_commit()?;
    j.finish_transaction(7)?;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        tree.lock().unwrap().get_key(&[1], true, false)?.value,
        Some(vec![5])
    );
    Ok(())
}

#[test]
fn separate_journal_snapshots_names_and_resumes_a_failed_group() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let calls = Mutex::new(Vec::new());
    let j = Standalone::new(&db)?;
    let other = Standalone::new(&db)?;
    assert_eq!(
        (j.get_transaction_number(), other.get_transaction_number()),
        (1, 1)
    );
    let first = handler("a", || {
        calls.lock().unwrap().push(1);
        Ok(())
    });
    j.add_table_for_transaction(0, Some(first.clone()))?;
    first.lock().unwrap().set_table_name("b".into());
    j.add_table_for_transaction(0, Some(handler("a", || panic!("duplicate"))))?;
    j.add_table_for_transaction(
        0,
        Some(handler("b", || {
            let mut v = calls.lock().unwrap();
            v.push(2);
            if v.len() == 2 {
                return Err(Error::other("retry"));
            }
            Ok(())
        })),
    )?;
    other.finish_transaction(0)?;
    j.add_callback(0, "last".into(), || {
        calls.lock().unwrap().push(3);
        Ok(())
    })?;
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(j.finish_transaction(0).unwrap_err().to_string(), "retry");
    assert!(db.is_operable());
    assert!(j.remove_transaction_from_dictionary(0).is_err());
    assert!(j.add_callback(0, "late".into(), || panic!()).is_err());
    j.finish_transaction(0)?;
    j.finish_transaction(0)?;
    assert_eq!(*calls.lock().unwrap(), [1, 2, 2, 3]);
    for name in ["", "\u{ffff}", "\0"] {
        j.add_table_for_transaction(u64::MAX, Some(handler(name, || panic!("invalid name"))))?;
        for _ in 0..2 {
            assert_eq!(
                j.finish_transaction(u64::MAX).unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
        }
        j.remove_transaction_from_dictionary(u64::MAX)?;
    }
    let err = j.add_table_for_transaction(1, None).unwrap_err();
    assert_eq!(
        FieldError::from_io(&err).unwrap().exception_name(),
        "NullReferenceException"
    );
    j.add_table_for_transaction(1, Some(handler("x", || panic!("disposed"))))?;
    j.dispose()?;
    j.dispose()?;
    j.finish_transaction(1)?;
    assert_eq!(j.get_transaction_number(), 2);
    let err = j
        .add_table_for_transaction(1, Some(handler("new", || panic!("disposed"))))
        .unwrap_err();
    j.finish_transaction(1)?;
    assert_eq!(
        FieldError::from_io(&err).unwrap().exception_name(),
        "ObjectDisposedException"
    );
    Ok(())
}

#[test]
fn separate_journal_rejects_overlapping_finish_and_late_registration() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let gate = Barrier::new(2);
    let calls = AtomicUsize::new(0);
    let j = Arc::new(Standalone::new(&db)?);
    let weak = Arc::downgrade(&j);
    let (arrive, total) = (&gate, &calls);
    j.add_callback(5, "a".into(), move || {
        if total.fetch_add(1, Ordering::SeqCst) != 0 {
            return Ok(());
        }
        arrive.wait();
        let j = weak.upgrade().unwrap();
        let result = j.add_callback(5, "late".into(), || panic!("late registration"));
        arrive.wait();
        assert!(result.is_err());
        assert!(j.finish_transaction(5).is_err());
        Ok(())
    })?;
    std::thread::scope(|s| -> Result<()> {
        let first = s.spawn(|| j.finish_transaction(5));
        gate.wait();
        let second = j.finish_transaction(5);
        let remove = j.remove_transaction_from_dictionary(5);
        let other = j
            .add_callback(6, "parallel".into(), || Ok(()))
            .and_then(|_| j.finish_transaction(6));
        gate.wait();
        assert!(second.is_err() && remove.is_err());
        other?;
        first.join().unwrap()
    })?;
    j.finish_transaction(5)?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    j.add_callback(5, "next".into(), || Ok(()))?;
    j.finish_transaction(5)?;
    Ok(())
}

#[test]
fn separate_disk_journal_refuses_a_second_writer() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    let dir = path();
    let db = DBreezeEngine::open(&dir)?;
    let err = Standalone::new(&db).err().unwrap();
    let inner = DBreezeException::from_io(&err).unwrap();
    assert_eq!(inner.code, DBreezeErrorCode::DatabaseUnavailable);
    assert!(inner.to_string().ends_with("_DBreezeTranJrnl"));
    assert!(db.is_operable());
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, 2)?;
    tx.insert("b", 1, 3)?;
    tx.commit()
}

#[test]
fn explicit_standalone_replay_opens_and_releases_one_lease_per_success() -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine, Net8Configuration,
        exceptions::{DBreezeErrorCode, DBreezeException},
        remote::{Communicator, Remote, RemoteTablesHandler},
    };
    use std::sync::{OnceLock, RwLock, Weak};
    struct Link {
        server: RemoteTablesHandler,
        engine: OnceLock<Weak<DBreezeRemoteEngine>>,
        config: Weak<RwLock<Net8Configuration>>,
        journal_id: Mutex<[u8; 8]>,
        opens: AtomicUsize,
        closes: AtomicUsize,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            let open = packet[1] == 1 && packet[6..] == *b"remote/_DBreezeTranJrnl";
            if let Some(owner) = self.engine.get().and_then(Weak::upgrade) {
                if open {
                    let n = self.opens.fetch_add(1, Ordering::SeqCst);
                    assert!(n < 3, "recursive open reached transport");
                    let cfg = self.config.upgrade().unwrap();
                    drop(cfg.try_write().expect("settings lock across Open"));
                    assert!(owner.engine()?.is_operable());
                    assert!(Standalone::open_standalone_replay_net8(owner.engine()?).is_err());
                    if n == 0 {
                        return Err(Error::other("server unavailable"));
                    }
                } else if matches!(packet[1], 2 | 3)
                    && packet[2..10] == *self.journal_id.lock().unwrap()
                {
                    assert_eq!(packet[1], 2, "active journal deleted");
                    self.closes.fetch_add(1, Ordering::SeqCst);
                }
            }
            let reply = self.server.parse_protocol(packet);
            if open {
                let id: [u8; 8] = reply[1..9].try_into().unwrap();
                // Opening the engine itself can recreate its initial file.
                if self.engine.get().is_some() {
                    assert_eq!(id, *self.journal_id.lock().unwrap());
                } else {
                    *self.journal_id.lock().unwrap() = id;
                }
            }
            Ok(reply)
        }
    }
    let cfg = Arc::new(RwLock::new(Net8Configuration {
        storage: 2,
        dbreeze_data_folder_name: Some("remote".into()),
        ..Default::default()
    }));
    let link = Arc::new(Link {
        server: RemoteTablesHandler::new(path())?,
        engine: OnceLock::new(),
        config: Arc::downgrade(&cfg),
        journal_id: Mutex::new([0; 8]),
        opens: AtomicUsize::new(0),
        closes: AtomicUsize::new(0),
    });
    cfg.write().unwrap().ri_communicator = Some(Remote(link.clone()));
    let db = Arc::new(DBreezeRemoteEngine::new_net8(Some(cfg.clone()))?);
    drop(db.get_transaction()?);
    link.engine.set(Arc::downgrade(&db)).unwrap();
    // The current public constructor never opens a second file, even if
    // an attempted Open would fail on this transport.
    Standalone::from_remote(&db)?.dispose()?;
    assert_eq!(link.opens.load(Ordering::SeqCst), 0);
    assert_eq!(link.closes.load(Ordering::SeqCst), 0);
    let err = Standalone::open_standalone_replay_net8(db.engine()?)
        .err()
        .unwrap();
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        DBreezeErrorCode::DatabaseUnavailable
    );
    assert_eq!(link.closes.load(Ordering::SeqCst), 0);
    let first = Standalone::open_standalone_replay_net8(db.engine()?)?;
    let second = Standalone::open_standalone_replay_net8(db.engine()?)?;
    assert_eq!(link.opens.load(Ordering::SeqCst), 3);
    assert_eq!(link.closes.load(Ordering::SeqCst), 0);
    first.dispose()?;
    first.dispose()?;
    assert_eq!(link.closes.load(Ordering::SeqCst), 1);
    drop(second);
    assert_eq!(link.closes.load(Ordering::SeqCst), 2);
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1_i32, 2_i32)?;
    tx.insert("b", 1_i32, 3_i32)?;
    tx.commit()?;
    Ok(())
}

#[test]
fn remote_journal_rejects_rebinding_before_io_and_keeps_the_captured_owner() -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine, Net8Configuration,
        remote::{Communicator, Remote, RemoteTablesHandler},
        utils::FieldError,
    };
    use std::sync::RwLock;
    struct Unreachable;
    impl Communicator for Unreachable {
        fn send(&self, _: &[u8]) -> Result<Vec<u8>> {
            panic!("journal contacted a replacement transport");
        }
    }

    let remote = Remote(Arc::new(RemoteTablesHandler::new(path())?));
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: 2,
        dbreeze_data_folder_name: Some("initial".into()),
        ri_communicator: Some(remote.clone()),
        ..Default::default()
    }));
    let owner = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
    {
        let mut tx = owner.get_transaction()?;
        tx.insert("a", 1, 7)?;
        tx.commit()?;
    }
    let count = AtomicUsize::new(0);
    let second = Standalone::from_remote(&owner)?;
    let first = Standalone::from_remote(&owner)?;
    for selected in [None, Some(Remote(Arc::new(Unreachable)))] {
        config.write().unwrap().ri_communicator = selected;
        let err = Standalone::from_remote(&owner).err().unwrap();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
    }
    second.add_callback(1, "a".into(), || {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })?;
    first.add_callback(1, "a".into(), || second.finish_transaction(1))?;
    first.finish_transaction(1)?;
    assert_eq!(count.load(Ordering::SeqCst), 1);
    first.dispose()?;
    second.dispose()?;
    {
        let mut cfg = config.write().unwrap();
        cfg.storage = 0;
        cfg.ri_communicator = Some(remote);
    }
    let err = Standalone::from_remote(&owner).err().unwrap();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
    config.write().unwrap().storage = 2;
    Standalone::from_remote(&owner)?.dispose()?;
    let mut tx = owner.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, 8)?;
    tx.insert("b", 1, 9)?;
    tx.commit()?;
    assert_eq!(tx.select::<i32, i32>("a", 1)?.value()?, Some(8));
    assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(9));
    Ok(())
}

#[test]
fn separate_remote_journal_preserves_live_ids_and_later_engine_commits() -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine,
        remote::{Remote, RemoteTablesHandler},
        utils::FieldError,
    };
    let root = path();
    let config = Configuration {
        folder: Some("scan".into()),
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(&root)?))),
        ..Default::default()
    };
    {
        let remote = DBreezeRemoteEngine::new(config.clone());
        let err = Standalone::from_remote(&remote).err().unwrap();
        assert_eq!(
            FieldError::from_io(&err).unwrap().exception_name(),
            "ArgumentNullException"
        );
        assert!(!root.join("scan").exists());
        drop(remote.get_transaction()?);
        let calls = AtomicUsize::new(0);
        for name in ["a", "b"] {
            let mut tx = remote.get_transaction()?;
            tx.insert(name, 2, 9)?;
            tx.commit()?;
        }
        let first = Standalone::from_remote(&remote)?;
        let second = Standalone::from_remote(&remote)?;
        first.add_callback(1, "a".into(), || {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(Error::other("prepare retry"));
            }
            Ok(())
        })?;
        second.add_callback(1, "b".into(), || Ok(()))?;
        assert_eq!(
            first.finish_transaction(1).unwrap_err().to_string(),
            "prepare retry"
        );
        second.finish_transaction(1)?;
        assert_eq!(
            TransactionsJournal::new(remote.engine()?).get_transaction_number()?,
            3
        );
        first.finish_transaction(1)?;
        second.finish_transaction(1)?;
        first.dispose()?;
        second.dispose()?;
        let mut tx = remote.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        tx.insert("a", 1, 2)?;
        tx.insert("b", 1, 3)?;
        tx.commit()?;
    }
    let next = DBreezeRemoteEngine::new(config);
    let read = next.get_transaction()?;
    assert_eq!(read.select::<i32, i32>("a", 1)?.value()?, Some(2));
    assert_eq!(read.select::<i32, i32>("b", 1)?.value()?, Some(3));
    Ok(())
}

#[test]
fn remote_replay_refuses_to_delete_an_unfinished_decision() -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine,
        remote::{Communicator, Remote, RemoteTablesHandler},
        utils::FieldError,
    };
    struct Link {
        server: RemoteTablesHandler,
        deletes: AtomicUsize,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if packet[1] == 3 {
                self.deletes.fetch_add(1, Ordering::SeqCst);
            }
            Ok(self.server.parse_protocol(packet))
        }
    }
    let root = path();
    let link = Arc::new(Link {
        server: RemoteTablesHandler::new(&root)?,
        deletes: AtomicUsize::new(0),
    });
    let config = Configuration {
        folder: Some("scan".into()),
        remote: Some(Remote(link.clone())),
        ..Default::default()
    };
    let mut db = DBreezeRemoteEngine::new(config.clone());
    let early = Standalone::from_remote_replay_net8(&mut db).err().unwrap();
    assert_eq!(
        FieldError::from_io(&early).unwrap().exception_name(),
        "ArgumentNullException"
    );
    {
        let mut tx = db.get_transaction()?;
        tx.insert("a", 1, 9)?;
        tx.commit()?;
    }
    {
        let journal = Standalone::from_remote(&db)?;
        journal.add_callback(1, "a".into(), || {
            Err(Error::other("participant unavailable"))
        })?;
        assert_eq!(
            journal.finish_transaction(1).unwrap_err().to_string(),
            "participant unavailable"
        );
    }
    let before = link.deletes.load(Ordering::SeqCst);
    let err = Standalone::from_remote_replay_net8(&mut db).err().unwrap();
    assert_eq!(err.to_string(), "remote journal still has commit decisions");
    assert_eq!(before, link.deletes.load(Ordering::SeqCst));
    assert!(db.is_operable());
    drop(db);
    // The failed constructor did not consume the previous owner's marker.
    assert_eq!(journal_table(&root.join("scan"))?.count(true), 1);
    let next = DBreezeRemoteEngine::new(config);
    drop(next.get_transaction()?);
    drop(next);
    assert_eq!(journal_table(&root.join("scan"))?.count(true), 0);
    Ok(())
}

#[test]
fn rejected_journal_reset_closes_the_same_remote_id_and_disables_only_recovery() -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine,
        exceptions::{DBreezeErrorCode, DBreezeException},
        remote::{Communicator, Remote, RemoteTablesHandler},
    };
    struct Link {
        server: RemoteTablesHandler,
        fail: AtomicUsize,
        events: Mutex<Vec<(u8, [u8; 8])>>,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            let cmd = packet[1];
            if matches!(cmd, 2 | 3) {
                self.events
                    .lock()
                    .unwrap()
                    .push((cmd, packet[2..10].try_into().unwrap()));
            }
            if self
                .fail
                .compare_exchange(cmd.into(), 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                return Err(Error::other("journal transport failure"));
            }
            let reply = self.server.parse_protocol(packet);
            if cmd == 1 && reply.len() == 33 {
                self.events
                    .lock()
                    .unwrap()
                    .push((cmd, reply[1..9].try_into().unwrap()));
            }
            Ok(reply)
        }
    }
    for (command, expected) in [
        (1, DBreezeErrorCode::DatabaseUnavailable),
        (3, DBreezeErrorCode::CleanRollbackFiles),
    ] {
        let link = Arc::new(Link {
            server: RemoteTablesHandler::new(path())?,
            fail: AtomicUsize::new(0),
            events: Mutex::default(),
        });
        let config = Configuration {
            folder: Some("db".into()),
            remote: Some(Remote(link.clone())),
            ..Default::default()
        };
        let mut db = DBreezeRemoteEngine::new(config.clone());
        {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["a", "b"])?;
            tx.insert("a", 1i32, 12i32)?;
            tx.insert("b", 1i32, 13i32)?;
            tx.commit()?;
        }
        link.events.lock().unwrap().clear();
        link.fail.store(command, Ordering::SeqCst);
        let error = Standalone::from_remote_replay_net8(&mut db).err().unwrap();
        let exception = DBreezeException::from_io(&error).unwrap();
        assert_eq!(exception.code, expected);
        assert_eq!(
            std::error::Error::source(exception).unwrap().to_string(),
            "journal transport failure"
        );
        let events = link.events.lock().unwrap().clone();
        if command == 1 {
            assert!(events.is_empty());
            assert!(db.is_operable());
            Standalone::from_remote(&db)?.dispose()?;
        } else {
            let id = events[0].1;
            assert_eq!(events, [(1, id), (3, id), (2, id)]);
            assert!(!db.is_operable());
            assert_eq!(
                db.db_is_operable_reason(),
                "TransactionsCoordinator.RestoreNotFinishedTransaction"
            );
            assert!(db.get_transaction().is_err());
        }
        drop(db);
        let next = DBreezeRemoteEngine::new(config);
        let tx = next.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("a", 1)?.value()?, Some(12));
        assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(13));
    }
    Ok(())
}

#[test]
fn remote_journal_rechecks_the_existing_handle_on_write_failure() -> Result<()> {
    use dbreeze::{
        exceptions::TableNotOperableException,
        remote::{Communicator, Remote, RemoteTablesHandler},
    };
    use std::sync::atomic::AtomicBool;
    struct Link {
        server: RemoteTablesHandler,
        journal: Mutex<Option<[u8; 8]>>,
        disconnect: bool,
        fail_read: bool,
        armed: AtomicBool,
        rejected: AtomicBool,
        reads: AtomicUsize,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if packet[1] == 1 {
                let result = self.server.parse_protocol(packet);
                if packet.ends_with(b"_DBreezeTranJrnl") {
                    *self.journal.lock().unwrap() = Some(result[1..9].try_into().unwrap());
                }
                return Ok(result);
            }
            if self.armed.load(Ordering::SeqCst)
                && self
                    .journal
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|id| id == &packet[2..10])
            {
                if matches!(packet[1], 4..=6) && !self.rejected.swap(true, Ordering::SeqCst) {
                    return if self.disconnect {
                        Err(std::io::ErrorKind::ConnectionReset.into())
                    } else {
                        Ok(vec![0xff])
                    };
                }
                if packet[1] == 7 && self.rejected.load(Ordering::SeqCst) {
                    self.reads.fetch_add(1, Ordering::SeqCst);
                    if self.fail_read {
                        return Err(Error::other("journal root unavailable"));
                    }
                }
            }
            Ok(self.server.parse_protocol(packet))
        }
    }
    for (disconnect, fail_read) in [(false, false), (false, true), (true, false)] {
        let link = Arc::new(Link {
            server: RemoteTablesHandler::new(path())?,
            journal: Mutex::new(None),
            disconnect,
            fail_read,
            armed: AtomicBool::new(false),
            rejected: AtomicBool::new(false),
            reads: AtomicUsize::new(0),
        });
        let config = Configuration {
            folder: Some("scan".into()),
            remote: Some(Remote(link.clone())),
            ..Default::default()
        };
        {
            let db = DBreezeEngine::with_config(config.clone())?;
            let mut t = db.get_transaction()?;
            t.synchronize_tables(&["a", "b"])?;
            t.insert("a", 1_i32, 12_i32)?;
            t.insert("b", 1_i32, 13_i32)?;
            t.commit()?;
            link.armed.store(true, Ordering::SeqCst);
            t.insert("a", 1_i32, 2_i32)?;
            t.insert("b", 1_i32, 3_i32)?;
            let error = t.commit().unwrap_err();
            link.armed.store(false, Ordering::SeqCst);
            assert_eq!(link.reads.load(Ordering::SeqCst), usize::from(!disconnect));
            if disconnect {
                assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
            } else if fail_read {
                let cause = error.get_ref().unwrap();
                assert!(cause.is::<TableNotOperableException>());
                assert_eq!(cause.to_string(), "DBreeze.TranJournal");
                assert_eq!(
                    cause.source().unwrap().to_string(),
                    "journal root unavailable"
                );
            } else {
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
                assert_eq!(error.to_string(), "invalid remote response");
            }
            assert_eq!(
                db.db_is_operable_reason(),
                "TransactionsCoordinator.Commit FinishTransaction"
            );
        }
        let next = DBreezeEngine::with_config(config)?;
        let t = next.get_transaction()?;
        assert_eq!(t.select::<i32, i32>("a", 1)?.value()?, Some(12));
        assert_eq!(t.select::<i32, i32>("b", 1)?.value()?, Some(13));
    }
    Ok(())
}

#[test]
fn separate_journal_captures_current_backend_but_original_folder() -> Result<()> {
    use dbreeze::{Net8Configuration, StorageMode};
    use std::sync::RwLock;
    let dir = path();
    std::fs::create_dir_all(&dir)?;
    let alternate = dir.join("later");
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        dbreeze_data_folder_name: Some(dir.clone()),
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    let memory = Standalone::new(&db)?;
    {
        let mut settings = config.write().unwrap();
        settings.storage = StorageMode::Disk as i32;
        settings.dbreeze_data_folder_name = Some(alternate.clone());
        assert_eq!(
            Standalone::new(&db).err().unwrap().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    let err = Standalone::new(&db).err().unwrap();
    assert_eq!(
        dbreeze::utils::FieldError::from_io(&err),
        Some(dbreeze::utils::FieldError::InvalidOperation)
    );
    assert!(!dir.join("_DBreezeTranJrnl").exists());
    let disk = Standalone::open_standalone_replay_net8(&db)?;
    assert!(dir.join("_DBreezeTranJrnl").is_file());
    assert!(!alternate.exists());
    assert!(Standalone::open_standalone_replay_net8(&db).is_err());
    config.write().unwrap().storage = StorageMode::Memory as i32;
    let another = Standalone::new(&db)?;
    for j in [&memory, &disk, &another] {
        assert_eq!(j.get_transaction_number(), 1);
        j.add_callback(1, "a".into(), || Ok(()))?;
        j.finish_transaction(1)?;
    }
    disk.dispose()?;
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Ok(())
}

#[test]
fn redirected_journal_keeps_a_failed_decision_for_the_remote_owner() -> Result<()> {
    use dbreeze::{
        Net8Configuration, StorageMode,
        remote::{Remote, RemoteTablesHandler},
    };
    use std::sync::RwLock;
    let base = path();
    let dir = base.join("original");
    {
        let owner = DBreezeEngine::open(&dir)?;
        let mut tx = owner.get_transaction()?;
        tx.insert("a&b", 1, 9)?;
        tx.commit()?;
    }
    let server = Arc::new(RemoteTablesHandler::new(&base)?);
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        dbreeze_data_folder_name: Some("original".into()),
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    {
        let mut settings = config.write().unwrap();
        settings.storage = StorageMode::RemoteInstance as i32;
        settings.dbreeze_data_folder_name = Some("moved".into());
        settings.ri_communicator = Some(Remote(server));
    }
    let id = 0x0102_0304_0506_0708;
    {
        let journal = Standalone::open_standalone_replay_net8(&db)?;
        journal.add_callback(id, "a&b".into(), || Err(Error::other("interrupted")))?;
        assert_eq!(
            journal.finish_transaction(id).unwrap_err().to_string(),
            "interrupted"
        );
        assert!(Standalone::open_standalone_replay_net8(&db).is_err());
    }
    // A standalone handle must not silently recover, clear or overwrite
    // someone else's published decision. Only the owning engine can do so.
    let err = Standalone::open_standalone_replay_net8(&db).err().unwrap();
    assert_eq!(
        err.to_string(),
        "standalone journal needs recovery by its owning database"
    );
    assert!(!base.join("moved").exists());
    {
        let table = journal_table(&dir)?;
        assert_eq!(table.count(true), 1);
        assert_eq!(
            table
                .get_key(&id.to_be_bytes(), true, true)?
                .get_full_value(true)?
                .unwrap(),
            b"<ArrayOfString>\n<string>a&amp;b</string>\n</ArrayOfString>"
        );
    }
    drop(DBreezeEngine::open(&dir)?);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    Standalone::open_standalone_replay_net8(&db)?.dispose()?;
    Ok(())
}

#[test]
fn redirected_journal_reserves_during_open_and_releases_config_before_transport_callbacks()
-> Result<()> {
    use dbreeze::{
        Net8Configuration, StorageMode,
        remote::{Communicator, Remote, RemoteTablesHandler},
    };
    use std::sync::{RwLock, Weak};
    struct Link {
        settings: Weak<RwLock<Net8Configuration>>,
        db: Weak<DBreezeEngine>,
        server: RemoteTablesHandler,
        opens: AtomicUsize,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if packet[1] == 1 {
                let db = self.db.upgrade().unwrap();
                let config = self.settings.upgrade().unwrap();
                drop(
                    config
                        .try_write()
                        .expect("settings lock held across transport"),
                );
                // Reentrant opens must be rejected before another packet is sent.
                let n = self.opens.fetch_add(1, Ordering::SeqCst);
                assert!(n < 4);
                assert!(Standalone::open_standalone_replay_net8(&db).is_err());
                if n == 0 {
                    return Err(Error::other("fail first open"));
                }
            }
            Ok(self.server.parse_protocol(packet))
        }
    }
    let base = path();
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        dbreeze_data_folder_name: Some("".into()),
        ..Default::default()
    }));
    let db = Arc::new(DBreezeEngine::with_shared_config_net8(Some(
        config.clone(),
    ))?);
    let link = Arc::new(Link {
        settings: Arc::downgrade(&config),
        db: Arc::downgrade(&db),
        server: RemoteTablesHandler::new(&base)?,
        opens: AtomicUsize::new(0),
    });
    {
        let mut settings = config.write().unwrap();
        settings.storage = StorageMode::RemoteInstance as i32;
        settings.ri_communicator = Some(Remote(link.clone()));
    }
    assert!(Standalone::open_standalone_replay_net8(&db).is_err());
    let first = Standalone::open_standalone_replay_net8(&db)?;
    assert!(Standalone::open_standalone_replay_net8(&db).is_err());
    assert_eq!(link.opens.load(Ordering::SeqCst), 2);
    first.add_callback(1, "x".into(), || Ok(()))?;
    first.finish_transaction(1)?;
    first.dispose()?;
    drop(Standalone::open_standalone_replay_net8(&db)?);
    Standalone::open_standalone_replay_net8(&db)?.dispose()?;
    assert_eq!(link.opens.load(Ordering::SeqCst), 4);
    assert_eq!(journal_table(&base)?.count(true), 0);
    Ok(())
}

#[test]
fn redirected_journal_rejects_non_relative_folder_before_sending() -> Result<()> {
    use dbreeze::{
        Net8Configuration, StorageMode,
        remote::{Communicator, Remote},
    };
    use std::sync::RwLock;
    struct NoSend;
    impl Communicator for NoSend {
        fn send(&self, _: &[u8]) -> Result<Vec<u8>> {
            panic!("local path leaked to remote")
        }
    }
    for path in [
        std::env::current_dir()?,
        PathBuf::from("../other"),
        PathBuf::from(r"other\..\db"),
        PathBuf::from(r"C:\local"),
        PathBuf::from(r"\\host\path"),
    ] {
        let config = Arc::new(RwLock::new(Net8Configuration {
            storage: StorageMode::Memory as i32,
            dbreeze_data_folder_name: Some(path),
            ..Default::default()
        }));
        let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
        {
            let mut cfg = config.write().unwrap();
            cfg.storage = StorageMode::RemoteInstance as i32;
            cfg.ri_communicator = Some(Remote(Arc::new(NoSend)));
        }
        let e = Standalone::open_standalone_replay_net8(&db).err().unwrap();
        assert!(dbreeze::exceptions::DBreezeException::from_io(&e).is_some());
    }
    Ok(())
}

#[test]
fn switching_journal_backend_preserves_foreign_recovery_decisions() -> Result<()> {
    use dbreeze::{Net8Configuration, StorageMode};
    use std::sync::RwLock;
    let dir = path();
    drop(DBreezeEngine::open(&dir)?);
    let value = b"<ArrayOfString><string>other</string></ArrayOfString>";
    {
        let mut table = journal_table(&dir)?;
        table.add(&5u64.to_be_bytes(), Some(value), false)?;
        table.commit()?;
    }
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        dbreeze_data_folder_name: Some(dir.clone()),
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    config.write().unwrap().storage = StorageMode::Disk as i32;
    assert!(Standalone::new(&db).is_err());
    let table = journal_table(&dir)?;
    assert_eq!(
        table
            .get_key(&5u64.to_be_bytes(), true, true)?
            .get_full_value(true)?
            .unwrap(),
        value
    );
    Ok(())
}

#[test]
fn recovery_requires_a_redirect_and_exclusive_access_to_persistent_tables() -> Result<()> {
    use dbreeze::Net8Configuration;
    use std::sync::RwLock;
    let dir = path();
    std::fs::create_dir_all(&dir)?;
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        dbreeze_data_folder_name: Some(dir.clone()),
        alternative_tables_locations: Some(vec![("a".into(), Some(dir.clone()))]),
        backup: dbreeze::backup::Backup::new(dir.join("backup"))?,
        ..Default::default()
    }));
    let mut db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    assert!(Standalone::recover_standalone_net8(&mut db).is_err());
    assert!(Standalone::recover_in_order_net8(&mut db).is_err());
    config.write().unwrap().storage = 0;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("a", 1, 21)?;
        tx.commit()?;
    }
    let marker = dir.join("_DBreezeTranJrnl");
    assert!(dir.join("10000001").is_file());
    assert!(!marker.exists());
    assert!(Standalone::recover_standalone_net8(&mut db).is_err());
    assert!(Standalone::recover_in_order_net8(&mut db).is_err());
    assert!(!marker.exists());
    assert!(db.is_operable());
    assert_eq!(
        db.get_transaction()?.select::<i32, i32>("a", 1)?.value()?,
        Some(21)
    );
    Ok(())
}

#[test]
fn ordered_remote_recovery_needs_a_connected_owner_and_a_separate_target() -> Result<()> {
    use dbreeze::{
        DBreezeRemoteEngine, Net8Configuration,
        remote::{Remote, RemoteTablesHandler},
        utils::FieldError,
    };
    use std::sync::RwLock;
    let dir = path();
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: 2,
        dbreeze_data_folder_name: Some("db".into()),
        ri_communicator: Some(Remote(Arc::new(RemoteTablesHandler::new(&dir)?))),
        ..Default::default()
    }));
    let mut db = DBreezeRemoteEngine::new_net8(Some(config.clone()))?;
    let err = Standalone::recover_remote_in_order_net8(&mut db)
        .err()
        .unwrap();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
    assert!(!dir.join("db/_DBreezeTranJrnl").exists());
    drop(db.get_transaction()?);
    let err = Standalone::recover_remote_in_order_net8(&mut db)
        .err()
        .unwrap();
    assert_eq!(err.to_string(), "recovery requires a redirected journal");
    let other = path();
    let original = config
        .write()
        .unwrap()
        .ri_communicator
        .replace(Remote(Arc::new(RemoteTablesHandler::new(&other)?)));
    drop(Standalone::recover_remote_in_order_net8(&mut db)?);
    assert_eq!(
        std::fs::metadata(other.join("db/_DBreezeTranJrnl"))?.len(),
        64
    );
    config.write().unwrap().ri_communicator = original;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, 12)?;
    tx.insert("b", 1, 13)?;
    tx.commit()?;
    assert!(db.is_operable());
    Ok(())
}

#[test]
fn ordered_constructor_recovery_clears_only_the_valid_prefix_and_can_retry() -> Result<()> {
    use dbreeze::{
        Net8Configuration,
        exceptions::{DBreezeErrorCode, DBreezeException},
    };
    use std::{fs, sync::RwLock};
    for ordered in [false, true] {
        let dir = path();
        fs::create_dir_all(&dir)?;
        let fresh = || -> Result<DBreezeEngine> {
            let config = Arc::new(RwLock::new(Net8Configuration {
                storage: 1,
                dbreeze_data_folder_name: Some(dir.clone()),
                ..Default::default()
            }));
            let db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["a", "b"])?;
                tx.insert("a", 1, 21)?;
                tx.insert("b", 1, 22)?;
                tx.commit()?;
            }
            config.write().unwrap().storage = 0;
            Ok(db)
        };
        let mut db = fresh()?;
        let active = ((1u64 << 63) | 9).to_be_bytes();
        let clear = (1u64 << 63).to_be_bytes();
        let first = dir.join("10000001.rhp");
        let second = dir.join("10000002.rhp");
        for id in ["10000001", "10000002"] {
            fs::write(dir.join(id), [0; 64])?;
            fs::write(dir.join(format!("{id}.rhp")), active)?;
        }
        {
            let mut j = journal_table(&dir)?;
            // Write the malformed decision first, but under the larger key.
            j.add(
                &2u64.to_be_bytes(),
                Some(b"<ArrayOfString><string>b</string><x/></ArrayOfString>"),
                false,
            )?;
            j.add(&1u64.to_be_bytes(), Some(b"<string>a</string>"), false)?;
            j.commit()?;
        }
        let journal = dir.join("_DBreezeTranJrnl");
        let original = fs::read(&journal)?;
        let error = if ordered {
            Standalone::recover_in_order_net8(&mut db)
        } else {
            Standalone::recover_standalone_net8(&mut db)
        }
        .err()
        .unwrap();
        assert_eq!(
            DBreezeException::from_io(&error).unwrap().code,
            DBreezeErrorCode::CleanRollbackFiles
        );
        assert!(!db.is_operable());
        assert_eq!(fs::read(&journal)?, original);
        assert_eq!(fs::read(&first)?, if ordered { clear } else { active });
        assert_eq!(fs::read(&second)?, active);
        drop(db);
        {
            let mut j = journal_table(&dir)?;
            assert_eq!(j.count(true), 2);
            j.add(&2u64.to_be_bytes(), Some(b"<string>b</string>"), false)?;
            j.commit()?;
        }
        let mut db = fresh()?;
        drop(Standalone::recover_in_order_net8(&mut db)?);
        assert_eq!(fs::read(first)?, clear);
        assert_eq!(fs::read(second)?, clear);
        assert_eq!(journal_table(&dir)?.count(true), 0);
    }
    Ok(())
}

#[test]
fn redirected_recovery_checks_all_roots_before_clearing_either_decision() -> Result<()> {
    use dbreeze::{
        Net8Configuration,
        exceptions::{DBreezeErrorCode, DBreezeException},
    };
    use std::{fs, sync::RwLock};
    let dir = path();
    fs::create_dir_all(&dir)?;
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        dbreeze_data_folder_name: Some(dir.clone()),
        ..Default::default()
    }));
    let mut db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        tx.insert("a", 1, 21)?;
        tx.insert("b", 1, 22)?;
        tx.commit()?;
    }
    config.write().unwrap().storage = 0;
    {
        let mut journal = journal_table(&dir)?;
        journal.add(&1u64.to_be_bytes(), Some(b"<string>a</string>"), false)?;
        journal.add(&2u64.to_be_bytes(), Some(b"<string>b</string>"), false)?;
        journal.commit()?;
    }
    let marker = dir.join("_DBreezeTranJrnl");
    let original = fs::read(&marker)?;
    // Only the first participant is present. No helper may be cleared,
    // regardless of the order in which the two names are resolved.
    let mut first = LTrie::new(StorageLayer::new(
        dir.join("10000001"),
        TrieSettings::default(),
        Configuration {
            folder: Some(dir.clone()),
            ..Default::default()
        },
    )?)?;
    first.add(b"k", Some(b"committed"), false)?;
    first.commit()?;
    drop(first);
    let helper = dir.join("10000001.rhp");
    let len = fs::metadata(dir.join("10000001.rol"))?.len();
    assert!(len > 0);
    let prepared = (len | (1 << 63)).to_be_bytes();
    fs::write(&helper, prepared)?;
    let err = Standalone::recover_standalone_net8(&mut db).err().unwrap();
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        DBreezeErrorCode::CleanRollbackFiles
    );
    assert_eq!(
        db.db_is_operable_reason(),
        "TransactionsCoordinator.RestoreNotFinishedTransaction"
    );
    assert!(db.get_transaction().is_err());
    assert_eq!(fs::read(marker)?, original);
    assert_eq!(fs::read(helper)?, prepared);
    assert!(!dir.join("10000002").exists());
    assert_eq!(journal_table(&dir)?.count(true), 2);
    Ok(())
}

#[test]
fn remote_recovery_negotiates_once_and_never_retries_an_ambiguous_open() -> Result<()> {
    use dbreeze::remote::{Communicator, Remote, RemoteTablesHandler};
    use std::fs;
    struct Link {
        server: Arc<RemoteTablesHandler>,
        mode: &'static str,
        calls: Mutex<Vec<u8>>,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if packet == [1, 13] {
                self.calls.lock().unwrap().push(0);
                return match self.mode {
                    "legacy" => Ok(vec![255]),
                    "ambiguous" => Ok(vec![1]),
                    "lost" => Err(Error::other("no response")),
                    _ => self.server.send(packet),
                };
            }
            if matches!(packet[1], 1 | 13 | 14) && packet[6..].starts_with(b"tenant/1000000") {
                self.calls.lock().unwrap().push(packet[1]);
                match (self.mode, packet[1]) {
                    ("reject-check", 13) | ("reject-open", 14) => return Ok(vec![255]),
                    ("lost-open", 14) => {
                        // The server accepted the request. The transport is
                        // torn down before the client receives an ID.
                        self.server.connection().send(packet)?;
                        return Err(Error::other("lost open"));
                    }
                    _ => {}
                }
            }
            self.server.send(packet)
        }
    }
    for (mode, expected) in [
        ("modern", &[0, 13, 13, 14, 14][..]),
        ("legacy", &[0, 1, 1, 1, 1]),
        ("ambiguous", &[0]),
        ("lost", &[0]),
        ("reject-check", &[0, 13]),
        ("reject-open", &[0, 13, 13, 14]),
        ("lost-open", &[0, 13, 13, 14]),
    ] {
        let root = path();
        let dir = root.join("tenant");
        {
            let db = DBreezeEngine::open(&dir)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["a", "b"])?;
            tx.insert("a", 1, 7)?;
            tx.insert("b", 1, 8)?;
            tx.commit()?;
        }
        {
            let mut journal = journal_table(&dir)?;
            journal.add(
                &1u64.to_be_bytes(),
                Some(b"<string>a</string><string>b</string>"),
                false,
            )?;
            journal.commit()?;
        }
        let helpers = ["10000001.rhp", "10000002.rhp"].map(|name| dir.join(name));
        let prepared = ((1u64 << 63) | 9).to_be_bytes();
        for file in &helpers {
            fs::write(file, prepared)?;
        }
        let marker = dir.join("_DBreezeTranJrnl");
        let before = fs::read(&marker)?;
        let link = Arc::new(Link {
            server: Arc::new(RemoteTablesHandler::new(&root)?),
            mode,
            calls: Mutex::default(),
        });
        let open = |remote: Remote| {
            DBreezeEngine::with_config(Configuration {
                folder: Some("tenant".into()),
                remote: Some(remote),
                ..Default::default()
            })
        };
        let result = open(Remote(link.clone()));
        assert_eq!(*link.calls.lock().unwrap(), expected, "{mode}");
        let db = if matches!(mode, "modern" | "legacy") {
            result?
        } else {
            assert!(result.is_err(), "{mode}");
            assert_eq!(fs::read(&marker)?, before);
            for file in &helpers {
                assert_eq!(fs::read(file)?, prepared);
            }
            open(Remote(link.server.clone()))?
        };
        let tx = db.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("a", 1)?.value()?, Some(7));
        assert_eq!(tx.select::<i32, i32>("b", 1)?.value()?, Some(8));
    }
    Ok(())
}

#[test]
fn redirected_recovery_keeps_its_route_across_transport_callbacks() -> Result<()> {
    use dbreeze::{
        Net8Configuration,
        remote::{Communicator, Remote, RemoteTablesHandler},
    };
    use std::sync::{RwLock, Weak};
    struct Link {
        config: Weak<RwLock<Net8Configuration>>,
        server: RemoteTablesHandler,
        paths: Mutex<Vec<String>>,
        journal_id: Mutex<Option<[u8; 8]>>,
    }
    impl Communicator for Link {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            if matches!(packet[1], 1 | 14) {
                let config = self.config.upgrade().unwrap();
                let mut settings = config.try_write().expect("lock held during remote open");
                settings.storage = 1;
                settings.ri_communicator = None;
                settings.alternative_tables_locations = None;
                let path = String::from_utf8(packet[6..].to_vec()).unwrap();
                let reply = self.server.parse_protocol(packet);
                if path == "tenant/_DBreezeTranJrnl" {
                    let id = reply[1..9].try_into().unwrap();
                    assert!(self.journal_id.lock().unwrap().replace(id).is_none());
                }
                self.paths.lock().unwrap().push(path);
                return Ok(reply);
            }
            if packet[1] == 3 {
                let id = self.journal_id.lock().unwrap().take().unwrap();
                assert_eq!(packet[2..10], id);
            }
            Ok(self.server.parse_protocol(packet))
        }
    }
    let root = path();
    let dir = root.join("tenant");
    {
        let owner = DBreezeEngine::open(&dir)?;
        let mut tx = owner.get_transaction()?;
        tx.insert("a", 1, 77)?;
        tx.commit()?;
    }
    {
        let mut journal = journal_table(&dir)?;
        journal.add(&1u64.to_be_bytes(), Some(b"<string>a</string>"), false)?;
        journal.commit()?;
    }
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: 1,
        dbreeze_data_folder_name: Some("tenant".into()),
        ..Default::default()
    }));
    let mut db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("a", 1, 21)?;
        tx.commit()?;
    }
    let link = Arc::new(Link {
        config: Arc::downgrade(&config),
        server: RemoteTablesHandler::new(&root)?,
        paths: Mutex::default(),
        journal_id: Mutex::default(),
    });
    {
        let mut settings = config.write().unwrap();
        settings.storage = 2;
        settings.ri_communicator = Some(Remote(link.clone()));
    }
    let journal = Standalone::recover_standalone_net8(&mut db)?;
    // RISR deletes the journal via its initial ID and opens it once more.
    let file = "tenant/_DBreezeTranJrnl";
    assert_eq!(*link.paths.lock().unwrap(), [file, "tenant/10000001", file]);
    assert_eq!(journal.get_transaction_number(), 1);
    journal.add_callback(1, "a".into(), || Ok(()))?;
    journal.finish_transaction(1)?;
    drop(journal);
    assert_eq!(journal_table(&dir)?.count(true), 0);
    assert_eq!(
        db.get_transaction()?.select::<i32, i32>("a", 1)?.value()?,
        Some(21)
    );
    let owner = DBreezeEngine::open(&dir)?;
    assert_eq!(
        owner
            .get_transaction()?
            .select::<i32, i32>("a", 1)?
            .value()?,
        Some(77)
    );
    Ok(())
}
