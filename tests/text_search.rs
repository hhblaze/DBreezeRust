use dbreeze::{
    Configuration, DBreezeEngine, Result, Scan,
    text_search::{
        Document, TextBlock, TextSearchConfiguration, TextStreamCrypto, WabiStreamCrypto,
    },
};

#[test]
fn repeated_search_checks_the_current_block_after_raw_edits_and_rollback() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("s", &[3], "", "blue")?;
    tx.commit()?;
    for _ in 0..2 {
        assert_eq!(
            tx.text_search("s", "", "blue", false)?
                .document_ids()
                .next(),
            Some(vec![3])
        );
    }
    let mut bytes = tx
        .select_table("s", 10u8, 0)?
        .select::<Vec<u8>>(1u32)?
        .unwrap();
    bytes[4] ^= 0x7f;
    tx.insert_table("s", 10u8, 0)?.insert(1u32, bytes)?;
    assert!(tx.text_search("s", "", "blue", false).is_err());
    tx.rollback();
    assert_eq!(
        tx.text_search("s", "", "blue", false)?
            .document_ids()
            .next(),
        Some(vec![3])
    );
    Ok(())
}

#[test]
fn searchable_utf8_uses_clr_replacement_after_successful_decompression() -> Result<()> {
    use dbreeze::utils::{BytesProcessing, gzip};
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("s", &[1], "", "red")?;
    tx.commit()?;
    let key = vec![128u8, 0, 0, 1, 0];
    for line in include_str!("text-utf8.txt").lines() {
        let (hex, expected) = line.split_once(' ').unwrap();
        let data = gzip(&BytesProcessing::from_hex(hex)?.unwrap())?;
        tx.insert_table("s", 3u8, 0)?.insert(key.clone(), data)?;
        tx.commit()?;
        let rows = tx.text_get_documents_searchables_net8(Some("s"), Some(&[Some(&[1])]))?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, &[1]);
        let mut words = rows[0]
            .1
            .iter()
            .map(|w| BytesProcessing::to_hex(w.as_bytes()).to_ascii_uppercase())
            .collect::<Vec<_>>();
        words.sort();
        assert_eq!(format!("[01={}]", words.join(",")), expected, "{hex}");
    }
    tx.insert_table("s", 3u8, 0)?.insert(key, vec![1u8, 2, 3])?;
    tx.commit()?;
    assert!(
        tx.text_get_documents_searchables_net8(Some("s"), Some(&[Some(&[1])]))
            .is_err()
    );
    Ok(())
}

#[test]
fn clr_signed_encryption_markers_keep_their_value_across_deferred_updates() -> Result<()> {
    let cipher = std::sync::Arc::new(WabiStreamCrypto::new(&[0; 16], [0; 16])?);
    for flag in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
        let db = DBreezeEngine::with_config(Configuration {
            text_search_config: TextSearchConfiguration {
                use_text_encryptor: true,
                text_encryptor: Some(cipher.clone()),
                ..Default::default()
            },
            ..Default::default()
        })?;
        {
            let mut t = db.get_transaction()?;
            t.insert("s", 14u8, flag)?;
            t.text_insert_net8(Some("s"), Some(&[9]), None, Some("red"), false, 3)?;
            t.commit()?;
        }
        {
            let mut t = db.get_transaction()?;
            t.text_append_net8(Some("s"), Some(&[9]), None, Some("blue"), true, 3, false)?;
            t.commit()?;
        }
        db.wait_for_text_indexing()?;
        let t = db.get_transaction()?;
        let stored = if flag == 0 { 1 } else { flag };
        assert_eq!(t.select::<_, i32>("s", 14u8)?.value()?, Some(stored));
        let rows = t.text_get_documents_searchables_net8(Some("s"), Some(&[Some(&[9])]))?;
        assert_eq!(rows[0].1, ["blue".to_owned(), "red".to_owned()].into());
        let mut query = t.text_search_table_net8("s")?;
        let block = query.block_and(None, Some("red blue"), false);
        assert_eq!(
            query.document_ids(&block)?.collect::<Result<Vec<_>>>()?,
            [vec![9]]
        );
        let words = t.select_table("s", 20u8, 0)?;
        for word in ["blue", "red"] {
            let encrypted = cipher.text_encrypt(word)?;
            assert_eq!(words.select::<Vec<u8>>(word)?.is_some(), stored < 0);
            assert_eq!(words.select::<Vec<u8>>(encrypted)?.is_some(), stored > 0);
        }
    }
    Ok(())
}

#[test]
fn clr_marker_does_not_weaken_native_writes_or_reinterpret_migration() -> Result<()> {
    use dbreeze::utils::FieldError;
    for flag in [-1, 2] {
        let db = DBreezeEngine::with_config(Configuration {
            text_search_config: TextSearchConfiguration {
                text_encryptor: Some(std::sync::Arc::new(WabiStreamCrypto::new(
                    &[0; 16], [0; 16],
                )?)),
                ..Default::default()
            },
            ..Default::default()
        })?;
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["s", "copy"])?;
        t.insert("s", 14u8, flag)?;
        t.commit()?;
        assert!(t.text_insert("s", &[7], "", "ignored").is_err());
        t.text_insert_net8(Some("s"), Some(&[7]), None, Some("green"), false, 3)?;
        assert!(t.text_remove_all("s", &[7]).is_err());
        assert!(t.text_get_searchables("s", &[7]).is_err());
        let err = t
            .support_migration_encrypt_text_search_table(Some("s"), Some("copy"))
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
        t.commit()?;
        assert_eq!(t.count("copy")?, 0);
        assert!(
            t.text_get_documents_searchables_net8(Some("s"), Some(&[Some(&[7])]))?[0]
                .1
                .contains("green")
        );
    }
    Ok(())
}

#[test]
fn unchanged_terms_share_index_metadata_only_when_an_edit_takes_effect() -> Result<()> {
    for net8 in [false, true] {
        for (quiet, active) in [("a", "z"), ("z", "a")] {
            let db = DBreezeEngine::memory()?;
            let mut t = db.get_transaction()?;
            t.synchronize_tables(&[quiet, active])?;
            let register = |t: &mut dbreeze::Transaction<'_>| {
                if net8 {
                    t.text_remove_all_net8(Some(quiet), Some(b"missing"), false)
                } else {
                    t.text_remove_all(quiet, b"missing")
                }
            };
            register(&mut t)?;
            t.commit()?;
            assert_eq!(t.count(quiet)?, 3);
            for key in [1u8, 2, 3] {
                assert!(t.select::<_, Vec<u8>>(quiet, key)?.exists());
            }
            assert!(!t.select::<_, i64>(quiet, 4u8)?.exists());
            register(&mut t)?;
            t.text_insert(active, b"id", "", "blue")?;
            t.rollback();
            t.commit()?;
            assert_eq!(t.count(quiet)?, 3);
            assert_eq!(t.count(active)?, 0);

            t.insert(quiet, 11i32, 0u32)?;
            t.insert(quiet, 12i32, 27u32)?;
            t.text_insert(active, b"id", "", "green")?;
            register(&mut t)?;
            t.commit()?;
            let stamp = t.select::<_, i64>(active, 4u8)?.value()?.unwrap();
            assert!(stamp >= 621355968000000000);
            assert_eq!(t.select::<_, i64>(quiet, 4u8)?.value()?, Some(stamp));
            assert_eq!(t.select::<_, u32>(quiet, 11i32)?.value()?, Some(1));
            assert_eq!(t.select::<_, u32>(quiet, 12i32)?.value()?, Some(0));
            for key in [10u8, 20] {
                assert!(t.select::<_, Vec<u8>>(quiet, key)?.exists());
                assert_eq!(t.select_table(quiet, key, 0)?.count(), 0);
            }
            t.insert(active, 4u8, 42i64)?;
            t.commit()?;
            t.text_append(active, b"id", "", "green")?;
            t.commit()?;
            assert_eq!(t.select::<_, i64>(active, 4u8)?.value()?, Some(42));
            assert!(t.text_get_searchables(active, b"id")?.contains("green"));
        }
    }
    Ok(())
}

