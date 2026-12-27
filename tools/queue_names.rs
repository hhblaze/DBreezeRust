//! V2-002. Run only on fresh databases under .artifacts via queue-names.ps1.
use dbreeze::{
    Configuration, DBreezeEngine, Result, Scan, TableSource, text_search::WabiStreamCrypto,
    utils::BytesProcessing,
};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

fn check_document(db: &DBreezeEngine, pending: bool) -> Result<()> {
    assert!(!db.scheme().if_user_table_exists("moved")?);
    let t = db.get_transaction()?;
    assert_eq!(t.select_table("s", 1u8, 0)?.select::<i32>([7u8])?, Some(1));
    assert_eq!(
        t.select_table("s", 2u8, 0)?.select::<Vec<u8>>(1i32)?,
        Some(vec![7])
    );
    let lists = t.select_table("s", 3u8, 0)?;
    assert_eq!(lists.count(), 1);
    assert!(
        lists
            .select::<Vec<u8>>([128, 0, 0, 1, u8::from(pending)])?
            .is_some()
    );
    let hits = t
        .text_search("s", "", "green", true)?
        .document_ids()
        .collect::<Vec<_>>();
    assert_eq!(hits, if pending { vec![] } else { vec![vec![7u8]] });
    Ok(())
}

fn rows(db: &DBreezeEngine) -> Result<String> {
    let hex = BytesProcessing::to_hex;
    let mut rows = "-".to_owned();
    if db.scheme().if_user_table_exists("s")? {
        let t = db.get_transaction()?;
        let mut fields = Vec::new();
        for row in t.select_forward::<Vec<u8>, Vec<u8>>("s")? {
            let row = row?;
            let value = row.value()?.unwrap();
            let text = if value == [0; 64] {
                "zero".to_owned()
            } else {
                hex(&value)
            };
            fields.push(format!("{}={text}", hex(&row.key)));
        }
        rows = format!("{}:{}", t.count("s")?, fields.join(","));
    }
    let mut moved = "-".to_owned();
    if db.scheme().if_user_table_exists("moved")? {
        let tx = db.get_transaction()?;
        let markers = tx
            .select_table("moved", 3u8, 0)?
            .scan::<Vec<u8>, Vec<u8>>(Scan::default())
            .map(|r| r.map(|row| hex(&row.key)))
            .collect::<Result<Vec<_>>>()?;
        let hits = tx
            .text_search("moved", "", "green", true)?
            .document_ids()
            .map(|id| hex(&id))
            .collect::<Vec<_>>();
        moved = format!("{}/{}", markers.join(","), hits.join(","));
    }
    Ok(format!("{rows} {moved}"))
}

fn put(db: &DBreezeEngine, name: &str) -> Result<()> {
    let mut t = db.get_transaction()?;
    t.insert(name, 3u8, vec![10u8, 20, 30])?;
    t.insert(name, 10u8, vec![21u8, 22])?;
    t.insert(name, 20u8, vec![23u8, 24, 25, 26])?;
    t.insert(name, 99u8, vec![1u8, 2, 3])?;
    t.commit()
}

fn legacy_queue(path: &Path, seed: bool) -> Result<()> {
    use dbreeze::{
        liana_trie::LTrie,
        storage::{StorageLayer, TrieSettings},
        utils::biser::{Compression, SetMap, encode_sets},
    };
    let config = Configuration {
        folder: Some(path.to_owned()),
        ..Default::default()
    };
    let file = path.join("_DBreezeTextIndexer");
    assert!(seed || file.exists());
    let mut trie = LTrie::new(StorageLayer::new(file, TrieSettings::default(), config)?)?;
    if seed {
        for (n, names) in [
            (1u64, vec!["held", "s"]),
            (2, vec!["gone"]),
            (3, vec!["forward"]),
            (4, vec!["marker"]),
            (5, vec!["short10"]),
            (6, vec!["short20"]),
            (7, vec!["same"]),
        ] {
            let item: SetMap = names
                .into_iter()
                .map(|name| (name.into(), [1].into()))
                .collect();
            let key = (n ^ (1u64 << 63)).to_be_bytes();
            trie.add(
                &key,
                encode_sets(&item, Compression::NoCompression)?.as_deref(),
                false,
            )?;
        }
        trie.commit()?;
    } else {
        for row in trie.iterate(Scan::default()) {
            let row = row?;
            println!(
                "{}={}",
                BytesProcessing::to_hex(&row.key),
                BytesProcessing::to_hex(&row.get_full_value(true)?.unwrap())
            );
        }
    }
    Ok(())
}

