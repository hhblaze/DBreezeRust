use dbreeze::{
    Configuration, DBreezeEngine, Result,
    liana_trie::LTrie,
    storage::{StorageLayer, TrieSettings},
    text_search::{Document, TextOperation, WabiStreamCrypto},
};
use std::sync::{Arc, Mutex};

fn root() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::path::PathBuf::from(".artifacts/test").join(format!(
        "deferred-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
#[test]
fn deferred_metadata_is_shared_at_commit_and_again_when_processing_the_batch() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["alpha", "beta", "quiet"])?;
        t.text_insert_net8(Some("alpha"), Some(b"id"), None, Some("red"), true, 3)?;
        t.text_insert_deferred("beta", b"id", "", "blue")?;
        t.text_remove_all_net8(Some("quiet"), Some(b"id"), true)?;
        t.commit()?;
        let stamp = t.select::<_, i64>("alpha", 4u8)?.value()?.unwrap();
        for table in ["alpha", "beta", "quiet"] {
            assert_eq!(t.select::<_, i64>(table, 4u8)?.value()?, Some(stamp));
            assert_eq!(t.select::<_, u32>(table, 11i32)?.value()?, Some(1));
            assert_eq!(t.select::<_, u32>(table, 12i32)?.value()?, Some(0));
        }
        assert_eq!(db.pending_index_tasks()?, 1);
    }
    db.wait_for_text_indexing()?;
    let t = db.get_transaction()?;
    let stamp = t.select::<_, i64>("alpha", 4u8)?.value()?.unwrap();
    assert_eq!(t.select::<_, i64>("beta", 4u8)?.value()?, Some(stamp));
    for table in ["alpha", "beta"] {
        assert_eq!(t.select::<_, u32>(table, 12i32)?.value()?, Some(1));
    }
    assert_eq!(t.select::<_, u32>("quiet", 12i32)?.value()?, Some(0));
    Ok(())
}

#[test]
fn notifications_visibility_and_rollback() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    db.set_background_tasks_external_notifier(Some(Arc::new(move |name, e| {
        output.lock().unwrap().push((name.to_owned(), e.is_some()));
    })))?;
    {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["text", "other"])?;
        t.text_insert_deferred("text", &[1], "dbreeze", "apple")?;
        t.text_insert_deferred("other", &[9], "", "pear")?;
        t.rollback();
        assert_eq!(db.pending_index_tasks()?, 0);
        t.text_insert_deferred("text", &[1], "dbreeze", "apple")?;
        t.text_insert_deferred("other", &[9], "", "pear")?;
        t.text_insert("text", &[2], "", "sync")?;
        t.commit()?;
        assert_eq!(db.pending_index_tasks()?, 1);
        assert!(t.text_get_searchables("text", &[1])?.is_empty());
        assert!(t.text_get_searchables("text", &[2])?.contains("sync"));
        assert!(db.wait_for_text_indexing().is_err());
    }
    db.wait_for_text_indexing()?;
    assert_eq!(db.pending_index_tasks()?, 0);
    assert_eq!(
        *events.lock().unwrap(),
        [
            ("TextDefferedIndexingHasStarted".to_owned(), false),
            ("TextDefferedIndexingHasFinished".to_owned(), false)
        ]
    );
    let t = db.get_transaction()?;
    assert!(t.text_get_searchables("text", &[1])?.contains("breeze"));
    assert!(t.text_get_searchables("other", &[9])?.contains("pear"));
    Ok(())
}