#[test]
fn missing_block_resets_stale_word_slot_before_first_insert() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.insert("s", 12i32, 27u32)?;
    t.commit()?;
    t.text_insert_net8(Some("s"), Some(b"id"), None, Some("green"), false, 3)?;
    t.commit()?;
    assert_eq!(t.select::<_, u32>("s", 11i32)?.value()?, Some(1));
    assert_eq!(t.select::<_, u32>("s", 12i32)?.value()?, Some(1));
    assert_eq!(
        t.text_search("s", "", "green", false)?
            .document_ids()
            .count(),
        1
    );
    Ok(())
}

#[test]
fn queued_edits_and_explicit_batch_compose_changes_in_input_order() -> Result<()> {
    use dbreeze::text_search::TextOperation;
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.text_insert("s", b"id", "", "all")?;
    assert_eq!(
        t.text_search("s", "", "all", false)?.document_ids().count(),
        0
    );
    t.commit()?;
    t.text_insert("s", b"id", "", "first")?;
    t.text_append("s", b"id", "", "second")?;
    assert_eq!(
        t.text_get_searchables("s", b"id")?
            .into_iter()
            .collect::<Vec<_>>(),
        ["all"]
    );
    t.commit()?;
    assert_eq!(
        t.text_get_searchables("s", b"id")?
            .into_iter()
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    t.text_batch(
        "s",
        &[
            Document::new(b"id", "", "first"),
            Document {
                op: TextOperation::Append,
                ..Document::new(b"id", "", "second")
            },
        ],
    )?;
    assert_eq!(
        t.text_get_searchables("s", b"id")?
            .into_iter()
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    t.commit()?;
    t.text_remove_all("s", b"id")?;
    t.rollback();
    t.commit()?;
    assert_eq!(
        t.text_get_searchables("s", b"id")?
            .into_iter()
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    t.text_remove("s", b"id", "second")?;
    t.commit()?;
    assert_eq!(
        t.text_get_searchables("s", b"id")?
            .into_iter()
            .collect::<Vec<_>>(),
        ["first"]
    );
    Ok(())
}
fn searchables_record(tx: &dbreeze::Transaction<'_>, marker: u8) -> Result<Vec<u8>> {
    let key = [128u8, 0, 0, 1, marker];
    Ok(tx
        .select_table("s", 3u8, 0)?
        .select::<Vec<u8>>(&key[..])?
        .expect("WABI searchables"))
}

#[test]
fn repeated_edits_preserve_word_order_and_schedule_each_document_independently() -> Result<()> {
    use dbreeze::utils::gunzip;
    for marked in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        tx.text_insert("s", b"x", "", "old")?;
        tx.commit()?;
        if marked {
            tx.text_insert_net8(Some("s"), Some(b"x"), None, Some("red blue"), true, 3)?;
        } else {
            tx.text_insert_deferred("s", b"x", "", "red blue")?;
        }
        tx.text_insert_deferred("s", b"y", "", "yellow")?;
        tx.text_append_deferred("s", b"x", "", "green")?;
        tx.text_remove("s", b"x", "blue")?;
        tx.commit()?;
        assert_eq!(gunzip(&searchables_record(&tx, 0)?, 256)?, b"red green ");
        assert_eq!(
            tx.text_search("s", "", "red", true)?.document_ids().count(),
            1
        );
        assert_eq!(
            tx.text_search("s", "", "blue", true)?
                .document_ids()
                .count(),
            0
        );
        assert_eq!(
            tx.text_search("s", "", "old", true)?.document_ids().count(),
            0
        );
        drop(tx);
        db.wait_for_text_indexing()?;
        let mut tx = db.get_transaction()?;
        assert_eq!(
            tx.text_get_searchables("s", b"y")?,
            ["yellow".to_owned()].into()
        );
        tx.text_remove("s", b"x", "red")?;
        tx.text_append("s", b"x", "", "red")?;
        tx.commit()?;
        assert_eq!(gunzip(&searchables_record(&tx, 0)?, 256)?, b"green red ");
        tx.text_insert_deferred("s", b"x", "", "blue")?;
        tx.text_insert("s", b"x", "", "green red")?;
        tx.commit()?;
        assert_eq!(db.pending_index_tasks()?, 0);
        assert_eq!(
            tx.text_get_searchables("s", b"x")?,
            ["green".to_owned(), "red".to_owned()].into()
        );
    }
    Ok(())
}

#[test]
fn clr_searchables_preserve_draft_bytes_and_append_to_existing_slots() -> Result<()> {
    use dbreeze::utils::BytesProcessing;
    // DBreeze.Net8 TextWrites.Wire, synchronous updates for document 1.
    for (encrypted, expected) in [
        (
            false,
            "1F8B080000000000000A2B4A4D51A82ACD2955482C28C8495548CA294D550000584ED9B714000000",
        ),
        (
            true,
            "1F8B080000000000000A13E9D1FF32F5BF83DF0ADD2ECD6581DC3E26D367BE0300FC7BCA9514000000",
        ),
    ] {
        let db = DBreezeEngine::with_config(Configuration {
            text_search_config: TextSearchConfiguration {
                use_text_encryptor: encrypted,
                text_encryptor: Some(std::sync::Arc::new(WabiStreamCrypto::new(
                    &[0; 16], [0; 16],
                )?)),
                ..Default::default()
            },
            ..Default::default()
        })?;
        let mut tx = db.get_transaction()?;
        tx.text_insert_net8(Some("s"), Some(&[1]), None, Some("zulu red"), false, 3)?;
        tx.commit()?;
        let before = searchables_record(&tx, 0)?;
        tx.text_append_net8(
            Some("s"),
            Some(&[1]),
            None,
            Some("apple blue RED"),
            false,
            3,
            false,
        )?;
        let draft = searchables_record(&tx, 1)?;
        assert_eq!(BytesProcessing::to_hex(&draft), expected);
        assert_eq!(searchables_record(&tx, 0)?, before);
        tx.commit()?;
        assert_eq!(searchables_record(&tx, 0)?, draft);
        tx.text_remove_all_net8(Some("s"), Some(&[1]), false)?;
        tx.commit()?;
        assert_eq!(
            BytesProcessing::to_hex(&searchables_record(&tx, 0)?),
            "1F8B080000000000000A03000000000000000000"
        );
    }
    Ok(())
}

#[test]
fn buffered_edits_keep_the_relative_order_of_surviving_terms() -> Result<()> {
    use dbreeze::utils::gunzip;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("s", b"x", "", "zulu red")?;
    tx.commit()?;
    tx.text_append("s", b"x", "", "apple blue red")?;
    tx.commit()?;
    tx.text_remove("s", b"x", "red blue")?;
    tx.commit()?;
    assert_eq!(gunzip(&searchables_record(&tx, 0)?, 256)?, b"zulu apple ");
    tx.text_append("s", b"x", "", "zero aardvark")?;
    tx.commit()?;
    assert_eq!(
        gunzip(&searchables_record(&tx, 0)?, 256)?,
        b"zulu apple aardvark zero "
    );
    tx.text_insert("s", b"x", "", "\u{e000}aa 😀aa �aa")?;
    tx.commit()?;
    assert_eq!(
        gunzip(&searchables_record(&tx, 0)?, 256)?,
        "😀aa \u{e000}aa �aa ".as_bytes()
    );
    Ok(())
}

#[test]
fn split_suffixes_are_normalized_before_storage_and_indexed_once() -> Result<()> {
    use dbreeze::utils::gunzip;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("s", b"x", "😀abc 😁abc 😀abc", "�abc")?;
    tx.commit()?;
    let bytes = searchables_record(&tx, 0)?;
    assert_eq!(gunzip(&bytes, 256)?, "abc 😀abc 😁abc �abc ".as_bytes());
    assert_eq!(tx.text_get_searchables("s", b"x")?.len(), 4);
    assert_eq!(
        tx.text_search("s", "", "�abc", false)?
            .document_ids()
            .count(),
        1
    );
    tx.text_remove("s", b"x", "abc")?;
    tx.commit()?;
    assert_eq!(
        gunzip(&searchables_record(&tx, 0)?, 256)?,
        "😀abc 😁abc �abc ".as_bytes()
    );
    Ok(())
}

#[test]
fn stream_transform_receives_normalized_unique_terms() -> Result<()> {
    use dbreeze::text_search::Utf16Document;
    use std::sync::{Arc, Mutex};
    #[derive(Debug, Default)]
    struct Capture(Mutex<Vec<Vec<u16>>>);
    impl TextStreamCrypto for Capture {
        fn text_encrypt(&self, text: &str) -> Result<Vec<u8>> {
            self.0.lock().unwrap().push(text.encode_utf16().collect());
            Ok(text.as_bytes().to_vec())
        }
        fn text_decrypt(&self, data: &[u8]) -> Result<String> {
            Ok(String::from_utf8_lossy(data).into_owned())
        }
    }
    let cipher = Arc::new(Capture::default());
    let db = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            use_text_encryptor: true,
            text_encryptor: Some(cipher.clone()),
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut tx = db.get_transaction()?;
    let units = [
        0xfffd, 97, 98, 32, 0xdc02, 97, 98, 32, 0xd801, 97, 98, 32, 0xdc02, 97, 98,
    ];
    tx.text_stage_utf16("s", Utf16Document::new(b"x", &[], &units))?;
    tx.commit()?;
    // Both the document payload and the dictionary key use the same spelling.
    assert_eq!(
        *cipher.0.lock().unwrap(),
        [vec![0xfffd, 97, 98, 32], vec![0xfffd, 97, 98]]
    );
    assert_eq!(tx.text_get_searchables("s", b"x")?.len(), 1);
    Ok(())
}

#[test]
fn failed_index_commit_discards_all_tables() -> Result<()> {
    let e = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            quantity_of_words_in_block: 0,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["text", "data"])?;
    t.insert("data", 1i32, 1i32)?;
    t.text_insert("text", b"id", "", "word")?;
    assert!(t.commit().is_err());
    assert!(t.commit().is_err());
    t.rollback();
    t.commit()?;
    assert_eq!(t.count("data")?, 0);
    assert_eq!(t.count("text")?, 0);
    Ok(())
}

#[test]
fn legacy_aes_key_material_and_hex_helpers() -> Result<()> {
    let first = WabiStreamCrypto::generate_key()?;
    let second = WabiStreamCrypto::generate_key()?;
    assert_eq!((first.key.len(), first.iv.len()), (64, 32));
    assert_ne!(first.key, second.key);
    assert_ne!(first.iv, second.iv);
    let stream = WabiStreamCrypto::from_hex(&first.key, &first.iv)?;
    let value = "Город 東京 abcdefghijklmnopqrstuvwxyz";
    let encrypted = stream.helper_text_encryptor_hex(value, true)?;
    assert_eq!(stream.helper_text_encryptor_hex(&encrypted, false)?, value);
    let raw = stream.text_encrypt(value)?;
    assert_eq!(stream.text_decrypt(&raw)?, value);
    assert!(raw.starts_with(&stream.text_encrypt("Гор")?));
    assert_eq!(stream.helper_text_encryptor_hex(" \t", true)?, " \t");
    assert!(stream.helper_text_encryptor_hex("g0", false).is_err());
    assert!(WabiStreamCrypto::from_hex("00", "11").is_err());
    Ok(())
}

#[derive(Debug)]
struct Mask;
impl TextStreamCrypto for Mask {
    fn text_encrypt(&self, text: &str) -> Result<Vec<u8>> {
        Ok(text.as_bytes().iter().map(|b| b ^ 1).collect())
    }
    fn text_decrypt(&self, data: &[u8]) -> Result<String> {
        String::from_utf8(data.iter().map(|b| b ^ 1).collect())
            .map_err(|_| std::io::ErrorKind::InvalidData.into())
    }
}
#[test]
fn custom_text_stream_and_validation() -> Result<()> {
    let e = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            use_text_encryptor: true,
            text_encryptor: Some(std::sync::Arc::new(Mask)),
            maximal_word_size: 5,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut t = e.get_transaction()?;
    t.text_insert("s", b"a", "abcdefghij", "longer")?;
    t.commit()?;
    let words = t.text_get_searchables("s", b"a")?;
    assert_eq!(
        words.into_iter().collect::<Vec<_>>(),
        ["abcde", "bcde", "cde", "fghij", "ghij", "hij", "longer"]
    );
    assert_eq!(
        t.text_search("s", "hij", "longer", false)?
            .document_ids()
            .next(),
        Some(vec![b'a'])
    );
    assert!(t.text_search_table("").is_err());
    let e = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            maximal_word_size: 0,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut t = e.get_transaction()?;
    assert!(t.text_insert("s", b"a", "abcdefghij", "").is_err());
    Ok(())
}

#[test]
fn text_ranges_filter_external_bytes_in_internal_order() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.text_batch(
        "s",
        &[
            Document::new(&[50], "", "all"),
            Document::new(&[90], "", "all"),
            Document::new(&[60], "", "all"),
        ],
    )?;
    t.commit()?;
    let mut s = t.text_search_table("s")?;
    let q = TextBlock::block_and("", "all");
    let list =
        |v: dbreeze::text_search::TextHits| v.document_ids().map(|x| x[0]).collect::<Vec<_>>();
    assert_eq!(list(t.text_search("s", "", "all", false)?), [60, 90, 50]);
    s.descending = false;
    assert_eq!(list(s.search(&q)?), [50, 90, 60]);
    s.external_document_id_start = Some(vec![50]);
    assert_eq!(list(s.search(&q)?), [50, 90, 60]);
    s.external_document_id_stop = Some(vec![60]);
    assert_eq!(list(s.search(&q)?), [50, 60]);
    s.external_document_id_start = Some(vec![60]);
    s.external_document_id_stop = Some(vec![90]);
    assert_eq!(list(s.search(&q)?), [90, 60]);
    s.descending = true;
    assert!(list(s.search(&q)?).is_empty());
    s.external_document_id_start = Some(vec![90]);
    s.external_document_id_stop = Some(vec![60]);
    assert_eq!(list(s.search(&q)?), [60, 90]);
    Ok(())
}

