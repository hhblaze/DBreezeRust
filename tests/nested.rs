use dbreeze::{BlockAddress, DBreezeEngine, Result, Scan, objects::ObjectIndex};
use std::collections::{BTreeMap, HashSet};

fn path() -> std::path::PathBuf {
    std::path::PathBuf::from(".artifacts/test").join(format!(
        "nested-{}-{:?}-{}",
        std::process::id(),
        std::thread::current().id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn nested_scans_preserve_null_empty_and_inline_boundaries() -> Result<()> {
    let values = [
        None,
        Some(vec![]),
        Some(vec![1_u8]),
        Some(vec![2; 16]),
        Some(vec![3; 17]),
    ];
    for disk in [false, true] {
        let p = path();
        {
            let db = if disk {
                DBreezeEngine::open(&p)?
            } else {
                DBreezeEngine::memory()?
            };
            {
                let mut tx = db.get_transaction()?;
                let mut child = tx.insert_table("n", 42_u8, 0)?;
                for (i, value) in values.iter().enumerate() {
                    child.insert(i as i32, value.clone())?;
                }
                tx.commit()?;
            }
            let tx = db.get_transaction()?;
            let child = tx.select_table("n", 42_u8, 0)?;
            for (scan, eager) in [
                (Scan::default(), false),
                (Scan::default().eager(), true),
                (Scan::default().eager().pin_snapshot(), true),
            ] {
                let mut rows = child.scan::<i32, Vec<u8>>(scan);
                for (i, value) in values.iter().enumerate() {
                    let row = rows.next().unwrap()?;
                    assert_eq!(row.key, i as i32);
                    assert!(row.exists());
                    assert_eq!(row.is_value_loaded(), eager);
                    assert_eq!(row.value_bytes()?, value.as_deref());
                    assert_eq!(row.value()?.as_ref(), value.as_ref());
                }
                assert!(rows.next().is_none());
            }
        }
        if disk {
            std::fs::remove_dir_all(p)?;
        }
    }
    Ok(())
}

#[test]
fn nested_partial_write_reports_the_existing_key_like_144() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", 10, "test")?;
    assert!(tx.insert_part("t", 10, "EA", 1)?.was_updated);
    {
        let mut nested = tx.insert_table("t", 20, 0)?;
        nested.insert(1, "test")?;
        let partial = nested.insert_part(1, "EA", 1)?;
        assert!(partial.was_updated);
        assert_eq!(
            nested
                .select_direct::<i32, String>(partial.pointer)?
                .value()?
                .as_deref(),
            Some("tEAt")
        );
        assert!(nested.insert_part_with_status(1, "o", 2)?.was_updated);
        assert!(!nested.insert_part(2, "A", 2)?.was_updated);
        assert_eq!(nested.select::<Vec<u8>>(2)?, Some(vec![0, 0, b'A']));
        assert!(nested.insert_part(2, "B", 80)?.was_updated);
        assert!(!nested.insert_part_with_status(3, "C", 0)?.was_updated);
    }
    tx.commit()?;
    assert_eq!(
        tx.select_table("t", 20, 0)?.select::<String>(1)?.as_deref(),
        Some("tEot")
    );
    Ok(())
}

#[test]
fn nested_read_scopes_siblings_and_rollback() -> Result<()> {
    let path = path();
    let db = DBreezeEngine::open(&path)?;
    let mut tx = db.get_transaction()?;
    {
        let mut top = tx.insert_table("deep", "root", 2)?;
        top.insert("hello", 1)?;
        top.get_table("parent", 0)?.insert(1, "keep")?;
        let mut child = top.get_table("parent", 3)?;
        let mut leaf = child.get_table("node", 1)?;
        leaf.insert_dictionary([(1, "one"), (2, "two"), (3, "three")], true)?;
        assert_eq!(leaf.count(), 3);
        assert!(
            leaf.scan::<i32, String>(Scan::default().committed())
                .next()
                .is_none()
        );
        assert_eq!(leaf.min::<i32, String>()?.unwrap().key, 1);
        assert_eq!(leaf.max::<i32, String>()?.unwrap().key, 3);
    }
    tx.commit()?;
    {
        let mut top = tx.insert_table("deep", "root", 2)?;
        let mut child = top.get_table("parent", 3)?;
        let mut leaf = child.get_table("node", 1)?;
        let ptr = leaf.select_row::<_, String>(1)?.link_to_value().unwrap();
        let skipped = leaf.insert_or_skip(1, "x", true)?;
        assert!(skipped.was_updated);
        assert_eq!(skipped.pointer, ptr);
        assert_eq!(leaf.insert_part(1, "ONE", 0)?.pointer, ptr);
        assert_eq!(
            leaf.select_direct::<i32, String>(ptr)?.value()?.as_deref(),
            Some("ONE")
        );
        assert_eq!(leaf.remove_returning(3)?, Some(Some(b"three".to_vec())));
        let moved = leaf.change_key(2, 7)?.unwrap();
        assert_eq!(leaf.select_direct::<i32, String>(moved)?.key, 7);
        let old = leaf
            .scan::<i32, String>(Scan::default().committed())
            .map(|r| r?.value().map(|v| v.unwrap()))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(old, ["one", "two", "three"]);
        assert_eq!(
            leaf.scan::<i32, String>(Scan::default().backward())
                .map(|r| r.map(|row| row.key))
                .collect::<Result<Vec<_>>>()?,
            [7, 1]
        );
    }
    let top = tx.select_table("deep", "root", 2)?;
    assert_eq!(
        top.get_table("parent", 0)?.select::<String>(1)?.as_deref(),
        Some("keep")
    );
    let leaf = top.get_table("parent", 3)?.get_table("node", 1)?;
    assert_eq!(leaf.select::<String>(1)?.as_deref(), Some("ONE"));
    assert_eq!(
        leaf.committed()?.select::<String>(1)?.as_deref(),
        Some("one")
    );
    assert_eq!(
        tx.select_table_committed("deep", "root", 2)?
            .get_table("parent", 3)?
            .get_table("node", 1)?
            .count(),
        3
    );
    drop((leaf, top));
    tx.rollback();
    assert_eq!(
        tx.select_table("deep", "root", 2)?
            .get_table("parent", 3)?
            .get_table("node", 1)?
            .count(),
        3
    );
    {
        let mut top = tx.insert_table("deep", "root", 2)?;
        let mut child = top.get_table("parent", 3)?;
        child.get_table("node", 1)?.remove_all_keys()?;
        child
            .get_table("node", 2)?
            .insert_hash_set([4, 5, 6, 6], true)?;
        child
            .get_table("node", 3)?
            .insert_dictionary([(1, 2), (3, 4)], true)?;
    }
    tx.commit()?;
    drop(tx);
    drop(db);
    let db = DBreezeEngine::open(path)?;
    let tx = db.get_transaction()?;
    let top = tx.select::<_, Vec<u8>>("deep", "root")?.get_table(2)?;
    let child = top.get_table("parent", 3)?;
    assert_eq!(child.get_table("node", 1)?.count(), 0);
    assert_eq!(
        child.get_table("node", 2)?.select_hash_set::<i32>()?,
        HashSet::from([4, 5, 6])
    );
    assert_eq!(
        child
            .get_table("node", 3)?
            .select_dictionary::<i32, i32>()?,
        BTreeMap::from([(1, Some(2)), (3, Some(4))])
    );
    Ok(())
}
#[test]
fn lazy_and_eager_rows_read_object_and_block_offsets() -> Result<()> {
    let db = DBreezeEngine::open(path())?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "objects"])?;
    let fixed = tx.insert_data_block_with_fixed_address("records", None, "Alice")?;
    let ptr = tx.insert_data_block("records", "blob")?;
    let mut data = b"ABC".to_vec();
    data.extend(fixed);
    data.extend(ptr);
    tx.insert("records", 1, data)?;
    tx.insert_null("records", 2)?;
    let obj = ObjectIndex::new(1, 1)?;
    let key = obj.bytes();
    tx.object_insert("objects", "hello", obj, &[])?;
    tx.commit()?;
    let r = tx.select::<_, Vec<u8>>("records", 1)?;
    assert!(!r.is_value_loaded());
    assert_eq!(
        r.get_data_block_with_fixed_address::<String>(3)?.as_deref(),
        Some("Alice")
    );
    assert_eq!(r.get_data_block(19)?.as_deref(), Some(b"blob".as_slice()));
    assert!(!r.is_value_loaded());
    assert_eq!(r.value_bytes()?.unwrap().len(), 35);
    assert!(r.is_value_loaded());
    assert_eq!(r.get_value_part(19, usize::MAX)?.unwrap(), ptr);
    assert!(r.get_data_block(34).is_err());
    assert!(
        tx.select::<_, Vec<u8>>("records", 2)?
            .get_data_block(0)?
            .is_none()
    );
    assert_eq!(
        tx.select::<_, BlockAddress>("objects", key)?
            .object_get::<String>()?
            .unwrap()
            .entity,
        "hello"
    );
    assert!(
        tx.select::<_, BlockAddress>("objects", vec![2u8])?
            .object_get::<String>()?
            .is_none()
    );
    assert!(
        tx.scan::<i32, Vec<u8>>("records", Scan::default().eager())?
            .next()
            .unwrap()?
            .is_value_loaded()
    );
    tx.values_lazy_loading_is_on = false;
    assert!(tx.select::<_, Vec<u8>>("records", 1)?.is_value_loaded());
    assert!(
        tx.select_forward::<i32, Vec<u8>>("records")?
            .next()
            .unwrap()?
            .is_value_loaded()
    );
    assert!(
        tx.multi_scan::<i32, Vec<u8>>(&["records"], Scan::default())?
            .next()
            .unwrap()?
            .is_value_loaded()
    );
    let mut top = tx.insert_table("records", 4, 0)?;
    assert!(!top.values_lazy_loading_is_on);
    let addr = top.insert_data_block(None, "long")?;
    let addr = top.insert_data_block(Some(addr), "ok")?;
    top.insert(1, addr)?;
    assert!(top.select_row::<i32, BlockAddress>(1)?.is_value_loaded());
    assert_eq!(
        top.select_row::<i32, BlockAddress>(1)?
            .get_data_block(0)?
            .unwrap(),
        b"ok"
    );
    top.values_lazy_loading_is_on = true;
    assert!(!top.min::<i32, BlockAddress>()?.unwrap().is_value_loaded());
    Ok(())
}