#[test]
fn encrypted_appends_removals_and_reopen() -> Result<()> {
    let config = Configuration {
        folder: Some(root()),
        encrypt_new_text_tables: true,
        text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[1; 32], [2; 16])?)),
        ..Default::default()
    };
    {
        let e = DBreezeEngine::with_config(config.clone())?;
        {
            let mut t = e.get_transaction()?;
            t.text_insert_deferred("txt", &[1], "", "apple kiwi")?;
            t.text_insert_deferred("txt", &[2], "", "pear")?;
            t.text_insert_deferred("txt", &[3], "", "plum")?;
            t.commit()?;
        }
        e.wait_for_text_indexing()?;
        {
            let mut t = e.get_transaction()?;
            t.text_remove_deferred("txt", &[1], "apple")?;
            t.text_append_deferred("txt", &[2], "", "plum")?;
            t.text_stage_deferred(
                "txt",
                Document {
                    op: TextOperation::RemoveAll,
                    ..Document::new(&[3], "", "")
                },
            )?;
            t.commit()?;
        }
        e.wait_for_text_indexing()?;
    }
    let e = DBreezeEngine::with_config(config)?;
    e.wait_for_text_indexing()?;
    let t = e.get_transaction()?;
    assert_eq!(
        t.text_get_searchables("txt", &[1])?
            .into_iter()
            .collect::<Vec<_>>(),
        ["kiwi"]
    );
    assert_eq!(
        t.text_get_searchables("txt", &[2])?
            .into_iter()
            .collect::<Vec<_>>(),
        ["pear", "plum"]
    );
    assert!(t.text_get_searchables("txt", &[3])?.is_empty());
    assert_eq!(
        t.text_search("txt", "", "plum", false)?
            .document_ids()
            .collect::<Vec<_>>(),
        [&[2u8][..]]
    );
    Ok(())
}

#[test]
fn repeated_commit_across_batch_limit_and_replaced_pending_update() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    {
        let mut t = e.get_transaction()?;
        for id in 1..=24 {
            t.text_insert_deferred("t", &[id], "", "old")?;
            t.commit()?;
        }
        assert_eq!(e.pending_index_tasks()?, 24);
        t.text_insert_deferred("t", &[1], "", "latest")?;
        t.text_insert("t", &[2], "", "immediate")?;
        t.commit()?;
        assert_eq!(e.pending_index_tasks()?, 25);
        assert!(t.text_get_searchables("t", &[2])?.contains("immediate"));
        assert!(t.text_get_searchables("t", &[1])?.is_empty());
        t.text_insert_deferred("t", &[1], "", "discarded")?;
        t.rollback();
        assert_eq!(e.pending_index_tasks()?, 25);
    }
    e.wait_for_text_indexing()?;
    let t = e.get_transaction()?;
    assert_eq!(
        t.text_search("t", "", "old", false)?.document_ids().count(),
        22
    );
    assert!(t.text_get_searchables("t", &[1])?.contains("latest"));
    assert!(t.text_get_searchables("t", &[2])?.contains("immediate"));
    assert_eq!(e.pending_index_tasks()?, 0);
    Ok(())
}

#[test]
fn queue_replay_is_limited_to_explicit_names_even_within_one_job() -> Result<()> {
    assert!(DBreezeEngine::with_text_queue_replay_net8(Configuration::default(), &[]).is_err());
    assert!(DBreezeEngine::with_text_queue_replay_net8(Configuration::default(), &[""]).is_err());
    let db = DBreezeEngine::with_text_queue_replay_net8(Configuration::default(), &["log"])?;
    {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["log", "logs"])?;
        for name in ["log", "logs"] {
            t.text_insert_net8(Some(name), Some(&[1]), None, Some("blue"), true, 3)?;
            t.text_insert_net8(Some(name), Some(&[1]), None, Some("green"), false, 3)?;
            t.text_insert_net8(Some(name), Some(&[2]), None, Some("yellow"), true, 3)?;
        }
        t.commit()?;
        assert_eq!(db.pending_index_tasks()?, 1);
        for name in ["log", "logs"] {
            assert!(t.text_get_searchables(name, &[1])?.contains("green"));
            assert!(t.text_get_searchables(name, &[2])?.is_empty());
        }
    }
    db.wait_for_text_indexing()?;
    assert_eq!(db.pending_index_tasks()?, 0);
    let t = db.get_transaction()?;
    for (name, preserved) in [("log", false), ("logs", true)] {
        assert_eq!(
            t.text_get_searchables(name, &[1])?.contains("green"),
            preserved
        );
        assert_eq!(
            t.text_search(name, "", "green", false)?
                .document_ids()
                .count(),
            usize::from(preserved)
        );
        assert!(t.text_get_searchables(name, &[2])?.contains("yellow"));
    }
    Ok(())
}

