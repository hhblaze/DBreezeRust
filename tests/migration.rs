use dbreeze::{Configuration, DBreezeEngine, Result, text_search::WabiStreamCrypto};
use std::sync::Arc;

fn engine() -> Result<DBreezeEngine> {
    DBreezeEngine::with_config(Configuration {
        text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[1; 32], [2; 16])?)),
        ..Default::default()
    })
}
#[test]
fn noisy_quantity_counts_terms_in_stored_order_before_collecting_documents() -> Result<()> {
    use dbreeze::text_search::TextBlock;
    let db = engine()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["plain", "encrypted"])?;
    let words = ["alpha", "alpine", "alps", "alphabet"];
    for id in 0u8..13 {
        tx.text_insert("plain", &[id], "", words[id as usize % 4])?;
    }
    tx.commit()?;
    tx.migrate_encrypted_text("plain", "encrypted")?;
    tx.commit()?;
    let query = TextBlock::block_or("alp", "");
    let mut first = Vec::new();
    for name in ["plain", "encrypted"] {
        let mut previous = Vec::new();
        for limit in 1..=5 {
            let mut native = tx.text_search_table(name)?;
            native.noisy_quantity = limit;
            let ids = native.search(&query)?.document_ids().collect::<Vec<_>>();
            assert_eq!(native.search_criteria_is_noisy, limit <= 4);
            let mut clr = tx.text_search_table_net8(name)?;
            clr.noisy_quantity = limit;
            let prefix = clr.block_or(Some("alp"), None, false);
            assert_eq!(clr.document_ids(&prefix)?.collect::<Result<Vec<_>>>()?, ids);
            assert_eq!(clr.search_criteria_is_noisy, limit <= 4);
            assert!(previous.iter().all(|id| ids.contains(id)));
            let mut terms = [false; 4];
            for id in &ids {
                terms[id[0] as usize % 4] = true;
            }
            assert_eq!(terms.iter().filter(|&&b| b).count(), limit.min(4) as usize);
            let expected: Vec<_> = (0u8..13)
                .rev()
                .filter(|&id| terms[id as usize % 4])
                .map(|id| vec![id])
                .collect();
            assert_eq!(ids, expected);
            if limit == 1 {
                first.push(ids.clone());
            }
            previous = ids;
        }
    }
    assert_eq!(first[0], [vec![12], vec![8], vec![4], vec![0]]);
    assert_ne!(first[0], first[1]);
    Ok(())
}