#[test]
fn rollback_of_first_slot_does_not_detach_next_committed_child() -> Result<()> {
    for prior in [true, false] {
        let path = path();
        {
            let db = DBreezeEngine::open(&path)?;
            let mut tx = db.get_transaction()?;
            tx.insert_table("p", 1u8, 0)?.insert(1u8, 11)?;
            tx.rollback();
            if prior {
                drop(tx);
                tx = db.get_transaction()?;
            }
            tx.insert_table("p", 1u8, 0)?.insert(2u8, 22)?;
            tx.commit()?;
        }
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        let slot = tx.select_table("p", 1u8, 0)?;
        assert_eq!(slot.select::<i32>(1u8)?, None);
        assert_eq!(slot.select::<i32>(2u8)?, Some(22));
    }
    Ok(())
}

#[test]
fn current_slot_follows_commits_after_rollback_and_parent_relocation() -> Result<()> {
    use dbreeze::remote::{Remote, RemoteTablesHandler};
    use std::sync::Arc;
    for db in [
        DBreezeEngine::memory()?,
        DBreezeEngine::open(path())?,
        DBreezeEngine::with_config(dbreeze::Configuration {
            folder: Some("nested".into()),
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(path())?))),
            ..Default::default()
        })?,
    ] {
        for grow in [false, true] {
            let name = if grow { "grow" } else { "stable" };
            {
                let mut seed = db.get_transaction()?;
                let mut child = seed.insert_table(name, 42, 0)?;
                for (key, value) in [(1, "a"), (2, "b"), (7, "c")] {
                    child.insert(key, value)?;
                }
                seed.commit()?;
            }
            let reader = db.get_transaction()?;
            let child = reader.select_table(name, 42, 0)?;
            let mut peer = reader.select_table(name, 42, 0)?.committed()?;
            peer.values_lazy_loading_is_on = false;
            let loaded = peer.select_row::<_, String>(1)?;
            assert_eq!(loaded.value()?.as_deref(), Some("a"));
            assert_eq!(child.select::<String>(7)?.as_deref(), Some("c"));
            for commit in [false, true] {
                std::thread::scope(|s| {
                    s.spawn(|| -> Result<()> {
                        let mut tx = db.get_transaction()?;
                        let mut writer = tx.insert_table(name, 42, 0)?;
                        writer.insert(1, "x")?;
                        writer.remove_key(2)?;
                        for (key, value) in [(3, "d"), (7, "longer"), (8, "e"), (-1, "f")] {
                            writer.insert(key, value)?;
                        }
                        if grow {
                            tx.insert_table(name, 42, 2)?.insert(14, "new slot")?;
                        }
                        if commit {
                            tx.commit()?;
                        } else {
                            tx.rollback();
                        }
                        Ok(())
                    })
                    .join()
                    .unwrap()
                })?;
                let expected: &[(i32, &str)] = if commit {
                    &[(-1, "f"), (1, "x"), (3, "d"), (7, "longer"), (8, "e")]
                } else {
                    &[(1, "a"), (2, "b"), (7, "c")]
                };
                for view in [&child, &peer] {
                    for key in [2, 3, 7, -1, 1, 8, 2, 7] {
                        let want = expected.iter().find(|r| r.0 == key).map(|r| r.1);
                        assert_eq!(view.select::<String>(key)?.as_deref(), want);
                    }
                    assert_eq!(view.try_count()?, expected.len());
                    let scan = view
                        .scan::<i32, String>(Scan::default())
                        .collect::<Result<Vec<_>>>()?;
                    assert_eq!(scan.len(), expected.len());
                    for (row, &(key, value)) in scan.iter().zip(expected) {
                        assert_eq!(row.key, key);
                        assert_eq!(row.value()?.as_deref(), Some(value));
                    }
                }
                assert_eq!(loaded.value()?.as_deref(), Some("a"));
            }
        }
    }
    Ok(())
}