#[test]
fn only_explicit_queue_replay_retains_cancelled_ids_after_net8_rollback() -> Result<()> {
    for mode in ["net8", "native", "drop", "default"] {
        let db = if mode == "default" {
            DBreezeEngine::memory()?
        } else {
            DBreezeEngine::with_text_queue_replay_net8(Configuration::default(), &["s"])?
        };
        {
            let mut t = db.get_transaction()?;
            t.text_insert("s", &[1], "", "red alpha")?;
            t.commit()?;
        }
        {
            let mut t = db.get_transaction()?;
            t.text_insert_net8(Some("s"), Some(&[1]), None, Some("blue"), true, 3)?;
            if mode == "native" {
                t.rollback()
            } else {
                t.rollback_net8()?
            }
            if mode != "drop" {
                t.commit()?;
                assert_eq!(db.pending_index_tasks()?, u64::from(mode == "net8"));
                assert!(t.text_get_searchables("s", &[1])?.contains("red"));
                t.commit()?;
                assert_eq!(db.pending_index_tasks()?, u64::from(mode == "net8"));
            }
        }
        db.wait_for_text_indexing()?;
        let t = db.get_transaction()?;
        let words = t.text_get_searchables("s", &[1])?;
        if mode == "net8" {
            assert!(words.is_empty());
        } else {
            assert!(words.contains("red") && words.contains("alpha"));
        }
    }
    Ok(())
}

#[test]
fn concurrent_disjoint_documents_use_one_worker() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    std::thread::scope(|scope| {
        for id in 1..=8 {
            let engine = &db;
            scope.spawn(move || {
                let mut tx = engine.get_transaction().unwrap();
                tx.text_insert_deferred("shared", &[id], "", "shared")
                    .unwrap();
                tx.commit().unwrap();
            });
        }
    });
    db.wait_for_text_indexing()?;
    let tx = db.get_transaction()?;
    assert_eq!(
        tx.text_search("shared", "", "shared", false)?
            .document_ids()
            .count(),
        8
    );
    Ok(())
}