#[test]
fn narrow_and_wide_external_ranges_match_both_query_apis() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let keys: Vec<_> = (0..256).map(|id| vec![(id * 73 % 256) as u8, 0]).collect();
    for key in &keys {
        tx.text_insert("s", key, "", "red")?;
    }
    tx.commit()?;
    let mut native = tx.text_search_table("s")?;
    let mut clr = tx.text_search_table_net8("s")?;
    let a = TextBlock::block_and("", "red");
    let b = clr.block_and(None, Some("red"), false);
    for size in [1, 63, 64, 65, 200] {
        let low = vec![7];
        let high = vec![6 + size, 0];
        let mut expected = keys
            .iter()
            .filter(|k| **k >= low && **k <= high)
            .cloned()
            .collect::<Vec<_>>();
        for descending in [false, true] {
            if descending {
                expected.reverse();
            }
            let (start, stop) = if descending {
                (&high, &low)
            } else {
                (&low, &high)
            };
            native.descending = descending;
            clr.descending = descending;
            native.external_document_id_start = Some(start.clone());
            native.external_document_id_stop = Some(stop.clone());
            clr.external_document_id_start = Some(start.clone());
            clr.external_document_id_stop = Some(stop.clone());
            assert_eq!(
                native.search(&a)?.document_ids().collect::<Vec<_>>(),
                expected
            );
            assert_eq!(clr.document_ids(&b)?.collect::<Result<Vec<_>>>()?, expected);
        }
    }
    Ok(())
}
#[test]
fn net8_reads_and_updates_extended_word_links_without_dropping_the_suffix() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let link = vec![0u8, 0, 0, 1, 0, 0, 0, 1, 55, 66, 77, 88];
    {
        let mut t = e.get_transaction()?;
        t.text_insert("s", &[1], "", "red")?;
        t.commit()?;
        t.insert_table("s", 20u8, 0)?.insert("red", link.clone())?;
        t.commit()?;
    }
    {
        let mut t = e.get_transaction()?;
        assert_eq!(
            t.text_search("s", "", "red", false)?.document_ids().count(),
            1
        );
        t.text_insert("s", &[3], "", "red")?;
        t.commit()?;
    }
    {
        let mut t = e.get_transaction()?;
        t.text_insert_net8(Some("s"), Some(&[2]), None, Some("red"), false, 3)?;
        t.commit()?;
    }
    let t = e.get_transaction()?;
    assert_eq!(
        t.select_table("s", 20u8, 0)?.select::<Vec<u8>>("red")?,
        Some(link)
    );
    let mut s = t.text_search_table_net8("s")?;
    let q = s.block_and(None, Some("red"), false);
    assert_eq!(
        s.document_ids(&q)?.collect::<Result<Vec<_>>>()?,
        [vec![2], vec![3], vec![1]]
    );
    Ok(())
}