#[test]
fn nested_reads_refresh_the_point_path_and_scans_after_publication() -> Result<()> {
    for db in [DBreezeEngine::memory()?, DBreezeEngine::open(path())?] {
        let mut seed = db.get_transaction()?;
        let mut child = seed.insert_table("t", 42, 0)?;
        child.insert(1, 111)?;
        child.insert(2, 222)?;
        seed.commit()?;
        drop(seed);
        let reader = db.get_transaction()?;
        let held = reader.select_table("t", 42, 0)?;
        let cold = reader.select_table("t", 42, 0)?;
        let before = reader.select_table("t", 42, 0)?.pin_snapshot();
        let parent = reader.select::<_, Vec<u8>>("t", 42)?;
        let saved = reader.select::<_, Vec<u8>>("t", 42)?.pin_snapshot();
        let row = held.select_row::<_, i32>(1)?;
        let direct = held.select_direct::<i32, i32>(row.link_to_value().unwrap())?;
        let eager = held.min::<i32, i32>()?.unwrap();
        let scan = held
            .scan::<i32, i32>(Scan::default())
            .collect::<Result<Vec<_>>>()?;
        let mut fixed = held.scan::<i32, i32>(Scan::default().pin_snapshot());
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut tx = db.get_transaction()?;
                let mut child = tx.insert_table("t", 42, 0)?;
                child.insert(1, 333)?;
                child.remove_key(2)?;
                child.insert(3, 444)?;
                tx.commit()
            })
            .join()
            .unwrap()
        })?;
        assert_eq!(row.value()?, Some(333));
        assert_eq!(direct.value()?, Some(333));
        assert_eq!(eager.value()?, Some(111));
        assert_eq!(scan[0].value()?, Some(333));
        assert_eq!(scan[1].value()?, Some(222));
        assert_eq!(fixed.next().unwrap()?.value()?, Some(111));
        assert_eq!(fixed.next().unwrap()?.key, 2);
        assert_eq!(held.select::<i32>(1)?, Some(333));
        assert_eq!(held.select::<i32>(2)?, None);
        assert_eq!(held.select::<i32>(3)?, Some(444));
        assert_eq!(held.committed()?.select::<i32>(2)?, None);
        assert_eq!(held.select_hash_set::<i32>()?, HashSet::from([1, 3]));
        assert_eq!(
            held.select_dictionary::<i32, i32>()?,
            BTreeMap::from([(1, Some(333)), (3, Some(444))])
        );
        assert_eq!(held.max::<i32, i32>()?.unwrap().key, 3);
        assert_eq!(cold.select::<i32>(3)?, Some(444));
        let late = cold.committed()?.pin_snapshot();
        assert_eq!(late.select::<i32>(3)?, None);
        assert_eq!(late.select::<i32>(2)?, Some(222));
        assert_eq!(cold.select::<i32>(3)?, Some(444));
        assert_eq!(parent.get_table(0)?.select::<i32>(3)?, Some(444));
        assert_eq!(saved.get_table(0)?.select::<i32>(1)?, Some(111));
        assert_eq!(before.select::<i32>(1)?, Some(111));
        assert_eq!(before.max::<i32, i32>()?.unwrap().key, 2);
        assert_eq!(
            before
                .select_direct::<i32, i32>(row.link_to_value().unwrap())?
                .value()?,
            Some(111)
        );
    }
    Ok(())
}