#[test]
fn malformed_queue_reports_failure_and_is_retained() -> Result<()> {
    let db = root();
    let config = Configuration {
        folder: Some(db.clone()),
        ..Default::default()
    };
    {
        let db = DBreezeEngine::with_config(config.clone())?;
        let mut tx = db.get_transaction()?;
        tx.insert("existing", 1, 42)?;
        tx.commit()?;
    }
    {
        let path = db.join("_DBreezeTextIndexer");
        let s = StorageLayer::new(path, TrieSettings::default(), config.clone())?;
        let mut trie = LTrie::new(s)?;
        trie.add(&[128; 8], Some(&[255]), false)?;
        trie.commit()?;
    }
    for _ in 0..2 {
        let e = DBreezeEngine::with_config(config.clone())?;
        assert!(e.wait_for_text_indexing().is_err());
        assert_eq!(e.pending_index_tasks()?, 1);
        assert!(e.scheme().delete_table("existing").is_err());
        assert!(e.scheme().rename_table("existing", "fresh").is_err());
        {
            let mut tx = e.get_transaction()?;
            assert!(tx.remove_all_keys("existing").is_err());
            assert!(tx.remove_all_keys_with_recreation("existing").is_err());
            assert_eq!(tx.select::<i32, i32>("existing", 1)?.value()?, Some(42));
            assert!(tx.insert("fresh", 1, 1).is_err());
        }
        assert!(!e.scheme().if_user_table_exists("fresh")?);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sender = events.clone();
        e.set_background_tasks_external_notifier(Some(Arc::new(move |name, error| {
            sender
                .lock()
                .unwrap()
                .push((name.to_owned(), error.is_some()));
        })))?;
        e.resume_text_indexing()?;
        assert!(e.wait_for_text_indexing().is_err());
        assert_eq!(
            events.lock().unwrap()[1],
            ("TextDefferedIndexingHasFailed".to_owned(), true)
        );
        assert_eq!(e.pending_index_tasks()?, 1);
    }
    Ok(())
}
#[test]
fn empty_large_queue_is_recreated_on_startup() -> Result<()> {
    let db = root();
    let path = db.join("_DBreezeTextIndexer");
    {
        let engine = DBreezeEngine::open(&db)?;
        assert_eq!(engine.pending_index_tasks()?, 0);
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_len(100_001)?;
    {
        let engine = DBreezeEngine::open(&db)?;
        assert_eq!(engine.pending_index_tasks()?, 0);
    }
    assert_eq!(path.metadata()?.len(), 64);
    Ok(())
}

#[test]
fn clear_refuses_local_edits_without_losing_the_transaction() -> Result<()> {
    for recreated in [false, true] {
        for immediate in [false, true] {
            for deferred in [false, true] {
                let db = DBreezeEngine::memory()?;
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["s", "other"])?;
                    tx.text_insert("s", &[1], "", "red")?;
                    tx.commit()?;
                    if immediate {
                        tx.text_insert_net8(
                            Some("s"),
                            Some(&[2]),
                            None,
                            Some("green"),
                            deferred,
                            3,
                        )?;
                    } else if deferred {
                        tx.text_insert_deferred("s", &[2], "", "green")?;
                    } else {
                        tx.text_insert("s", &[2], "", "green")?;
                    }
                    let e = tx.remove_all_keys_net8(Some("s"), recreated).unwrap_err();
                    assert_eq!(
                        dbreeze::utils::FieldError::from_io(&e),
                        Some(dbreeze::utils::FieldError::InvalidOperation)
                    );
                    tx.text_insert("other", &[4], "", "peer")?;
                    tx.commit()?;
                    if deferred {
                        assert_eq!(db.pending_index_tasks()?, 1);
                        assert!(tx.remove_all_keys_net8(Some("s"), recreated).is_err());
                    }
                }
                db.wait_for_text_indexing()?;
                let mut tx = db.get_transaction()?;
                for (name, word) in [("s", "red"), ("s", "green"), ("other", "peer")] {
                    assert_eq!(
                        tx.text_search(name, "", word, true)?.document_ids().count(),
                        1
                    );
                }
                tx.remove_all_keys_net8(Some("s"), recreated)?;
                tx.rollback();
                assert_eq!(
                    tx.text_search("s", "", "green", true)?
                        .document_ids()
                        .count(),
                    usize::from(!recreated)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn no_op_edits_allow_clear_and_release_the_cached_handler() -> Result<()> {
    for immediate in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        tx.text_insert("s", &[1], "", "red")?;
        tx.commit()?;
        if immediate {
            tx.text_insert_net8(Some("s"), Some(&[1]), None, Some("red"), true, 3)?;
        } else {
            tx.text_insert_deferred("s", &[1], "", "red")?;
        }
        tx.remove_all_keys("s")?;
        tx.text_insert("s", &[2], "", "blue")?;
        tx.commit()?;
        assert_eq!(db.pending_index_tasks()?, 0);
        assert!(
            tx.text_search("s", "", "blue", true)?
                .document_ids()
                .eq([vec![2]])
        );
        assert_eq!(
            tx.text_search("s", "", "red", true)?.document_ids().count(),
            0
        );
    }
    Ok(())
}

#[test]
fn multiple_rows_keep_the_name_reserved_until_the_last_acknowledgement() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["s", "ordinary"])?;
        for n in 1..=13 {
            tx.text_insert_deferred("s", &[n], "", "green")?;
            tx.commit()?;
        }
        assert_eq!(db.pending_index_tasks()?, 13);
        assert!(tx.remove_all_keys("s").is_err());
        assert!(tx.remove_all_keys_with_recreation("s").is_err());
        tx.insert("ordinary", 3u8, vec![10u8, 20, 30])?;
        tx.commit()?;
    }
    db.wait_for_text_indexing()?;
    assert_eq!(db.pending_index_tasks()?, 0);
    db.scheme().rename_table("s", "moved")?;
    let tx = db.get_transaction()?;
    assert_eq!(
        tx.text_search("moved", "", "green", true)?
            .document_ids()
            .count(),
        13
    );
    assert_eq!(
        tx.select::<_, Vec<u8>>("ordinary", 3u8)?.value()?,
        Some(vec![10, 20, 30])
    );
    Ok(())
}