#[test]
fn net8_short_word_links_reject_both_incomplete_numbers() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.text_insert("s", &[1], "", "red")?;
    t.commit()?;
    for len in 0..8 {
        let link = &[0u8, 0, 0, 1, 0, 0, 0, 1][..len];
        t.insert_table("s", 20u8, 0)?.insert("red", link)?;
        t.commit()?;
        let mut s = t.text_search_table_net8("s")?;
        let q = s.block_and(None, Some("red"), false);
        let err = s.document_ids(&q).err().expect("incomplete link");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }
    Ok(())
}

#[test]
fn both_bitmap_readers_reject_an_unknown_version_for_every_compression_flag() -> Result<()> {
    use dbreeze::utils::compression::gzip_compress_net8;
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.text_insert("s", &[1], "", "red")?;
    t.commit()?;
    for flag in [0u8, 1, 2, 255] {
        let content = if flag == 1 {
            gzip_compress_net8(Some(&[2]))?
        } else {
            vec![2]
        };
        let mut field = vec![1, (2 + content.len()) as u8, 77, flag];
        field.extend(content);
        let compressed = gzip_compress_net8(Some(&field))?;
        let mut block = ((compressed.len() as i32) ^ i32::MIN)
            .to_be_bytes()
            .to_vec();
        block.extend(compressed);
        t.insert_table("s", 10u8, 0)?.insert(1u32, block)?;
        t.commit()?;
        assert!(t.text_search("s", "", "red", false).is_err());
        let mut s = t.text_search_table_net8("s")?;
        let q = s.block_or(Some("red"), None, false);
        assert!(s.document_ids(&q).is_err());
    }
    Ok(())
}

#[test]
fn word_addresses_follow_document_numbers_even_for_a_reversed_batch() -> Result<()> {
    let e = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            quantity_of_words_in_block: 3,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut t = e.get_transaction()?;
    t.text_batch(
        "s",
        &[
            Document::new(b"z", "", "zulu red"),
            Document::new(b"a", "", "red alpha"),
        ],
    )?;
    t.commit()?;
    let check = |tx: &dbreeze::Transaction<'_>, word: &str, block: u8, slot: u8| -> Result<()> {
        assert_eq!(
            tx.select_table("s", 20u8, 0)?.select::<Vec<u8>>(word)?,
            Some(vec![0, 0, 0, block, 0, 0, 0, slot]),
            "{word}"
        );
        Ok(())
    };
    check(&t, "red", 1, 1)?;
    check(&t, "zulu", 1, 2)?;
    check(&t, "alpha", 1, 3)?;
    let changes = [
        Document::new(b"a", "", "red apple yellow"),
        Document::new(b"z", "", "orange yellow zulu"),
    ];
    t.text_batch("s", &changes)?;
    t.commit()?;
    check(&t, "red", 1, 1)?;
    check(&t, "orange", 2, 1)?;
    check(&t, "yellow", 2, 2)?;
    check(&t, "apple", 2, 3)?;
    let before = t.select_table("s", 10u8, 0)?.select::<Vec<u8>>(2u32)?;
    t.text_batch("s", &changes)?;
    t.commit()?;
    assert_eq!(
        t.select_table("s", 10u8, 0)?.select::<Vec<u8>>(2u32)?,
        before
    );
    assert_eq!(t.select::<_, u32>("s", 11i32)?.value()?, Some(2));
    assert_eq!(t.select::<_, u32>("s", 12i32)?.value()?, Some(3));
    Ok(())
}

#[test]
fn bitmap_serialization_reuses_dictionary_positions_but_allocates_new_word_numbers() -> Result<()> {
    use dbreeze::utils::BytesProcessing;
    let e = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            quantity_of_words_in_block: 32,
            minimal_block_reserve_in_bytes: 4,
            maximal_word_size: 32,
            ..Default::default()
        },
        ..Default::default()
    })?;
    // DBreeze.Net8 TextWrites.Recycle, including the length prefix and
    // gzip header. The second commit stores slots 1,7,3,6,5 in this order.
    for (exact, last, expected) in [
        (
            "alpha beta gamma omega zulu",
            5,
            "800000231F8B080000000000000A6364666460620211CC20820544B0820800EE86FC0619000000",
        ),
        (
            "alpha gamma zulu newtag other",
            7,
            "800000231F8B080000000000000A6364666460620711CC20820D44B0820800CC86832919000000",
        ),
        (
            "alpha zulu newtag other third",
            8,
            "800000231F8B080000000000000A63646664606207111C20820D44B0820800322077F719000000",
        ),
    ] {
        let mut t = e.get_transaction()?;
        t.text_insert("s", &[1], "", exact)?;
        t.commit()?;
        let bytes = t
            .select_table("s", 10u8, 0)?
            .select::<Vec<u8>>(1u32)?
            .unwrap();
        assert_eq!(BytesProcessing::to_hex(&bytes), expected);
        assert_eq!(t.select::<_, u32>("s", 12i32)?.value()?, Some(last));
    }
    Ok(())
}