#[test]
fn repeated_nested_writes_reuse_paths_survive_reopen_and_validate_counts() -> Result<()> {
    let dir = path();
    const N: i32 = 10_000;
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        let mut parent = tx.insert_table("orders", "root", 1)?;
        let mut child = parent.get_table("items", 0)?;
        for k in 0..N {
            child.insert((k * 7919) % N, k)?;
        }
        // Even a miss can have staged a path for a deletion.
        assert!(!child.remove_key(-1)?);
        assert_eq!(child.as_read().select::<i32>(0)?, Some(0));
        let address = child.select_row::<_, i32>(0)?.link_to_value().unwrap();
        child.insert(0, -1)?;
        assert_eq!(child.select_direct::<i32, i32>(address)?.value()?, Some(-1));
        child.as_read().validate()?;
        tx.commit()?;
    }
    let data = dir.join("10000001");
    let bytes = std::fs::metadata(&data)?.len();
    assert!(
        bytes < 1024 * 1024,
        "10k nested insertions grew to {bytes} bytes"
    );
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        let mut parent = tx.insert_table("orders", "root", 1)?;
        let mut child = parent.get_table("items", 0)?;
        for k in (0..N).step_by(2) {
            assert!(child.remove_key(k)?);
        }
        child.as_read().validate()?;
        tx.rollback();
        let mut parent = tx.insert_table("orders", "root", 1)?;
        let mut child = parent.get_table("items", 0)?;
        for k in (0..N).step_by(2) {
            assert!(child.remove_key(k)?);
        }
        tx.commit()?;
    }
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    let child = tx
        .select_table("orders", "root", 1)?
        .get_table("items", 0)?;
    child.validate()?;
    assert_eq!(child.try_count()?, N as usize / 2);
    for k in 0..N {
        let found = child.select::<i32>((k * 7919) % N)?;
        assert_eq!(found, (k % 2 == 1).then_some(k));
    }
    Ok(())
}

#[test]
fn nested_slot_and_full_value_edits_share_one_rollback_range() -> Result<()> {
    let dir = path();
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.insert_table("p", 7, 0)?.insert(1, 111)?;
        tx.insert_table("p", 7, 2)?.insert(2, 222)?;
        tx.insert_part("p", 7, vec![42u8; 32], 192)?;
        tx.commit()?;
        let link = tx.select::<_, Vec<u8>>("p", 7)?.link_to_value().unwrap();
        for undo in [true, false] {
            // Two disjoint slot patches, a full replacement, then another
            // slot update inside that replacement and a second replacement.
            tx.insert_table("p", 7, 0)?.insert(10, 1010)?;
            tx.insert_table("p", 7, 2)?.insert(20, 2020)?;
            tx.insert_part("p", 7, vec![91u8; 10], 192)?;
            tx.insert_table("p", 7, 1)?.insert(30, 3030)?;
            tx.insert_table("p", 7, 2)?.insert(40, 4040)?;
            tx.insert_part("p", 7, vec![92u8; 10], 202)?;
            assert_eq!(tx.select::<_, Vec<u8>>("p", 7)?.link_to_value(), Some(link));
            for (slot, count) in [(0, 2), (1, 1), (2, 3)] {
                let view = tx.select_table("p", 7, slot)?;
                assert_eq!(view.try_count()?, count);
                view.validate()?;
            }
            if undo {
                tx.rollback();
                assert_eq!(tx.select_table("p", 7, 2)?.count(), 1);
                assert_eq!(tx.select_table("p", 7, 1)?.count(), 0);
                assert_eq!(
                    tx.select::<_, Vec<u8>>("p", 7)?.get_value_from(192)?,
                    Some(vec![42; 32])
                );
            } else {
                tx.commit()?;
            }
        }
        // A shorter whole value replaces the highest modified slot.
        tx.insert_table("p", 7, 2)?.insert(50, 5050)?;
        let header = tx
            .select::<_, Vec<u8>>("p", 7)?
            .get_value_part(0, 128)?
            .unwrap();
        tx.insert("p", 7, header)?;
        tx.insert_table("p", 7, 1)?.insert(60, 6060)?;
        assert_eq!(tx.select_table("p", 7, 1)?.select::<i32>(60)?, Some(6060));
        assert_eq!(tx.select_table("p", 7, 2)?.count(), 0);
        tx.rollback();
    }
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(
        tx.select::<_, Vec<u8>>("p", 7)?.get_value_from(192)?,
        Some([vec![91; 10], vec![92; 10], vec![42; 12]].concat())
    );
    for (slot, k, v) in [
        (0, 1, 111),
        (2, 2, 222),
        (0, 10, 1010),
        (2, 20, 2020),
        (1, 30, 3030),
        (2, 40, 4040),
    ] {
        let child = tx.select_table("p", 7, slot)?;
        child.validate()?;
        assert_eq!(child.select::<i32>(k)?, Some(v));
    }
    Ok(())
}