#[test]
fn unbound_queue_rows_survive_and_do_not_block_independent_tasks() -> Result<()> {
    use dbreeze::utils::biser::{Compression, SetMap, encode_sets};
    let path = root();
    let config = Configuration {
        folder: Some(path.clone()),
        ..Default::default()
    };
    {
        let db = DBreezeEngine::with_config(config.clone())?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["ordinary", "same", "held"])?;
        for (k, v) in [
            (3u8, vec![10u8, 20, 30]),
            (10, vec![21, 22]),
            (20, vec![23, 24, 25, 26]),
            (99, vec![1, 2, 3]),
        ] {
            tx.insert("ordinary", k, v)?;
        }
        tx.text_insert("same", &[92], "", "violet")?;
        tx.text_insert("held", &[93], "", "held")?;
        tx.commit()?;
    }
    {
        let storage = StorageLayer::new(
            path.join("_DBreezeTextIndexer"),
            TrieSettings::default(),
            config.clone(),
        )?;
        let mut trie = LTrie::new(storage)?;
        for (n, names) in [
            (1i64, vec!["ordinary", "held"]),
            (2, vec!["gone"]),
            (3, vec!["same"]),
        ] {
            let item: SetMap = names
                .into_iter()
                .map(|name| (name.into(), [1].into()))
                .collect();
            let key = ((n as u64) ^ (1u64 << 63)).to_be_bytes();
            trie.add(
                &key,
                encode_sets(&item, Compression::NoCompression)?.as_deref(),
                false,
            )?;
        }
        trie.commit()?;
    }
    for word in ["green", "blue"] {
        let db = DBreezeEngine::with_config(config.clone())?;
        assert!(db.wait_for_text_indexing().is_err());
        assert_eq!(db.pending_index_tasks()?, 2);
        assert!(!db.scheme().if_user_table_exists("gone")?);
        assert!(db.scheme().rename_table("same", "gone").is_err());
        assert!(db.scheme().delete_table("held").is_err());
        assert!(db.get_transaction()?.insert("gone", 1, 2).is_err());
        assert!(!db.scheme().if_user_table_exists("gone")?);
        {
            let mut tx = db.get_transaction()?;
            assert_eq!(tx.count("ordinary")?, 4);
            for (k, v) in [
                (3u8, vec![10u8, 20, 30]),
                (10, vec![21, 22]),
                (20, vec![23, 24, 25, 26]),
                (99, vec![1, 2, 3]),
            ] {
                assert_eq!(tx.select::<_, Vec<u8>>("ordinary", k)?.value()?, Some(v));
            }
            assert!(
                tx.text_search("same", "", "violet", true)?
                    .document_ids()
                    .eq([vec![92]])
            );
            tx.text_insert_deferred("healthy", &[42], "", word)?;
            tx.commit()?;
        }
        assert!(db.wait_for_text_indexing().is_err());
        assert_eq!(db.pending_index_tasks()?, 2);
        assert!(
            db.get_transaction()?
                .text_search("healthy", "", word, true)?
                .document_ids()
                .eq([vec![42]])
        );
    }
    Ok(())
}

