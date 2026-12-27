use dbreeze::{
    objects::ObjectIndex,
    text_search::{Document, TextOperation},
    *,
};
#[test]
fn vectors_graph_and_history() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    let items = (0..128)
        .map(|i| (i, vec![1.0f64, i as f64 / 128., 1.0]))
        .collect::<Vec<_>>();
    t.vectors_insert("v", &items)?;
    t.commit()?;
    assert_eq!(t.vectors_count("v", false)?, 128);
    assert_eq!(
        t.vectors_get_all::<f64>("v", true)?
            .collect::<Result<Vec<_>>>()?
            .len(),
        128
    );
    let hit = t.vectors_search_similar("v", &items[75].1, 5, true)?;
    assert_eq!(hit[0].0, 75);
    t.vectors_remove("v", &[75])?;
    assert!(
        t.vectors_get_by_external_id::<f64>("v", &[75], true)?
            .is_empty()
    );
    t.vectors_insert("v", &[(75, vec![1f64, 0., 0.])])?;
    t.commit()?;
    assert_eq!(t.vectors_count("v", true)?, 1);
    assert_eq!(t.vectors_count("v", false)?, 128);
    assert!(
        t.vectors_insert("v", &[(99, vec![f64::NAN, 0., 0.])])
            .is_err()
    );
    Ok(())
}
#[test]
fn text_and_objects() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["text", "objects"])?;
    t.text_batch(
        "text",
        &[
            Document::new(b"a", "Coffee please", "brown"),
            Document::new(b"b", "coffee and milk", "white"),
        ],
    )?;
    let hits = t
        .text_search("text", "off", "", false)?
        .exclude(&t.text_search("text", "", "white", false)?);
    assert_eq!(hits.document_ids().collect::<Vec<_>>(), [b"a".to_vec()]);
    let mut update = Document::new(b"b", "", "white");
    update.op = TextOperation::Remove;
    t.text_batch("text", &[update])?;
    assert!(!t.text_get_searchables("text", b"b")?.contains("white"));
    let id = t.object_get_new_identity("objects", None, 2)?;
    let addr = t.object_insert(
        "objects",
        "hello",
        ObjectIndex::new(1, id)?,
        &[ObjectIndex::new(2, "name")?],
    )?;
    t.commit()?;
    assert_eq!(
        t.object_get_by_fixed_address::<String>("objects", addr)?
            .entity,
        "hello"
    );
    assert!(t.object_remove("objects", ObjectIndex::new(1, id)?.bytes())?);
    // Index changes are buffered until the transaction's sorter is flushed.
    assert_eq!(t.count("objects")?, 3);
    t.flush(Some("objects"))?;
    assert_eq!(t.count("objects")?, 1);
    Ok(())
}
#[test]
fn batch_merge_and_collections() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["a", "b", "d"])?;
    t.insert_random_key_sorter("a", 1, "abc")?;
    t.remove_random_key_sorter("a", 1)?;
    t.insert_random_key_sorter("a", 1, "def")?;
    t.insert_random_key_sorter("b", 0, "b")?;
    t.insert_random_key_sorter("b", 2, "bb")?;
    t.insert_dictionary("d", Some((b"root", 1)), [(10, "one"), (11, "two")], true)?;
    t.insert_hash_set("d", Some((b"root", 0)), [1, 2], true)?;
    assert_eq!(t.count("a")?, 0);
    t.commit()?;
    assert_eq!(t.select_hash_set::<i32>("d", Some((b"root", 0)))?.len(), 2);
    assert_eq!(
        t.select_dictionary::<i32, String>("d", Some((b"root", 1)))?[&10].as_deref(),
        Some("one")
    );
    let rows = t
        .multi_scan::<i32, String>(&["a", "missing", "b"], Scan::default())?
        .map(|r| r.map(|r| r.key))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(rows, [0, 1, 2]);
    t.insert("a", 1, "new")?;
    assert_eq!(
        t.select_committed::<_, String>("a", 1)?.value()?.unwrap(),
        "def"
    );
    t.rollback();
    let mut scan = t.scan::<i32, String>("b", Scan::default().start(2, true)?.leading(1))?;
    assert_eq!(scan.next().unwrap()?.key, 0);
    assert_eq!(scan.next().unwrap()?.key, 2);
    let mut scan = t.scan::<i32, String>("b", Scan::default().skip(8))?;
    assert!(scan.next().is_none());
    assert!(scan.next().is_none());
    Ok(())
}
#[test]
fn backup_chain() -> Result<()> {
    let dir = std::path::PathBuf::from(".artifacts/test").join(format!(
        "backup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let db = dir.join("db");
    let archives = dir.join("archives");
    let base = dir.join("base");
    let end = dir.join("end");
    std::fs::create_dir_all(&archives)?;
    for n in 1..=2 {
        {
            let e = DBreezeEngine::open(&db)?;
            let mut t = e.get_transaction()?;
            t.insert("users", n, n)?;
            t.commit()?;
        }
        backup::write_changes(
            &db,
            if n == 2 { Some(&base) } else { None },
            &archives.join(format!("dbreeze_ibp_{n}.ibp")),
        )?;
        backup::restore(&archives, if n == 1 { &base } else { &end })?;
    }
    let e = DBreezeEngine::open(end)?;
    assert_eq!(e.get_transaction()?.count("users")?, 2);
    Ok(())
}

#[test]
fn transaction_methods_always_use_the_owned_sorter() -> Result<()> {
    let a = DBreezeEngine::memory()?;
    let b = DBreezeEngine::memory()?;
    for action in ["commit", "rollback", "dispose", "drop"] {
        for replacement in ["other", "empty", "null"] {
            let table = &format!("{action}-{replacement}");
            let mut donor = b.get_transaction()?;
            donor.insert_random_key_sorter(table, 3, 33)?;
            {
                let mut tx = a.get_transaction()?;
                tx.insert_random_key_sorter(table, 1, 11)?;
                tx.insert_random_key_sorter(table, 5, 55)?;
                let assigned = match replacement {
                    "other" => Some(donor.random_key_sorter()),
                    "empty" => Some(RandomKeySorter::detached()),
                    _ => None,
                };
                let mut field = tx.with_random_key_sorter_net8(assigned);
                field.remove_random_key_sorter(table, 5)?;
                field.insert_random_key_sorter(table, 2, 22)?;
                match action {
                    "dispose" => field.dispose()?,
                    "drop" => drop(field),
                    _ => {
                        if action == "commit" {
                            field.commit()?;
                        } else {
                            field.rollback_net8()?;
                        }
                        assert_eq!(field.random_key_sorter().is_some(), replacement != "null");
                        field.original_sorter().insert(table, 4, 44)?;
                        field.commit()?;
                    }
                }
            }
            assert!(!donor.select::<_, i32>(table, 3)?.exists());
            donor.commit()?;
            assert_eq!(donor.count(table)?, 1);
            assert_eq!(donor.select::<_, i32>(table, 3)?.value()?, Some(33));
            let tx = a.get_transaction()?;
            let keys = tx
                .select_forward::<i32, i32>(table)?
                .map(|r| r.map(|row| row.key))
                .collect::<Result<Vec<_>>>()?;
            let expected: &[i32] = match action {
                "commit" => &[1, 2, 4],
                "rollback" => &[4],
                _ => &[],
            };
            assert_eq!(keys, expected);
        }
    }
    let mut donor = b.get_transaction()?;
    let mut tx = a.get_transaction()?;
    tx.insert_random_key_sorter("separate", 1, 11)?;
    let mut field = tx.with_random_key_sorter_net8(Some(donor.random_key_sorter()));
    let direct = field.random_key_sorter().unwrap();
    direct.insert("separate", 2, 22)?;
    direct.flush(None)?;
    field.rollback_net8()?;
    drop(field);
    assert_eq!(donor.select::<_, i32>("separate", 2)?.value()?, Some(22));
    donor.commit()?;
    assert_eq!(a.get_transaction()?.count("separate")?, 0);
    Ok(())
}

#[test]
fn replacing_a_sorter_routes_flush_to_the_donor_and_keeps_the_original_queue() -> Result<()> {
    let a = DBreezeEngine::memory()?;
    let b = DBreezeEngine::memory()?;
    let mut tx = a.get_transaction()?;
    let mut donor = b.get_transaction()?;
    tx.insert("t", 1, 11)?;
    tx.insert_random_key_sorter("t", 2, 22)?;
    {
        let mut active = tx.with_random_key_sorter_replay_net8(Some(donor.random_key_sorter()));
        active.insert_random_key_sorter("t", 3, 33)?;
        active.original_sorter().insert("t", 4, 44)?;
        active.commit()?;
        assert_eq!(active.transaction().count("t")?, 1);
        let mut original = active.restore();
        original.commit()?;
        assert_eq!(original.count("t")?, 3);
    }
    assert_eq!(donor.select::<i32, i32>("t", 3)?.value()?, Some(33));
    donor.rollback();
    assert_eq!(donor.count("t")?, 0);
    assert_eq!(a.get_transaction()?.count("t")?, 3);
    Ok(())
}

#[test]
fn replacing_a_sorter_resets_only_the_assigned_unflushed_buffer() -> Result<()> {
    let a = DBreezeEngine::memory()?;
    let b = DBreezeEngine::memory()?;
    for end in 0..4 {
        let tx = a.get_transaction()?;
        let mut donor = b.get_transaction()?;
        donor.insert_random_key_sorter("b", end, end)?;
        let mut field = tx.with_random_key_sorter_replay_net8(Some(donor.random_key_sorter()));
        match end {
            0 => field.dispose()?,
            1 => drop(field),
            2 => {
                field.rollback_net8()?;
                drop(field.restore());
            }
            _ => {
                assert!(field.set_random_key_sorter(None).is_some());
                drop(field.restore());
            }
        }
        donor.commit()?;
        assert_eq!(donor.select::<i32, i32>("b", end)?.exists(), end == 3);
    }
    Ok(())
}

#[test]
fn null_sorter_checks_commit_before_and_rollback_after_the_local_write() -> Result<()> {
    use dbreeze::utils::FieldError;
    let a = DBreezeEngine::memory()?;
    let mut tx = a.get_transaction()?;
    tx.insert("t", 1, 3)?;
    tx.insert_random_key_sorter("t", 2, 4)?;
    let mut field = tx.with_random_key_sorter_replay_net8(None);
    assert_eq!(
        FieldError::from_io(&field.commit().unwrap_err()),
        Some(FieldError::NullReference)
    );
    assert_eq!(field.transaction().count("t")?, 1);
    assert_eq!(
        FieldError::from_io(&field.rollback_net8().unwrap_err()),
        Some(FieldError::NullReference)
    );
    assert_eq!(field.transaction().count("t")?, 0);
    let mut tx = field.restore();
    tx.commit()?;
    assert_eq!(tx.select::<i32, i32>("t", 2)?.value()?, Some(4));
    let err = tx
        .with_random_key_sorter_replay_net8(None)
        .dispose()
        .unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    assert_eq!(a.get_transaction()?.count("t")?, 1);
    Ok(())
}