#[test]
fn lazy_nested_validation_rejects_malformed_roots_and_exact_count_mismatch() -> Result<()> {
    for db in [DBreezeEngine::memory()?, DBreezeEngine::open(path())?] {
        let mut tx = db.get_transaction()?;
        tx.insert_table("p", 8, 0)?.insert(1, "a")?;
        tx.commit()?;
        assert_eq!(tx.select_table("p", 8, u32::MAX)?.try_count()?, 0);
        for n in [0u64, 2] {
            tx.insert_part("p", 8, n.to_be_bytes().to_vec(), 7)?;
            let slot = tx.select_table("p", 8, 0)?;
            assert!(slot.validate().is_err());
            assert!(
                slot.scan::<i32, String>(Scan::default())
                    .collect::<Result<Vec<_>>>()
                    .is_err()
            );
            tx.rollback();
        }
        tx.insert_part("p", 8, vec![255u8; 5], 2)?;
        assert!(tx.select_table("p", 8, 0).is_err());
        tx.rollback();
        tx.select_table("p", 8, 0)?.validate()?;
        assert_eq!(
            tx.select_table("p", 8, 0)?.select::<String>(1)?.as_deref(),
            Some("a")
        );
    }
    Ok(())
}

#[test]
fn nested_writer_reuses_nodes_across_eviction_prefix_removal_and_clear() -> Result<()> {
    for db in [DBreezeEngine::memory()?, DBreezeEngine::open(path())?] {
        let mut tx = db.get_transaction()?;
        let mut expected = BTreeMap::new();
        {
            let mut view = tx.insert_table("keys", 1, 2)?;
            view.insert(Vec::<u8>::new(), 0)?;
            expected.insert(Vec::new(), Some(0));
            for step in 0..5 {
                for i in 0..256 {
                    let byte = (i * 37) as u8;
                    let prefix = vec![byte];
                    let longer = vec![byte, 0];
                    let other = vec![byte, 255, step];
                    for (key, value) in [
                        (prefix.clone(), i),
                        (longer.clone(), i + 256),
                        (other, i + 512),
                    ] {
                        view.insert(key.clone(), value)?;
                        expected.insert(key, Some(value));
                    }
                    if step % 2 == 0 {
                        assert!(view.remove_key(prefix.clone())?);
                        expected.remove(&prefix);
                    }
                    if step == 2 {
                        assert!(view.remove_key(longer.clone())?);
                        expected.remove(&longer);
                    }
                }
                assert_eq!(view.count(), expected.len());
                view.as_read().validate()?;
                assert_eq!(view.select_dictionary::<Vec<u8>, i32>()?, expected);
            }
            // Two leaves in each branch, enough to exceed the write cache.
            for branch in 0..4200u16 {
                for suffix in [1, 2] {
                    let [hi, lo] = branch.to_be_bytes();
                    let key = vec![hi, lo, suffix, 42];
                    view.insert(key.as_slice(), i32::from(branch))?;
                    expected.insert(key, Some(i32::from(branch)));
                }
            }
            for branch in (0..4200u16).step_by(7) {
                let [hi, lo] = branch.to_be_bytes();
                let key = vec![hi, lo, 2, 42];
                assert!(view.remove_key(key.as_slice())?);
                expected.remove(&key);
            }
            view.as_read().validate()?;
            assert_eq!(view.count(), expected.len());
        }
        tx.commit()?;
        let view = tx.select_table("keys", 1, 2)?;
        view.validate()?;
        for (key, value) in &expected {
            assert_eq!(view.select::<i32>(key.as_slice())?, *value);
        }
        let mut write = tx.insert_table("keys", 1, 2)?;
        write.remove_all_keys()?;
        write.insert(vec![55u8, 0], 777)?;
        write.as_read().validate()?;
        assert_eq!(write.count(), 1);
        assert_eq!(write.select::<i32>(vec![55u8, 0])?, Some(777));
        tx.rollback();
        assert_eq!(
            tx.select_table("keys", 1, 2)?
                .select_dictionary::<Vec<u8>, i32>()?,
            expected
        );
    }
    Ok(())
}

#[test]
fn nested_long_paths_split_relocate_and_collapse_without_recursion() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let prefix = vec![0x42u8; 8192];
    let mut a = prefix.clone();
    a.push(0x10);
    let mut b = prefix.clone();
    b.push(0x20);
    {
        let mut table = tx.insert_table("common", 42, 0)?;
        table.insert(a.as_slice(), 1)?;
        table.insert(b.as_slice(), 2)?;
        table.insert(prefix.as_slice(), 3)?;
        table.insert(a.as_slice(), 4i64)?;
        table.as_read().validate()?;
        assert_eq!(table.select::<i64>(a.as_slice())?, Some(4));
        assert_eq!(table.select::<i32>(prefix.as_slice())?, Some(3));
    }
    tx.commit()?;
    {
        let mut table = tx.insert_table("common", 42, 0)?;
        assert!(table.remove_key(a.as_slice())?);
        assert!(table.remove_key(prefix.as_slice())?);
        assert_eq!(table.select::<i32>(b.as_slice())?, Some(2));
        assert!(table.remove_key(b.as_slice())?);
        assert_eq!(table.count(), 0);
        table.as_read().validate()?;
        table.insert(vec![0x42u8], 5)?;
    }
    tx.commit()?;
    let view = tx.select_table("common", 42, 0)?;
    view.validate()?;
    assert_eq!(view.select::<i32>(vec![0x42u8])?, Some(5));
    assert_eq!(view.select::<i32>(b.as_slice())?, None);
    Ok(())
}