#[test]
fn recover_unqueued_changes_once_without_creating_a_missing_table() -> Result<()> {
    for encrypted in [false, true] {
        let config = Configuration {
            folder: Some(root()),
            encrypt_new_text_tables: encrypted,
            text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[8; 32], [1; 16])?)),
            ..Default::default()
        };
        {
            let engine = DBreezeEngine::with_config(config.clone())?;
            assert_eq!(engine.recover_pending_text("words")?, 0);
            assert!(!engine.scheme().if_user_table_exists("words")?);
            let mut tx = engine.get_transaction()?;
            assert!(engine.recover_pending_text("words").is_err());
            tx.text_insert("words", &[7], "", "red")?;
            tx.text_insert("words", &[8], "", "blue")?;
            tx.commit()?;
            let mut srch = tx.insert_table("words", 3u8, 0)?;
            let raw = srch.select::<Vec<u8>>([128, 0, 0, 2, 0])?.unwrap();
            srch.insert([128, 0, 0, 1, 1], raw)?;
            tx.commit()?;
        }
        let engine = DBreezeEngine::with_config(config.clone())?;
        assert_eq!(engine.pending_index_tasks()?, 0);
        std::thread::scope(|s| -> Result<()> {
            let a = s.spawn(|| engine.recover_pending_text("words"));
            let b = s.spawn(|| engine.recover_pending_text("words"));
            let mut counts = [a.join().unwrap()?, b.join().unwrap()?];
            counts.sort();
            assert_eq!(counts, [0, 1]);
            Ok(())
        })?;
        drop(engine);
        let engine = DBreezeEngine::with_config(config)?;
        assert_eq!(engine.recover_pending_text("words")?, 0);
        let tx = engine.get_transaction()?;
        assert!(tx.text_get_searchables("words", &[7])?.contains("blue"));
        assert_eq!(
            tx.text_search("words", "", "blue", false)?
                .document_ids()
                .count(),
            2
        );
        assert_eq!(
            tx.text_search("words", "", "red", false)?
                .document_ids()
                .count(),
            0
        );
    }
    Ok(())
}

#[test]
fn invalid_unqueued_update_cannot_publish_an_earlier_change() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    for (id, raw) in [(2, vec![255, 7]), (3, dbreeze::utils::gzip(b"unmapped ")?)] {
        {
            let mut tx = engine.get_transaction()?;
            tx.text_insert("words", &[1], "", "apple")?;
            tx.text_insert("words", &[2], "", "pear")?;
            tx.commit()?;
            let mut srch = tx.insert_table("words", 3u8, 0)?;
            srch.insert([128, 0, 0, 1, 1], dbreeze::utils::gzip(b"plum ")?)?;
            srch.insert([128, 0, 0, id, 1], raw)?;
            tx.commit()?;
        }
        assert!(engine.recover_pending_text("words").is_err());
        let mut tx = engine.get_transaction()?;
        assert!(tx.text_get_searchables("words", &[1])?.contains("apple"));
        let mut srch = tx.insert_table("words", 3u8, 0)?;
        assert!(srch.select::<Vec<u8>>([128, 0, 0, 1, 1])?.is_some());
        srch.remove_key([128, 0, 0, id, 1])?;
        tx.commit()?;
    }
    assert_eq!(engine.recover_pending_text("words")?, 1);
    Ok(())
}

#[test]
fn replacing_a_missing_task_does_not_depend_on_an_unrelated_queue_entry() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    {
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["one", "two"])?;
        for id in 1u8..=3 {
            tx.text_insert("one", &[id], "", "base")?;
        }
        tx.commit()?;
        // Simulate missing queue writes for IDs 1 and 2. A task for the
        // same internal number in another table must never suppress theirs.
        let mut words = tx.insert_table("one", 3u8, 0)?;
        for id in [1u8, 2] {
            words.insert([128, 0, 0, id, 1], dbreeze::utils::gzip(b"detached ")?)?;
        }
        drop(words);
        tx.text_insert_deferred("two", &[1], "", "elsewhere")?;
        tx.text_insert_deferred("one", &[3], "", "queued")?;
        tx.commit()?;
        assert_eq!(engine.pending_index_tasks()?, 1);
        tx.text_insert_deferred("one", &[1], "", "deferred")?;
        tx.text_insert("one", &[2], "", "synchronous")?;
        tx.text_remove_all("one", &[3])?;
        tx.commit()?;
        assert_eq!(engine.pending_index_tasks()?, 2);
        assert!(tx.text_get_searchables("one", &[1])?.contains("base"));
        assert!(
            tx.text_get_searchables("one", &[2])?
                .contains("synchronous")
        );
        assert!(tx.text_get_searchables("one", &[3])?.is_empty());
        let keys = tx.select_table("one", 3u8, 0)?;
        assert!(keys.select::<Vec<u8>>([128, 0, 0, 1, 1])?.is_some());
        assert!(keys.select::<Vec<u8>>([128, 0, 0, 2, 1])?.is_none());
        assert!(keys.select::<Vec<u8>>([128, 0, 0, 3, 1])?.is_none());
    }
    engine.wait_for_text_indexing()?;
    assert_eq!(engine.recover_pending_text("one")?, 0);
    let tx = engine.get_transaction()?;
    assert!(tx.text_get_searchables("one", &[1])?.contains("deferred"));
    assert!(
        tx.text_get_searchables("one", &[2])?
            .contains("synchronous")
    );
    assert!(tx.text_get_searchables("one", &[3])?.is_empty());
    assert!(tx.text_get_searchables("two", &[1])?.contains("elsewhere"));
    assert_eq!(
        tx.text_search("one", "", "base", false)?
            .document_ids()
            .count(),
        0
    );
    Ok(())
}