fn visit_legacy(db: &DBreezeEngine, word: &str) -> Result<()> {
    assert!(db.wait_for_text_indexing().is_err());
    assert_eq!(db.pending_index_tasks()?, 6);
    assert!(!db.scheme().if_user_table_exists("gone")?);
    assert!(db.scheme().rename_table("same", "gone").is_err());
    assert!(db.scheme().delete_table("held").is_err());
    assert!(db.scheme().delete_table("s").is_err());
    for name in ["forward", "marker", "short10", "short20"] {
        assert!(db.scheme().delete_table(name).is_err());
    }
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_deferred("healthy", &[42], "", word)?;
        tx.commit()?;
    }
    assert!(db.wait_for_text_indexing().is_err());
    {
        let tx = db.get_transaction()?;
        for (name, slot) in [("short10", 10u8), ("short20", 20)] {
            assert_eq!(
                tx.select::<_, Vec<u8>>(name, slot)?.value()?,
                Some(vec![slot; 63])
            );
            assert_eq!(
                tx.select_table(name, 3u8, 0)?
                    .select::<Vec<u8>>([128, 0, 0, 1, 1])?,
                Some(vec![9])
            );
        }
        for (name, token, id) in [
            ("healthy", word, 42),
            ("held", "amber", 90),
            ("same", "local", 91),
        ] {
            assert!(
                tx.text_search(name, "", token, true)?
                    .document_ids()
                    .eq([vec![id]])
            );
        }
    }
    println!("legacy {} {word} {}", db.pending_index_tasks()?, rows(db)?);
    Ok(())
}