#[test]
fn inserting_over_a_short_value_initializes_only_the_new_slot() -> Result<()> {
    for db in [DBreezeEngine::memory()?, DBreezeEngine::open(path())?] {
        for append in [false, true] {
            let name = if append { "append" } else { "reuse" };
            let mut tx = db.get_transaction()?;
            if append {
                tx.technical_set_table_overwrite_is_not_allowed(name)?;
            }
            for n in 0..64 {
                tx.insert(name, n, vec![0xa5; n as usize])?;
            }
            tx.insert(name, 64, vec![0xa5; 64])?;
            tx.commit()?;
            for n in 0..64 {
                assert_eq!(tx.select_table(name, n, 0)?.try_count()?, 0);
                assert_eq!(tx.insert_table(name, n, 0)?.count(), 0);
            }
            tx.rollback();
            for n in 0..64 {
                assert_eq!(
                    tx.select::<i32, Vec<u8>>(name, n)?.value()?,
                    Some(vec![0xa5; n as usize])
                );
                let mut parent = tx.insert_table(name, n, 0)?;
                parent.insert(1, vec![0x4c; n as usize])?;
                parent.get_table(1, 0)?.insert(1, n)?;
                parent.insert_part(1, vec![0xda; n as usize], 64)?;
                parent.get_table(1, 1)?.insert(2, n + 1)?;
            }
            tx.commit()?;
            for n in 0..64 {
                let parent = tx.select_table(name, n, 0)?;
                assert_eq!(parent.get_table(1, 0)?.select::<i32>(1)?, Some(n));
                assert_eq!(parent.get_table(1, 1)?.select::<i32>(2)?, Some(n + 1));
            }
            // A complete, malformed 64-byte slot still fails validation.
            assert!(tx.insert_table(name, 64, 0).is_err());
            assert!(tx.select_table(name, 64, 0).is_err());
        }
    }
    Ok(())
}

#[test]
fn nested_point_cache_follows_eighty_versions_with_one_live_node() -> Result<()> {
    for (disk, by_rule) in [(false, false), (true, false), (false, true), (true, true)] {
        let db = DBreezeEngine::with_config(dbreeze::Configuration {
            folder: disk.then(path),
            alternative_locations: if by_rule {
                vec![("sing*".into(), None)]
            } else {
                Vec::new()
            },
            ..Default::default()
        })?;
        {
            let mut tx = db.get_transaction()?;
            tx.insert_table("single", 42, 0)?.insert(1, 123)?;
            tx.commit()?;
        }
        let reader = db.get_transaction()?;
        let first = reader.select_table("single", 42, 0)?;
        let second = reader.select_table("single", 42, 0)?;
        let fixed = reader.select_table("single", 42, 0)?.pin_snapshot();
        assert_eq!(first.point_cache_usage()?, Default::default());
        let check = |value| -> Result<()> {
            assert_eq!(first.select::<i32>(1)?, Some(value));
            let once = first.point_cache_usage()?;
            assert_eq!((once.nodes, once.decodes, once.admitted), (1, 1, 0));
            assert_eq!(second.select::<i32>(1)?, Some(value));
            let twice = second.point_cache_usage()?;
            assert_eq!((twice.nodes, twice.decodes, twice.admitted), (1, 1, 1));
            assert_eq!(twice.provisional_hits, 1);
            let fresh = reader.select_table("single", 42, 0)?;
            assert_eq!(fresh.select::<i32>(1)?, Some(value));
            assert_eq!(fixed.select::<i32>(1)?, Some(123));
            Ok(())
        };
        check(123)?;
        std::thread::scope(|s| -> Result<()> {
            use std::sync::mpsc::sync_channel;
            let (go, start) = sync_channel(0);
            let (done, ready) = sync_channel(0);
            let db = &db;
            let writer = s.spawn(move || -> Result<()> {
                let mut tx = db.get_transaction()?;
                for value in start {
                    tx.insert_table("single", 42, 0)?.insert(1, value)?;
                    tx.commit()?;
                    if done.send(()).is_err() {
                        break;
                    }
                }
                Ok(())
            });
            for value in 1..=80 {
                go.send(value).unwrap();
                ready.recv().unwrap();
                check(value)?;
            }
            drop(go);
            writer.join().unwrap()
        })?;
    }
    Ok(())
}

#[test]
fn nested_point_cache_reuses_unconfirmed_nodes_until_the_version_changes() -> Result<()> {
    for db in [DBreezeEngine::memory()?, DBreezeEngine::open(path())?] {
        let mut tx = db.get_transaction()?;
        let mut writer = tx.insert_table("branches", 5, 0)?;
        for n in 0i32..1024 {
            writer.insert((n * 256).to_be_bytes(), n)?;
            writer.insert((n * 256 + 1).to_be_bytes(), n + 1)?;
        }
        tx.commit()?;
        drop(tx);
        let tx = db.get_transaction()?;
        let view = tx.select_table("branches", 5, 0)?;
        let fresh = tx.select_table("branches", 5, 0)?;
        let fixed = tx.select_table("branches", 5, 0)?.pin_snapshot();
        let verify = |table: &dbreeze::NestedRead<'_>| -> Result<()> {
            for i in 0i32..1024 {
                let k = i * 719 % 1024;
                assert_eq!(table.select::<i32>((k * 256).to_be_bytes())?, Some(k));
            }
            Ok(())
        };
        verify(&view)?;
        let s = view.point_cache_usage()?;
        assert!(s.nodes >= 1024 && s.nodes <= 1030);
        assert_eq!(s.decodes, s.nodes as u64);
        assert_eq!(fresh.point_cache_usage()?, s);
        assert_eq!(fixed.point_cache_usage()?, Default::default());
        verify(&fresh)?;
        let next = view.point_cache_usage()?;
        assert_eq!(next.decodes, s.decodes);
        assert!(next.provisional_hits >= 1024);
        assert!(next.collisions > 0);
        assert!(next.admitted < next.nodes);
        std::thread::scope(|scope| {
            scope
                .spawn(|| -> Result<()> {
                    let mut w = db.get_transaction()?;
                    w.insert_table("branches", 5, 0)?
                        .insert(0i32.to_be_bytes(), -1i32)?;
                    w.commit()
                })
                .join()
                .unwrap()
        })?;
        let newest = tx.select_table("branches", 5, 0)?;
        assert_eq!(newest.select::<i32>(0i32.to_be_bytes())?, Some(-1));
        assert!(newest.point_cache_usage()?.nodes < 8);
        verify(&fixed)?;
        assert_eq!(fixed.point_cache_usage()?.nodes, s.nodes);
    }
    Ok(())
}