#[test]
fn text_bitmap_logic_across_byte_boundaries_and_block_rollover() -> Result<()> {
    let e = DBreezeEngine::with_config(Configuration {
        text_search_config: TextSearchConfiguration {
            quantity_of_words_in_block: 2,
            minimal_block_reserve_in_bytes: 128,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut t = e.get_transaction()?;
    let ids = (1..=69u8).map(|id| [id]).collect::<Vec<_>>();
    let terms = ids
        .iter()
        .map(|[n]| {
            format!(
                "item{n:02} {} {}",
                if n % 2 == 0 { "even" } else { "odd" },
                if n % 3 == 0 { "third" } else { "other" }
            )
        })
        .collect::<Vec<_>>();
    let docs = ids
        .iter()
        .zip(&terms)
        .map(|(id, term)| Document::new(id, "", term))
        .collect::<Vec<_>>();
    t.text_batch("s", &docs)?;
    t.commit()?;
    let blocks = t.select_table("s", 10u8, 0)?;
    assert_eq!(blocks.count(), 37);
    for r in blocks.scan::<u32, Vec<u8>>(Scan::default()) {
        assert_eq!(r?.value()?.unwrap().len(), 128);
    }
    let mut s = t.text_search_table("s")?;
    let even = TextBlock::block_and("", "even");
    let third = TextBlock::block_and("", "third");
    let both = even.clone().and(third.clone());
    let either = even.clone().or(third.clone());
    for (q, mask) in [
        (both.clone(), 8),
        (either.clone(), 14),
        (even.clone().xor(third.clone()), 6),
        (even.exclude(third), 2),
        (either.exclude(both), 6),
    ] {
        let keys = s
            .search(&q)?
            .document_ids()
            .map(|v| v[0])
            .collect::<Vec<_>>();
        let wanted = (1..=69u8)
            .rev()
            .filter(|n| mask & (1 << (u8::from(n % 2 == 0) + u8::from(n % 3 == 0) * 2)) != 0)
            .collect::<Vec<_>>();
        assert_eq!(keys, wanted);
    }
    let item = TextBlock::block_and("item", "");
    s.noisy_quantity = 69;
    assert_eq!(s.search(&item)?.document_ids().count(), 69);
    assert!(s.search_criteria_is_noisy);
    s.noisy_quantity = 70;
    assert_eq!(s.search(&item)?.document_ids().count(), 69);
    assert!(!s.search_criteria_is_noisy);
    Ok(())
}

#[test]
fn scalar_casing_is_length_preserving_and_versioned() {
    use dbreeze::TextCasing::{Invariant, Standard, Turkic};
    for (mode, count, pair) in [
        (Invariant, 1432, "iİ"),
        (Standard, 1433, "ii"),
        (Turkic, 1433, "ıi"),
    ] {
        assert_eq!(mode.lowercase("Iİ"), pair);
        assert_eq!(mode.lowercase("ΟΣΟΣ ẞ 𐐀 \u{1c89}"), "οσοσ ß 𐐨 \u{1c89}");
        let mut changed = 0;
        for c in char::MIN..=char::MAX {
            let lower = mode.lowercase_char(c);
            if lower != c {
                changed += 1;
                assert_eq!(c.len_utf16(), lower.len_utf16());
                assert_eq!(lower, mode.lowercase_char(lower));
            }
        }
        assert_eq!(changed, count);
    }
}

#[test]
fn reusable_blocks_use_the_current_index_culture() -> Result<()> {
    use dbreeze::TextCasing::{Invariant, Standard, Turkic};
    use dbreeze::data_structures::{DataAsTree, TreeNode};
    let dotted = TextBlock::block_and("", "İZMİR");
    let plain = TextBlock::block_and("", "IZMIR");
    let combined = TextBlock::block_and("İZM", "İZMİR");
    for (text_casing, upper, lower) in [
        (Invariant, "İzmİr", "izmir"),
        (Standard, "izmir", "izmir"),
        (Turkic, "izmir", "ızmır"),
    ] {
        let engine = DBreezeEngine::with_config(Configuration {
            text_casing,
            ..Default::default()
        })?;
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["w", "tree"])?;
        tx.text_insert("w", b"x", "", upper)?;
        tx.text_insert("w", b"y", "", lower)?;
        tx.commit()?;
        let mut search = tx.text_search_table("w")?;
        let expected = if upper == lower {
            b"yx".as_slice()
        } else {
            b"x".as_slice()
        };
        for block in [&dotted, &combined] {
            assert_eq!(
                search
                    .search(block)?
                    .document_ids()
                    .map(|id| id[0])
                    .collect::<Vec<_>>(),
                expected
            );
        }
        assert_eq!(search.search(&plain)?.document_ids().next().unwrap(), b"y");
        tx.text_remove("w", b"x", "İZMİR")?;
        tx.commit()?;
        assert!(tx.text_get_searchables("w", b"x")?.is_empty());

        let mut tree = DataAsTree::new("tree", &mut tx, false);
        let mut node = tree.add_node(0, TreeNode::new("İZMİR", None)?)?;
        assert_eq!(tree.get_nodes_by_name(upper)?.len(), 1);
        node.node_name = "IZMIR".into();
        let node = tree.add_node(0, node)?;
        assert_eq!(tree.get_nodes_by_name(lower)?.len(), 1);
        assert_eq!(
            tree.get_nodes_by_name(upper)?.len(),
            usize::from(upper == lower)
        );
        assert!(tree.remove(&node)?);
        assert!(tree.get_nodes_by_name(lower)?.is_empty());
    }
    Ok(())
}
#[test]
fn suffixes_use_persisted_spelling_when_composing_pending_edits() -> Result<()> {
    use dbreeze::text_search::TextOperation;
    for deferred in [false, true] {
        let db = DBreezeEngine::with_config(Configuration {
            text_search_config: TextSearchConfiguration {
                maximal_word_size: 5,
                ..Default::default()
            },
            ..Default::default()
        })?;
        let cases = [
            ("🐝abc", "🐝abc"),       // suffix at a low surrogate
            ("aaaa🐝bb", "aaaa🐞bb"), // chunk boundary inside the pair
            ("aaaa🐝", "aaaa🐝"),     // high surrogate at the end of a chunk
            ("aa🐝", "aa🐝"),         // too short to emit a split suffix
            ("abc🐝", "abc🐝"),
            ("�abc", "�abc"), // literal replacement character
            ("aaaa�bb", "aaaa�bb"),
            ("abc", "abc"),
        ];
        for op in [TextOperation::Replace, TextOperation::Append] {
            let name = if matches!(op, TextOperation::Replace) {
                "replace"
            } else {
                "append"
            };
            {
                let mut tx = db.get_transaction()?;
                for (i, &(s, _)) in cases.iter().enumerate() {
                    tx.text_insert(name, &[i as u8], s, "")?;
                }
                tx.commit()?;
            }
            let original = {
                let mut tx = db.get_transaction()?;
                let mut result = Vec::new();
                for (i, &(_, next)) in cases.iter().enumerate() {
                    let id = [i as u8];
                    result.push(tx.text_get_searchables(name, &id)?);
                    let first = Document::new(&id, "", "marker");
                    let second = Document {
                        op,
                        ..Document::new(&id, next, "")
                    };
                    for d in [first, second] {
                        if deferred {
                            tx.text_stage_deferred(name, d)?;
                        } else {
                            tx.text_stage(name, d)?;
                        }
                    }
                }
                tx.commit()?;
                result
            };
            db.wait_for_text_indexing()?;
            let tx = db.get_transaction()?;
            let hits = tx
                .text_search(name, "", "marker", false)?
                .document_ids()
                .map(|id| id[0])
                .collect::<Vec<_>>();
            let append = matches!(op, TextOperation::Append);
            if append {
                assert_eq!(hits, [7, 6, 5, 4, 3, 2, 1, 0]);
            } else {
                assert!(hits.is_empty());
            }
            for (i, mut expected) in original.into_iter().enumerate() {
                if append {
                    expected.insert("marker".to_string());
                }
                assert_eq!(tx.text_get_searchables(name, &[i as u8])?, expected);
            }
        }
    }
    Ok(())
}

#[test]
fn raw_utf16_removal_matches_the_persisted_replacement_character() -> Result<()> {
    use dbreeze::text_search::{TextOperation, Utf16Document};
    let raw = [0xd800, 65, 66, 67];
    let literal = [0xfffd, 65, 66, 67];
    for deferred in [false, true] {
        let db = DBreezeEngine::memory()?;
        for phase in 0..3 {
            {
                let mut tx = db.get_transaction()?;
                for id in 1..=4 {
                    let key = [id];
                    let input = match (phase, id) {
                        (0, 3 | 4) | (1, 2 | 4) => &literal,
                        _ => &raw,
                    };
                    if phase == 2 {
                        tx.text_stage_utf16("s", Utf16Document::new(&key, &[], &literal))?;
                        continue;
                    }
                    let mut doc = Utf16Document::new(&key, &[], input);
                    if phase == 1 {
                        doc.op = TextOperation::Remove;
                    }
                    if deferred {
                        tx.text_stage_utf16_deferred("s", doc)?
                    } else {
                        tx.text_stage_utf16("s", doc)?
                    }
                }
                if phase == 2 {
                    tx.rollback()
                } else {
                    tx.commit()?
                }
            }
            db.wait_for_text_indexing()?;
            let tx = db.get_transaction()?;
            let expected: &[u8] = if phase == 0 { &[4, 3, 2, 1] } else { &[] };
            for query in [&raw, &literal] {
                for block in [
                    TextBlock::block_utf16(&[], query, true),
                    TextBlock::block_utf16(query, &[], false),
                ] {
                    let hits = tx
                        .text_search_table("s")?
                        .search(&block)?
                        .document_ids()
                        .map(|id| id[0])
                        .collect::<Vec<_>>();
                    assert_eq!(hits, expected);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn raw_documents_flush_before_batches_and_only_index_eligible_terms() -> Result<()> {
    use dbreeze::text_search::{TextOperation, Utf16Document};
    let db = DBreezeEngine::with_config(Configuration {
        text_casing: dbreeze::TextCasing::Turkic,
        text_search_config: TextSearchConfiguration {
            maximal_word_size: 5,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut tx = db.get_transaction()?;
    // The high surrogate ends a five-unit chunk. The next segment is
    // shorter than the requested minimum and contributes no suffix.
    let units = [73, 73, 73, 73, 0xd801, 0xdc00, 88, 89];
    let mut doc = Utf16Document::new(b"id", &units, &[]);
    doc.minimum = 4;
    tx.text_stage_utf16_deferred("s", doc)?;
    tx.text_batch(
        "s",
        &[Document {
            op: TextOperation::Append,
            ..Document::new(b"id", "", "added")
        }],
    )?;
    assert_eq!(
        tx.text_get_searchables("s", b"id")?,
        ["ıııı�".to_string(), "ııı�".to_string(), "added".to_string()].into()
    );
    tx.commit()?;
    drop(tx);
    db.wait_for_text_indexing()?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.text_get_searchables("s", b"id")?.len(), 3);
    Ok(())
}

#[test]
fn culture_names_and_raw_lowercase_preserve_the_clr_mapping() {
    use dbreeze::TextCasing::{self, Invariant, Standard, Turkic};
    for (name, expected) in [
        ("", Invariant),
        ("ru-ru", Standard),
        ("ZH-hant-HK", Standard),
        ("en-US-POSIX", Standard),
        ("AZ-CYRL-az", Turkic),
        ("tr-CY", Turkic),
        ("TR", Turkic),
    ] {
        assert_eq!(
            TextCasing::from_culture_name(name),
            Some(expected),
            "{name}"
        );
    }
    for name in [" ", "invariant", "en_US", "tr-other", "zz", "İ", "en-US\0"] {
        assert_eq!(TextCasing::from_culture_name(name), None, "{name}");
    }
    let units = [0xd800, 73, 0xdc00, 0xd801, 0xdc00, 0x130, 0x3a3, 0xdfff];
    for (profile, ascii, dotted) in [
        (Invariant, 105, 0x130),
        (Standard, 105, 105),
        (Turkic, 0x131, 105),
    ] {
        assert_eq!(
            profile.lowercase_utf16(&units),
            [0xd800, ascii, 0xdc00, 0xd801, 0xdc28, dotted, 0x3c3, 0xdfff]
        );
    }
}

#[test]
fn raw_query_groups_before_the_utf8_replacement_fallback() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert("s", &[1], "", "�abc")?;
        tx.text_insert("s", &[2], "", "�abcdef")?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let mut table = tx.text_search_table("s")?;
    for a in [0xd800, 0xdc00, 0xfffd] {
        for b in [0xd800, 0xdc00, 0xfffd] {
            let prefix = [a, 65, 66, 67];
            let exact = [b, 97, 98, 99];
            for all in [true, false] {
                let expected: &[u8] = if a == b || !all { &[2, 1] } else { &[1] };
                let blocks = [
                    TextBlock::block_utf16(&prefix, &exact, all),
                    TextBlock::from_words_utf16(
                        [prefix.as_slice(), &[97, 32, 98, 99], &[9, 97, 98]],
                        [exact],
                        all,
                    ),
                ];
                for block in blocks {
                    let ids = table
                        .search(&block)?
                        .document_ids()
                        .map(|id| id[0])
                        .collect::<Vec<_>>();
                    assert_eq!(ids, expected);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn clr_text_arrays_preserve_nulls_copy_keys_and_replace_lone_surrogates() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut key = [33; 24];
    let mut iv = [255; 16];
    let c = WabiStreamCrypto::new_net8(Some(&key), Some(&iv))?;
    key.fill(0);
    iv.fill(0);
    let stream: &dyn TextStreamCrypto = &c;
    let raw = stream.text_encrypt_net8(Some(&[0xd800, 0, 0xdc00]))?;
    assert_eq!(
        stream.text_decrypt_net8(Some(&raw))?.as_deref(),
        Some("�\0�")
    );
    assert_eq!(
        raw,
        WabiStreamCrypto::new(&[33; 24], [255; 16])?.text_encrypt("�\0�")?
    );
    assert_eq!(stream.text_decrypt_net8(None)?, None);
    assert_eq!(stream.text_decrypt_net8(Some(&[]))?, Some(String::new()));
    assert_eq!(
        FieldError::from_io(&stream.text_encrypt_net8(None).unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    assert_eq!(c.helper_text_encryptor_hex_net8(None, true)?, None);
    assert_eq!(
        c.helper_text_encryptor_hex_net8(Some(&[0x85, 0xa0]), false)?
            .as_deref(),
        Some("\u{85}\u{a0}")
    );
    assert_eq!(
        FieldError::from_io(
            &c.helper_text_encryptor_hex_net8(Some(&[0xdc00, 48]), false)
                .unwrap_err()
        ),
        Some(FieldError::Format)
    );
    Ok(())
}

#[test]
fn clr_text_key_constructor_order_and_default_fields() -> Result<()> {
    use dbreeze::{text_search::Net8AesKeyInfo, utils::FieldError};
    let mut info = Net8AesKeyInfo::default();
    assert!(info.key.is_none() && info.iv.is_none());
    let failure = |c: Result<WabiStreamCrypto>| FieldError::from_io(&c.unwrap_err()).unwrap();
    info.key = Some(vec![0xd800]);
    assert_eq!(failure(info.cipher()), FieldError::ArgumentNull);
    info.iv = Some(Vec::new());
    assert_eq!(failure(info.cipher()), FieldError::Format);
    info.key = Some(vec![48; 32]);
    assert_eq!(failure(info.cipher()), FieldError::ArgumentNull);
    info.iv = Some(vec![48; 30]);
    assert_eq!(failure(info.cipher()), FieldError::Argument);
    info.iv = Some(vec![48; 32]);
    let c = info.cipher()?;
    assert_eq!(format!("{c:?}"), "WabiStreamCrypto(redacted)");
    Ok(())
}

#[test]
fn clr_blocks_share_limits_keep_nonempty_composites_and_resolve_late_bounds() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    for (id, text) in [
        (1, "red alp"),
        (2, "green alpha"),
        (3, "red green alpine"),
        (4, "blue alps"),
    ] {
        t.text_insert("s", &[id], "", text)?;
    }
    t.commit()?;
    let mut s = t.text_search_table_net8("s")?;
    s.noisy_quantity = 1;
    let a = s.block(None, Some("red"), true, false);
    let b = s.block_and(None, Some("blue"), false);
    let composite = s.or_words(&b, Some(""), Some("green"), true, false)?;
    let narrow = s.and(&a, Some(&composite), false)?;
    let filtered = s.and(&a, Some(&composite), true)?;
    let empty = s.block_or(None, None, false);
    let empty_pair = s.or(&empty, Some(&empty), false)?;
    let skipped = s.and(&a, Some(&empty_pair), true)?;
    let absent = s.or_words(&empty, Some(""), Some("absent"), true, false)?;
    let no_matches = s.and(&a, Some(&absent), true)?;
    let prefix = s.block_or(Some("alp"), None, false);
    assert_eq!(
        s.document_ids(&narrow)?.collect::<Result<Vec<_>>>()?,
        [vec![3]]
    );
    assert!(s.search_criteria_is_noisy);
    assert_eq!(
        s.document_ids(&filtered)?.collect::<Result<Vec<_>>>()?,
        [vec![3]]
    );
    assert!(s.document_ids(&no_matches)?.next().is_none());
    assert_eq!(
        s.document_ids(&skipped)?.collect::<Result<Vec<_>>>()?,
        [vec![3], vec![1]]
    );
    s.external_document_id_start = Some(vec![3]);
    assert_eq!(
        s.document_ids(&skipped)?.collect::<Result<Vec<_>>>()?,
        [vec![3], vec![1]]
    );
    s.search_criteria_is_noisy = false;
    s.noisy_quantity = 100;
    let same = s.block_and(Some("alp"), None, false);
    assert_eq!(
        s.document_ids(&prefix)?.collect::<Result<Vec<_>>>()?,
        [vec![1]]
    );
    assert_eq!(
        s.document_ids(&same)?.collect::<Result<Vec<_>>>()?,
        [vec![1]]
    );
    assert!(!s.search_criteria_is_noisy);
    assert_eq!(
        s.document_ids(&skipped)?.collect::<Result<Vec<_>>>()?,
        [vec![3], vec![1]]
    );
    Ok(())
}

#[test]
fn clr_block_aliases_keep_the_first_owner() -> Result<()> {
    use dbreeze::text_search::Net8TextBlock;
    let db = DBreezeEngine::memory()?;
    let t = db.get_transaction()?;
    let detached = Net8TextBlock::block_or(Some("abc"), Some(""));
    let alias = detached.clone();
    {
        let mut table = t.text_search_table_net8("s")?;
        assert!(table.document_ids(&alias).is_err());
        let a = table.block_and(None, None, false);
        table.or(&a, Some(&detached), false)?;
        assert!(table.document_ids(&alias)?.next().is_none());
        assert!(table.or(&a, None, true).is_err());
    }
    let mut other = t.text_search_table_net8("s")?;
    let first = other.block_and(None, None, false);
    assert!(other.or(&first, Some(&alias), false).is_err());
    assert!(other.document_ids(&alias).is_err());
    Ok(())
}

#[test]
fn clr_deep_logical_chains_scan_sparse_bits_in_both_directions() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    for i in 1..=83 {
        let term = if matches!(i, 1 | 7 | 8 | 9 | 16 | 64 | 80 | 83) {
            "token"
        } else {
            "other"
        };
        t.text_insert("s", &[i], "", term)?;
    }
    t.commit()?;
    let mut s = t.text_search_table_net8("s")?;
    let a = s.block_utf16(
        &[],
        &"token".encode_utf16().collect::<Vec<_>>(),
        true,
        false,
    );
    let mut chain = a.clone();
    for _ in 0..4096 {
        chain = s.or(&chain, Some(&a), false)?;
    }
    let mut ids = vec![1, 7, 8, 9, 16, 64, 80, 83];
    for descending in [false, true] {
        s.descending = descending;
        if descending {
            ids.reverse();
        }
        let actual = s
            .document_ids(&chain)?
            .map(|row| row.map(|id| id[0]))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(actual, ids);
    }
    Ok(())
}

#[test]
fn text_cache_replay_retains_ids_on_empty_commit_only_for_the_selected_table() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.synchronize_tables(&["s", "ordinary"])?;
    t.enable_text_cache_replay_net8("s")?;
    for table in ["s", "ordinary"] {
        t.text_append_net8(Some(table), Some(&[1]), None, Some("red"), false, 3, false)?;
    }
    t.commit()?;
    assert!(t.text_get_searchables("s", &[1])?.contains("red"));
    t.commit()?;
    drop(t);
    let t = db.get_transaction()?;
    let key = vec![128u8, 0, 0, 1, 0];
    let lists = t.select_table("s", 3u8, 0)?;
    let row = lists.select_row::<_, Vec<u8>>(key)?;
    assert!(row.exists() && row.value()?.is_none());
    assert_eq!(
        t.text_search("s", "", "red", false)?.document_ids().count(),
        1
    );
    assert!(t.text_get_searchables("ordinary", &[1])?.contains("red"));
    Ok(())
}

#[test]
fn text_cache_replay_can_follow_a_reference_deleted_by_an_earlier_commit() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let table = Some("s");
    let mut seed = db.get_transaction()?;
    seed.text_insert_net8(table, Some(&[1]), None, Some("red alpha"), false, 3)?;
    seed.text_insert_net8(table, Some(&[3]), None, Some("green"), false, 3)?;
    seed.commit()?;
    drop(seed);
    let mut t = db.get_transaction()?;
    t.enable_text_cache_replay_net8("s")?;
    t.text_insert_net8(table, Some(&[1]), None, Some("blue"), false, 3)?;
    t.commit()?;
    t.text_insert_net8(table, Some(&[1]), None, Some("red alpha"), false, 3)?;
    t.commit()?;
    drop(t);
    let t = db.get_transaction()?;
    assert_eq!(
        t.text_get_searchables("s", &[1])?,
        ["alpha".to_owned(), "red".to_owned()].into()
    );
    for (word, count) in [("alpha", 0), ("red", 0), ("blue", 1), ("green", 1)] {
        assert_eq!(
            t.text_search("s", "", word, false)?.document_ids().count(),
            count,
            "{word}"
        );
    }
    Ok(())
}

#[test]
fn text_cache_replay_after_first_rollback_keeps_only_index_records() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.enable_text_cache_replay_net8("s")?;
    t.text_insert_net8(Some("s"), Some(&[1]), None, Some("red"), false, 3)?;
    t.rollback_net8()?;
    t.text_insert_net8(Some("s"), Some(&[2]), None, Some("blue"), false, 3)?;
    assert_eq!(t.count("s")?, 0);
    t.commit()?;
    drop(t);
    let t = db.get_transaction()?;
    assert_eq!(t.count("s")?, 5);
    for k in [1u8, 2, 3, 14] {
        assert!(!t.select::<_, Vec<u8>>("s", k)?.exists());
    }
    assert_eq!(t.select_table("s", 10u8, 0)?.count(), 1);
    let refs = t.select_table("s", 20u8, 0)?;
    assert!(refs.select::<Vec<u8>>("blue")?.is_some());
    assert!(refs.select::<Vec<u8>>("red")?.is_none());
    assert_eq!(
        t.text_search("s", "", "blue", false)?
            .document_ids()
            .count(),
        0
    );
    Ok(())
}

#[test]
fn native_text_edits_rollback_and_drop_discard_replayed_state() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for mode in ["rollback", "native", "drop", "defer"] {
        let mut t = db.get_transaction()?;
        t.enable_text_cache_replay_net8(mode)?;
        t.text_insert_net8(Some(mode), Some(&[1]), None, Some("red"), false, 3)?;
        t.rollback_net8()?;
        match mode {
            "rollback" => {
                t.rollback();
                t.text_insert_net8(Some(mode), Some(&[2]), None, Some("blue"), false, 3)?;
            }
            "native" => t.text_insert(mode, &[2], "", "blue")?,
            "defer" => t.text_insert_net8(Some(mode), Some(&[2]), None, Some("blue"), true, 3)?,
            _ => t.text_insert_net8(Some(mode), Some(&[2]), None, Some("blue"), false, 3)?,
        }
        if mode != "drop" {
            t.commit()?;
            t.commit()?;
        }
        drop(t);
        db.wait_for_text_indexing()?;
        let t = db.get_transaction()?;
        if mode == "drop" {
            assert_eq!(t.count(mode)?, 0);
        } else {
            assert!(t.text_get_searchables(mode, &[2])?.contains("blue"));
            assert_eq!(t.select_table(mode, 1u8, 0)?.count(), 1);
        }
    }
    Ok(())
}

#[test]
fn clr_text_writes_keep_visible_ids_before_indexing_and_after_repeated_commit() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let table = Some("docs");
    let a = [9u8];
    let b = [9u8];
    let ids: &[Option<&[u8]>] = &[Some(&a), None, Some(&b), Some(&[42])];
    t.text_append_net8(table, Some(&a), None, Some("Red"), false, i32::MIN, true)?;
    let rows = t.text_get_documents_searchables_net8(table, Some(ids))?;
    assert_eq!(rows.len(), 2);
    assert!(std::ptr::eq(rows[0].0, a.as_slice()));
    assert!(std::ptr::eq(rows[1].0, b.as_slice()));
    assert!(rows.iter().all(|row| row.1.is_empty()));
    assert!(!t.select::<_, i32>("docs", 14u8)?.exists());
    assert_eq!(t.select_table("docs", 3u8, 0)?.count(), 1);
    assert_eq!(
        t.text_search("docs", "", "red", false)?
            .document_ids()
            .count(),
        0
    );
    t.commit()?;
    t.commit()?;
    assert!(t.text_get_searchables("docs", &a)?.contains("red"));
    t.text_remove_all_net8(table, Some(&a), false)?;
    t.rollback();
    t.text_insert_net8(table, Some(&[42]), Some(""), Some("blue"), false, 3)?;
    t.commit()?;
    drop(t);
    let r = db.get_transaction()?;
    let saved = r.text_get_documents_searchables_net8(table, Some(ids))?;
    assert_eq!(saved.len(), 3);
    assert!(saved[0].1.contains("red") && saved[2].1.contains("blue"));
    Ok(())
}

#[test]
fn clr_and_buffered_writes_share_id_order_and_flush_markers_once() -> Result<()> {
    use dbreeze::text_search::Utf16Document;
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let name = Some("s");
    t.text_insert_deferred("s", &[8], "", "first")?;
    t.text_insert_net8(name, Some(&[2]), None, Some("second"), true, 3)?;
    t.text_stage_utf16(
        "s",
        Utf16Document::new(&[5], &[], &"third".encode_utf16().collect::<Vec<_>>()),
    )?;
    t.text_append_net8(name, Some(&[8]), Some(""), Some("last"), false, 3, false)?;
    assert_eq!(t.select_table("s", 3u8, 0)?.count(), 3);
    for (id, n) in [(8u8, 1), (2, 2), (5, 3)] {
        assert_eq!(
            t.select_table("s", 1u8, 0)?.select::<i32>(vec![id])?,
            Some(n)
        );
    }
    t.text_batch("s", &[])?;
    assert!(t.text_get_searchables("s", &[8])?.contains("last"));
    assert!(t.text_get_searchables("s", &[8])?.contains("first"));
    t.commit()?;
    drop(t);
    assert_eq!(db.pending_index_tasks()?, 0);
    let mut t = db.get_transaction()?;
    t.text_remove_net8(name, Some(&[8]), Some("last"), true, 0)?;
    t.text_insert_net8(name, Some(&[5]), None, Some("new"), true, 3)?;
    t.commit()?;
    drop(t);
    db.wait_for_text_indexing()?;
    let t = db.get_transaction()?;
    assert_eq!(
        t.text_get_searchables("s", &[8])?,
        ["first".to_owned()].into()
    );
    assert!(t.text_get_searchables("s", &[2])?.contains("second"));
    assert!(t.text_get_searchables("s", &[5])?.contains("new"));
    Ok(())
}

#[test]
fn clr_signed_text_limits_fail_at_the_matching_boundary() -> Result<()> {
    use dbreeze::{text_search::Net8TextSearchConfiguration, utils::FieldError};
    for wrong_max in [false, true] {
        let cfg = Net8TextSearchConfiguration {
            maximal_word_size: if wrong_max { -1 } else { 4 },
            quantity_of_words_in_block: -1,
            minimal_block_reserve_in_bytes: i32::MIN,
            ..Default::default()
        };
        let db = DBreezeEngine::with_config(Configuration {
            text_search_config: cfg.into(),
            ..Default::default()
        })?;
        let mut t = db.get_transaction()?;
        t.text_insert_net8(None, Some(&[2]), None, Some("red"), false, 3)?;
        t.text_append_net8(Some("s"), Some(&[2]), None, None, false, 3, true)?;
        let edit = t.text_insert_net8(Some("s"), Some(&[2]), None, Some("red"), false, 3);
        if wrong_max {
            assert_eq!(
                FieldError::from_io(&edit.unwrap_err()),
                Some(FieldError::ArgumentOutOfRange)
            );
        } else {
            edit?;
            assert_eq!(
                FieldError::from_io(&t.commit().unwrap_err()),
                Some(FieldError::InvalidOperation)
            );
            assert_eq!(
                FieldError::from_io(&t.commit().unwrap_err()),
                Some(FieldError::InvalidOperation)
            );
            t.rollback();
        }
        t.commit()?;
        assert_eq!(t.count("s")?, 0);
    }
    Ok(())
}