#[test]
fn migration_pins_one_source_generation_for_all_roots() -> Result<()> {
    use dbreeze::text_search::TextStreamCrypto;
    use std::{
        sync::{Mutex, mpsc},
        thread,
        time::Duration,
    };
    #[derive(Debug)]
    struct PauseOnce {
        cipher: WabiStreamCrypto,
        ready: mpsc::Sender<()>,
        proceed: Mutex<Option<mpsc::Receiver<()>>>,
    }
    impl TextStreamCrypto for PauseOnce {
        fn text_encrypt(&self, text: &str) -> Result<Vec<u8>> {
            if let Some(rx) = self.proceed.lock().unwrap().take() {
                self.ready.send(()).unwrap();
                rx.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            self.cipher.text_encrypt(text)
        }
        fn text_decrypt(&self, data: &[u8]) -> Result<String> {
            self.cipher.text_decrypt(data)
        }
    }
    let folder = std::path::PathBuf::from(".artifacts/test").join(format!(
        "migration-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let (ready, start) = mpsc::channel();
    let (proceed, rx) = mpsc::channel();
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(folder),
        text_search_config: dbreeze::text_search::TextSearchConfiguration {
            text_encryptor: Some(Arc::new(PauseOnce {
                cipher: WabiStreamCrypto::new(&[1; 32], [2; 16])?,
                ready,
                proceed: Mutex::new(Some(rx)),
            })),
            ..Default::default()
        },
        ..Default::default()
    })?;
    {
        let mut seed = db.get_transaction()?;
        seed.text_insert("plain", b"doc", "alpha", "red")?;
        seed.commit()?;
    }
    thread::scope(|s| -> Result<()> {
        let worker = s.spawn(|| -> Result<()> {
            let mut t = db.get_transaction()?;
            t.migrate_encrypted_text("plain", "copy")?;
            t.commit()
        });
        start.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut changes = db.get_transaction()?;
        changes.text_insert("plain", b"doc", "omega", "blue")?;
        changes.commit()?;
        proceed.send(()).unwrap();
        worker.join().unwrap()
    })?;
    let read = db.get_transaction()?;
    for (name, red, blue) in [("plain", 0, 1), ("copy", 1, 0)] {
        assert_eq!(
            read.text_search(name, "", "red", false)?
                .document_ids()
                .count(),
            red
        );
        assert_eq!(
            read.text_search(name, "", "blue", false)?
                .document_ids()
                .count(),
            blue
        );
    }
    Ok(())
}

#[test]
fn empty_source_gets_an_encrypted_destination_with_default_metadata() -> Result<()> {
    let db = engine()?;
    let mut tx = db.get_transaction()?;
    tx.migrate_encrypted_text("missing", "empty")?;
    tx.commit()?;
    assert!(!db.scheme().if_user_table_exists("missing")?);
    assert_eq!(tx.select::<_, i64>("empty", 4u8)?.value()?, Some(0));
    assert_eq!(tx.select::<_, u32>("empty", 11i32)?.value()?, Some(1));
    assert_eq!(tx.select::<_, u32>("empty", 12i32)?.value()?, Some(0));
    assert_eq!(tx.select::<_, i32>("empty", 14u8)?.value()?, Some(1));
    assert!(tx.migrate_encrypted_text("missing", "empty").is_err());
    tx.text_insert("empty", b"x", "alpha", "red")?;
    tx.commit()?;
    assert_eq!(
        tx.text_search("empty", "pha", "red", false)?
            .document_ids()
            .count(),
        1
    );
    Ok(())
}
#[test]
fn migration_consumes_pending_words_in_the_destination_only() -> Result<()> {
    let db = engine()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.text_insert("a", &[1], "alpha", "red")?;
    tx.text_insert("a", &[2], "omega", "blue")?;
    tx.commit()?;
    let pending = vec![128u8, 0, 0, 2, 1];
    let original = tx
        .select_table("a", 3u8, 0)?
        .select::<Vec<u8>>(vec![128u8, 0, 0, 1, 0])?
        .unwrap();
    tx.insert_table("a", 3u8, 0)?
        .insert(pending.clone(), original.clone())?;
    tx.commit()?;
    tx.migrate_encrypted_text("a", "b")?;
    tx.rollback();
    assert_eq!(tx.count("b")?, 0);
    tx.migrate_encrypted_text("a", "b")?;
    tx.commit()?;
    assert_eq!(
        tx.select_table("a", 3u8, 0)?
            .select::<Vec<u8>>(pending.clone())?,
        Some(original)
    );
    assert!(
        !tx.select_table("b", 3u8, 0)?
            .select_row::<_, Vec<u8>>(pending)?
            .exists()
    );
    for (name, red, blue) in [("a", 1, 1), ("b", 2, 0)] {
        assert_eq!(
            tx.text_search(name, "", "red", false)?
                .document_ids()
                .count(),
            red
        );
        assert_eq!(
            tx.text_search(name, "", "blue", false)?
                .document_ids()
                .count(),
            blue
        );
    }
    Ok(())
}
#[test]
fn migration_replaces_invalid_utf8_in_both_lists_and_word_keys() -> Result<()> {
    let db = engine()?;
    let mut tx = db.get_transaction()?;
    let term = "a\u{fffd}b";
    tx.text_insert("old", &[1], "", term)?;
    tx.commit()?;
    let raw = b"a\xffb".to_vec();
    let data = dbreeze::utils::gzip(&raw)?;
    let key = vec![128u8, 0, 0, 1, 0];
    tx.insert_table("old", 3u8, 0)?
        .insert(key.clone(), data.clone())?;
    let link = {
        let mut words = tx.insert_table("old", 20u8, 0)?;
        let link = words.select::<Vec<u8>>(term)?.unwrap();
        words.remove_key(term)?;
        words.insert(raw.clone(), link.clone())?;
        link
    };
    tx.commit()?;
    drop(tx);
    let mut tx = db.get_transaction()?;
    tx.support_migration_encrypt_text_search_table(Some("old"), Some("new"))?;
    tx.commit()?;
    assert_eq!(
        tx.select_table("old", 3u8, 0)?.select::<Vec<u8>>(key)?,
        Some(data)
    );
    assert_eq!(
        tx.select_table("old", 20u8, 0)?.select::<Vec<u8>>(raw)?,
        Some(link)
    );
    assert_eq!(
        tx.text_get_searchables("new", &[1])?,
        [term.to_owned()].into()
    );
    assert_eq!(
        tx.text_search("new", "", term, false)?
            .document_ids()
            .count(),
        1
    );
    Ok(())
}

#[test]
fn malformed_searchables_and_word_references_reject_migration() -> Result<()> {
    for (slot, key) in [
        (3u8, vec![1u8]),
        (3, vec![128, 0, 0, 1, 2]),
        (20, b"missing".to_vec()),
    ] {
        let db = engine()?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["old", "new"])?;
        tx.insert_table("old", slot, 0)?
            .insert(key, Vec::<u8>::new())?;
        tx.commit()?;
        assert!(tx.migrate_encrypted_text("old", "new").is_err());
        assert!(tx.commit().is_err());
        tx.rollback();
        assert_eq!(tx.count("new")?, 0);
        assert_eq!(tx.select_table("old", slot, 0)?.count(), 1);
    }
    Ok(())
}