#[test]
fn nested_inputs_are_validated_before_reserving_or_resetting_the_writer() -> Result<()> {
    use dbreeze::{
        Configuration, Key,
        data_types::{DbAscii, DbObject, DbText, DbUnicode, DbUtf8},
        exceptions::{DBreezeErrorCode as Code, DBreezeException},
        remote::{Remote, RemoteTablesHandler},
        utils::FieldError,
    };
    use std::sync::Arc;
    fn rejection<T>(result: Result<T>, code: Code) {
        let err = result.err().expect("invalid key accepted");
        assert_eq!(DBreezeException::from_io(&err).unwrap().code, code);
    }
    fn invalid_slot<T>(result: Result<T>) {
        let err = result.err().expect("invalid slot accepted");
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    fn null_parent(tx: &mut dbreeze::Transaction<'_>, key: impl Key) -> Result<()> {
        rejection(tx.insert_table_net8("never-null", &key, 0), Code::NullKey);
        rejection(tx.insert_table("entries", &key, 0), Code::NullKey);
        assert_eq!(tx.select_table_net8("entries", &key, 0)?.try_count()?, 0);
        let mut inner = tx.insert_table("entries", "parent", 0)?;
        rejection(inner.get_table_net8(&key, 0), Code::NullKey);
        assert_eq!(inner.as_read().get_table(&key, 0)?.try_count()?, 0);
        assert_eq!(inner.count(), 3);
        assert_eq!(inner.select::<i32>(2)?, Some(222));
        Ok(())
    }
    const LIMIT: u32 = i32::MAX as u32 / 64;
    let max = DbText::<DbUtf8>::new(Some(("é".repeat(32767) + "a").encode_utf16().collect()));
    let long = DbText::<DbUtf8>::new(Some(vec![0xe9; 32768]));
    let folder = path();
    let config = Configuration {
        folder: Some("db".into()),
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
            folder.join("server"),
        )?))),
        ..Default::default()
    };
    for mode in 0..3 {
        let open = || match mode {
            0 => DBreezeEngine::memory(),
            1 => DBreezeEngine::open(folder.join("disk")),
            _ => DBreezeEngine::with_config(config.clone()),
        };
        let db = open()?;
        {
            let mut tx = db.get_transaction()?;
            // Invalid arguments must not reserve a writer or create a schema entry.
            invalid_slot(tx.insert_table_net8("never-slot", None::<i32>, LIMIT));
            rejection(tx.insert_table("never-long", &long, 0), Code::KeyTooLong);
            rejection(tx.insert_table("never-null", None::<i32>, 0), Code::NullKey);
            let object = || -> DbObject { Box::new(1) };
            assert!(tx.insert_table("never-type", object(), 0).is_err());
            tx.synchronize_tables(&["entries", "side", "boundary"])?;
            tx.insert("entries", "nil", None::<Vec<u8>>)?;
            tx.insert_table("entries", "parent", 0)?.insert(1, 111)?;
            tx.insert_table("entries", "parent", 0)?.insert(3, 333)?;
            tx.insert_table("entries", "parent", 1)?.insert(1, 444)?;
            tx.commit()?;
            tx.insert("side", 1, 17)?;
            tx.insert_table("entries", "parent", 1)?.insert(1, 445)?;
            let mut child = tx.insert_table("entries", "parent", 0)?;
            child.insert(1, 112)?;
            child.insert(2, 222)?;
            rejection(child.get_table(&long, 0), Code::KeyTooLong);
            invalid_slot(child.get_table(None::<String>, LIMIT));
            invalid_slot(child.get_table("x", 1 << 26));
            assert_eq!(child.as_read().get_table(object(), LIMIT)?.try_count()?, 0);
            null_parent(&mut tx, None::<String>)?;
            null_parent(&mut tx, None::<Vec<u8>>)?;
            null_parent(&mut tx, None::<i32>)?;
            null_parent(&mut tx, DbText::<DbAscii>::new(None))?;
            null_parent(&mut tx, DbText::<DbUnicode>::new(None))?;
            null_parent(&mut tx, DbText::<DbUtf8>::new(None))?;
            tx.insert_table("boundary", &max, 0)?.insert(1, 650)?;
            rejection(tx.insert_table("boundary", &long, 0), Code::KeyTooLong);
            for slot in [LIMIT, 1 << 26, (1 << 26) + 1, u32::MAX] {
                invalid_slot(tx.insert_table_net8("entries", "parent", slot));
                invalid_slot(tx.insert_table("never-slot", object(), slot));
                assert_eq!(tx.select_table("", object(), slot)?.try_count()?, 0);
                assert_eq!(
                    tx.select_table_committed("", object(), slot)?.try_count()?,
                    0
                );
                assert_eq!(
                    tx.select::<_, Vec<u8>>("entries", "parent")?
                        .get_table_net8(slot)?
                        .try_count()?,
                    0
                );
            }
            assert_eq!(
                tx.select_table("entries", "parent", LIMIT - 1)?
                    .try_count()?,
                0
            );
            assert_eq!(tx.select_table("entries", "nil", 0)?.try_count()?, 0);
            tx.insert_table("entries", "nil", 0)?.insert(1, 70)?;
            tx.insert_table("entries", "", 0)?.insert(1, 60)?;
            tx.insert_table("entries", Vec::<u8>::new(), 1)?
                .insert(1, 61)?;
            let mut child = tx.insert_table("entries", "parent", 0)?;
            child.get_table("", 0)?.insert(1, 80)?;
            child.get_table(Vec::<u8>::new(), 1)?.insert(1, 81)?;
            tx.commit()?;
            let mut child = tx.insert_table("entries", "parent", 0)?;
            child.insert(4, 444)?;
            rejection(child.get_table_net8(None::<String>, 0), Code::NullKey);
            assert_eq!(child.count(), 5);
            assert_eq!(child.select::<i32>(4)?, Some(444));
            tx.rollback();
        }
        let db = if mode == 0 {
            db
        } else {
            drop(db);
            open()?
        };
        for name in ["never-null", "never-long", "never-slot", "never-type"] {
            assert!(!db.scheme().if_user_table_exists(name)?);
        }
        let tx = db.get_transaction()?;
        assert_eq!(tx.count("entries")?, 3);
        assert_eq!(tx.select::<_, i32>("side", 1)?.value()?, Some(17));
        assert_eq!(
            tx.select_table("boundary", &max, 0)?.select::<i32>(1)?,
            Some(650)
        );
        let child = tx.select_table("entries", "parent", 0)?;
        assert_eq!(child.try_count()?, 4);
        child.validate()?;
        for (key, value) in [(1, 112), (2, 222), (3, 333)] {
            assert_eq!(child.select::<i32>(key)?, Some(value));
        }
        let mut keys = vec![
            vec![],
            vec![128, 0, 0, 1],
            vec![128, 0, 0, 2],
            vec![128, 0, 0, 3],
        ];
        for scan in [Scan::default(), Scan::default().backward()] {
            let got = child
                .scan::<Vec<u8>, Vec<u8>>(scan)
                .map(|row| row.map(|r| r.key))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(got, keys);
            keys.reverse();
        }
        for (key, slot, value) in [("parent", 1, 445), ("nil", 0, 70), ("", 0, 60), ("", 1, 61)] {
            assert_eq!(
                tx.select_table("entries", key, slot)?.select::<i32>(1)?,
                Some(value)
            );
        }
        for slot in 0..=1 {
            assert_eq!(
                child.get_table("", slot)?.select::<i32>(1)?,
                Some(80 + slot as i32)
            );
        }
    }
    Ok(())
}