#[test]
fn clr_callbacks_capture_each_assignment_and_never_block_indexing() -> Result<()> {
    use dbreeze::BackgroundNotifier;
    use std::{sync::mpsc::channel, time::Duration};
    let timeout = Duration::from_secs(10);
    let db = DBreezeEngine::memory()?;
    let (release, gate) = channel();
    let gate = Mutex::new(gate);
    let (entered, begin) = channel();
    let (ended, finish) = channel();
    let (exited, exit) = channel();
    let first: BackgroundNotifier = Arc::new(move |name, error| {
        entered.send((name.to_owned(), error.is_some())).unwrap();
        let released = gate.lock().unwrap().recv_timeout(timeout).is_ok();
        exited.send(released).unwrap();
    });
    db.set_background_tasks_external_notifier_net8(Some(first.clone()))?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_deferred("docs", &[1], "", "apple")?;
        tx.commit()?;
        assert_eq!(
            begin.recv_timeout(timeout).unwrap(),
            ("TextDefferedIndexingHasStarted".into(), false)
        );
        assert!(Arc::ptr_eq(
            &first,
            &db.background_tasks_external_notifier()?.unwrap()
        ));
        db.set_background_tasks_external_notifier_net8(Some(Arc::new(move |name, error| {
            ended.send((name.to_owned(), error.is_some())).unwrap();
            std::panic::resume_unwind(Box::new("throw from observer"));
        })))?;
    }
    assert_eq!(
        finish.recv_timeout(timeout).unwrap(),
        ("TextDefferedIndexingHasFinished".into(), false)
    );
    db.wait_for_text_indexing()?;
    assert_eq!(db.pending_index_tasks()?, 0);
    db.set_background_tasks_external_notifier_net8(None)?;
    assert!(db.background_tasks_external_notifier()?.is_none());
    release.send(()).unwrap();
    assert!(exit.recv_timeout(timeout).unwrap());
    assert!(db.is_operable());
    Ok(())
}

#[test]
fn clr_index_failure_delivers_an_owned_error_independently() -> Result<()> {
    use std::{sync::mpsc::channel, time::Duration};
    let dir = root();
    let cfg = Configuration {
        folder: Some(dir.clone()),
        ..Default::default()
    };
    {
        let store = StorageLayer::new(
            dir.join("_DBreezeTextIndexer"),
            TrieSettings::default(),
            cfg.clone(),
        )?;
        let mut trie = LTrie::new(store)?;
        trie.add(&[128; 8], Some(&[255]), false)?;
        trie.commit()?;
    }
    let engine = DBreezeEngine::with_config(cfg)?;
    assert!(engine.wait_for_text_indexing().is_err());
    let (events, queued) = channel();
    engine.set_background_tasks_external_notifier_net8(Some(Arc::new(move |name, error| {
        events
            .send((name.to_owned(), error.map(ToString::to_string)))
            .unwrap();
    })))?;
    engine.resume_text_indexing()?;
    let failure = engine.wait_for_text_indexing().unwrap_err().to_string();
    let mut seen = (0..3)
        .map(|_| queued.recv_timeout(Duration::from_secs(10)).unwrap())
        .collect::<Vec<_>>();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("TextDefferedIndexingHasFailed".to_string(), Some(failure)),
            ("TextDefferedIndexingHasFinished".to_string(), None),
            ("TextDefferedIndexingHasStarted".to_string(), None),
        ]
    );
    Ok(())
}