#[test]
fn corrupt_wabi_slots_do_not_publish_partial_indexes_or_other_table_writes() -> Result<()> {
    use dbreeze::utils::FieldError;
    for kind in [
        "null",
        "zero-block",
        "zero-slot",
        "missing-block",
        "missing-slot",
        "truncated",
        "negative",
        "overflow",
        "unsupported",
        "duplicate",
    ] {
        let db = engine()?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["old", "new", "side"])?;
        tx.text_insert("old", &[1], "", "red")?;
        tx.commit()?;
        let link = vec![0u8, 0, 0, 1, 0, 0, 0, 1];
        let words = 20u8;
        let blocks = 10u8;
        match kind {
            "duplicate" => tx.insert_table("old", words, 0)?.insert("alias", link)?,
            "null" => tx
                .insert_table("old", words, 0)?
                .insert("red", None::<Vec<u8>>)?,
            "truncated" | "negative" | "overflow" | "unsupported" => {
                let mut block = match kind {
                    "truncated" => vec![128u8, 0, 0, 1],
                    "negative" => vec![0u8; 4],
                    "overflow" => vec![255u8; 4],
                    _ => {
                        let compressed = dbreeze::utils::gzip(&[1, 3, 77, 0, 2])?;
                        let mut b = ((compressed.len() as i32) ^ i32::MIN)
                            .to_be_bytes()
                            .to_vec();
                        b.extend(compressed);
                        b
                    }
                };
                if kind == "overflow" {
                    block.push(0);
                }
                tx.insert_table("old", blocks, 0)?.insert(1u32, block)?;
            }
            _ => {
                let mut changed = link;
                let offset = if kind.ends_with("block") { 3 } else { 7 };
                changed[offset] = if kind.starts_with("zero") { 0 } else { 9 };
                tx.insert_table("old", words, 0)?.insert("red", changed)?;
            }
        }
        tx.commit()?;
        let before = tx.select_table("old", blocks, 0)?.select::<Vec<u8>>(1u32)?;
        if kind != "duplicate" {
            assert!(tx.text_search("old", "", "red", true).is_err(), "{kind}");
            assert!(tx.text_search("old", "red", "", false).is_err(), "{kind}");
            tx.insert("side", 1i32, 1i32)?;
            tx.text_insert("old", &[2], "", "red")?;
            assert_eq!(
                tx.commit().unwrap_err().kind(),
                std::io::ErrorKind::InvalidData,
                "{kind}"
            );
            assert_eq!(
                FieldError::from_io(&tx.commit().unwrap_err()),
                Some(FieldError::InvalidOperation)
            );
            tx.rollback_net8()?;
            assert_eq!(tx.count("side")?, 0);
            assert_eq!(tx.select_table("old", 1u8, 0)?.count(), 1);
        }
        tx.insert("side", 2i32, 2i32)?;
        assert!(tx.migrate_encrypted_text("old", "new").is_err(), "{kind}");
        assert_eq!(
            FieldError::from_io(&tx.commit().unwrap_err()),
            Some(FieldError::InvalidOperation)
        );
        tx.rollback();
        assert_eq!(tx.count("new")?, 0);
        assert_eq!(tx.count("side")?, 0);
        assert_eq!(
            tx.select_table("old", blocks, 0)?.select::<Vec<u8>>(1u32)?,
            before
        );
        tx.text_insert("side", &[3], "", "green")?;
        tx.commit()?;
        assert_eq!(
            tx.text_search("side", "", "green", true)?
                .document_ids()
                .count(),
            1
        );
    }
    Ok(())
}