#[test]
fn clr_missing_table_skips_conversion_and_keeps_default_lazy_loading() -> Result<()> {
    use dbreeze::data_types::DbObject;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.values_lazy_loading_is_on = false;
    let object = || -> DbObject { Box::new(1) };
    let missing = tx.select_table_net8("t", object(), 0)?;
    assert!(missing.values_lazy_loading_is_on);
    assert!(missing.into_handle()?.is_none());
    tx.insert_table_net8("t", "owner", 0)?.insert(1, 111)?;
    assert!(tx.select_table_net8("t", object(), 0).is_err());
    let absent = tx.select_table_net8("t", None::<String>, 0)?;
    assert!(!absent.values_lazy_loading_is_on);
    assert!(
        absent
            .get_table_net8(object(), 0)?
            .values_lazy_loading_is_on
    );
    assert!(
        tx.select_table_net8("t", "owner", 0)?
            .get_table_net8(object(), 0)
            .is_err()
    );
    Ok(())
}

#[test]
fn retained_reader_and_writer_share_the_slot_policy_until_both_are_closed() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let old = tx
        .insert_table_net8("t", "owner", 0)?
        .insert_or_skip(1, 11, false)?
        .pointer;
    tx.commit()?;
    let reader = tx.select::<_, Vec<u8>>("t", "owner")?.get_table_net8(0)?;
    let error = reader
        .technical_set_table_overwrite_is_not_allowed()
        .unwrap_err();
    assert_eq!(
        dbreeze::exceptions::DBreezeException::from_io(&error)
            .unwrap()
            .code,
        dbreeze::exceptions::DBreezeErrorCode::ReadOnlyNestedTable
    );
    let held = reader.into_handle()?.unwrap();
    let mut writer = tx.insert_table_net8("t", "owner", 0)?;
    writer.technical_set_table_overwrite_is_not_allowed();
    held.close_table();
    let updated = writer.insert_or_skip(1, 12, false)?.pointer;
    assert_ne!(old, updated);
    writer.close_table();
    tx.commit()?;
    assert_eq!(
        tx.insert_table_net8("t", "owner", 0)?
            .insert_or_skip(1, 13, false)?
            .pointer,
        updated
    );
    Ok(())
}

#[test]
fn null_insert_table_discards_only_its_own_draft_in_143_replay() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, 10)?;
    tx.insert("b", 1, 15)?;
    tx.commit()?;
    tx.insert("a", 1, 11)?;
    tx.insert("b", 1, 16)?;
    assert!(tx.insert_table("a", None::<String>, 0).is_err());
    assert_eq!(tx.select::<_, i32>("a", 1)?.value()?, Some(11));
    let err = tx
        .insert_table_replay_net8("a", None::<String>, 0)
        .err()
        .unwrap();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("a", 1)?.value()?, Some(10));
    assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(16));
    Ok(())
}

#[test]
fn rollback_protects_the_index_after_a_clr_null_key_reset() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    {
        let mut sub = tx.insert_table("t", "p", 0)?;
        sub.insert(1, 111)?;
        sub.insert(3, 333)?;
    }
    tx.commit()?;
    {
        let mut sub = tx.insert_table("t", "p", 0)?;
        sub.insert(1, 112)?;
        sub.insert(2, 222)?;
        assert!(sub.get_table(None::<String>, 0).is_err());
        assert_eq!(sub.count(), 3);
        sub.as_read().validate()?;
        assert!(sub.get_table_replay_net8(None::<String>, 0).is_err());
        assert_eq!(sub.count(), 2);
        assert!(sub.as_read().validate().is_err());
    }
    tx.rollback();
    let after = tx.select_table("t", "p", 0)?;
    after.validate()?;
    assert_eq!(after.select::<i32>(1)?, Some(111));
    assert_eq!(after.select::<i32>(2)?, None);
    assert_eq!(after.select::<i32>(3)?, Some(333));
    Ok(())
}