fn replace(db: &DBreezeEngine, op: &str, home: &Path) -> Result<()> {
    match op {
        "clear" | "recreate" => {
            let mut t = db.get_transaction()?;
            t.remove_all_keys_net8(Some("s"), op == "recreate")?;
            return t.commit();
        }
        "remove" | "reuse" => db.scheme().delete_table("s")?,
        "rename" | "move-reuse" => db.scheme().rename_table("s", "moved")?,
        "restore" | "file" | "replace" => {
            let path;
            let source = if op == "file" {
                let donor = DBreezeEngine::open(home.join("external"))?;
                if !donor.scheme().if_user_table_exists("donor")? {
                    put(&donor, "donor")?;
                }
                path = donor
                    .scheme()
                    .get_table_path_from_table_name("donor")?
                    .unwrap();
                TableSource::File(&path)
            } else {
                if !db.scheme().if_user_table_exists("donor")? {
                    put(db, "donor")?;
                }
                if op == "replace" {
                    db.scheme().rename_table("donor", "s")?;
                    return Ok(());
                }
                TableSource::Table("donor")
            };
            let mut t = db.get_transaction()?;
            t.synchronize_tables(&["s", "donor"])?;
            t.restore_table_from_the_other_file("s", source)?;
            return t.commit();
        }
        _ => panic!("unknown operation"),
    }
    if matches!(op, "reuse" | "move-reuse") {
        put(db, "s")?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, op, timing, encryption, home] = args.as_slice() else {
        panic!("expected mode, operation, timing, encryption and home")
    };
    let home = Path::new(home);
    let path = home.join("db");
    let cipher = Arc::new(WabiStreamCrypto::new(
        &(0..32).collect::<Vec<u8>>(),
        [255; 16],
    )?);
    let open = |encrypted| {
        DBreezeEngine::with_config(Configuration {
            folder: Some(path.clone()),
            encrypt_new_text_tables: encrypted,
            text_encryptor: Some(cipher.clone()),
            ..Default::default()
        })
    };
    match mode.as_str() {
        "legacy-seed" => {
            assert!(!home.exists());
            {
                let db = open(encryption == "encrypted")?;
                put(&db, "s")?;
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&[
                    "held", "same", "forward", "marker", "short10", "short20",
                ])?;
                tx.text_insert("held", &[90], "", "amber")?;
                tx.text_insert("same", &[91], "", "local")?;
                for name in ["forward", "marker", "short10", "short20"] {
                    let id = if name == "forward" { 2i32 } else { 1 };
                    tx.insert_table(name, 1u8, 0)?.insert([7u8], id)?;
                    tx.insert_table(name, 2u8, 0)?.insert(1i32, vec![7u8])?;
                    if name != "marker" {
                        tx.insert_table(name, 3u8, 0)?
                            .insert([128, 0, 0, 1, 1], vec![9u8])?;
                    }
                    if name.starts_with("short") {
                        let slot = if name == "short10" { 10u8 } else { 20 };
                        tx.insert(name, slot, vec![slot; 63])?;
                    }
                }
                tx.commit()?;
            }
            return legacy_queue(&path, true);
        }
        "legacy-raw" => return legacy_queue(&path, false),
        "legacy-visit" => {
            assert!(path.is_dir());
            return visit_legacy(&open(encryption == "encrypted")?, op);
        }
        _ => {}
    }
    let write = matches!(mode.as_str(), "live" | "exit");
    if write {
        assert!(!home.exists());
        let seed = open(true)?;
        let mut t = seed.get_transaction()?;
        t.text_insert("other", &[2], "", "warmseed")?;
        t.commit()?;
    } else {
        assert!(path.is_dir() && matches!(mode.as_str(), "read" | "retry"));
    }
    let db = open(encryption == "encrypted")?;
    if write {
        let gate = Arc::new(Mutex::new(()));
        let _hold = gate.lock().unwrap();
        let other = gate.clone();
        db.set_background_tasks_external_notifier(Some(Arc::new(move |event, _| {
            if event == "TextDefferedIndexingHasStarted" {
                drop(other.lock().unwrap());
            }
        })))?;
        for (table, id, word, deferred) in [
            ("other", 1, "sentinel", true),
            ("s", 7, "green", timing == "queue"),
        ] {
            let mut t = db.get_transaction()?;
            if deferred {
                t.text_insert_deferred(table, &[id], "", word)?;
            } else {
                t.text_insert(table, &[id], "", word)?;
            }
            t.commit()?;
        }
        if timing == "queue" {
            use dbreeze::{
                exceptions::{DBreezeErrorCode as Code, DBreezeException},
                utils::FieldError,
            };
            let err = replace(&db, op, home).unwrap_err();
            match op.as_str() {
                "remove" | "reuse" => assert_eq!(
                    DBreezeException::from_io(&err).unwrap().code,
                    Code::SchemeDeleteTable
                ),
                "rename" | "move-reuse" | "replace" => assert_eq!(
                    DBreezeException::from_io(&err).unwrap().code,
                    Code::SchemeRenameTable
                ),
                _ => assert_eq!(
                    FieldError::from_io(&err),
                    Some(FieldError::InvalidOperation)
                ),
            }
            check_document(&db, true)?;
            println!("before {} refused 8000000101", db.pending_index_tasks()?);
        } else {
            replace(&db, op, home)?;
            println!("before {} {}", db.pending_index_tasks()?, rows(&db)?);
        }
        if mode == "exit" {
            std::io::Write::flush(&mut std::io::stdout())?;
            std::process::exit(86);
        }
    }
    db.wait_for_text_indexing()?;
    if timing == "queue" && matches!(mode.as_str(), "retry" | "live") {
        check_document(&db, false)?;
        replace(&db, op, home)?;
    }
    {
        let t = db.get_transaction()?;
        assert!(
            t.text_search("other", "", "sentinel", true)?
                .document_ids()
                .eq([vec![1]])
        );
    }
    println!("after {} {}", db.pending_index_tasks()?, rows(&db)?);
    Ok(())
}
