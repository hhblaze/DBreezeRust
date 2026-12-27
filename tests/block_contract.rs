use dbreeze::{
    BlockAddress, Configuration, DBreezeEngine, Result,
    objects::{Net8Object, ObjectIndex, ObjectWrite},
    remote::{Remote, RemoteTablesHandler},
    utils::FieldError,
};
use std::{
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn engines() -> Result<[DBreezeEngine; 3]> {
    let path = Path::new(".artifacts/test").join(format!(
        "block-contract-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    Ok([
        DBreezeEngine::memory()?,
        DBreezeEngine::open(path.join("disk"))?,
        DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                path.join("server"),
            )?))),
            folder: Some("db".into()),
            ..Configuration::default()
        })?,
    ])
}

#[test]
fn retained_descendants_keep_ancestor_overwrite_policies_until_the_last_close() -> Result<()> {
    for db in engines()? {
        let mut tx = db.get_transaction()?;
        let mut first = tx.insert_table("descendants", 1, 0)?;
        let before = first.insert_or_skip(0, 10, false)?.pointer;
        first.technical_set_table_overwrite_is_not_allowed();
        let mut middle = first.get_table(2, 0)?;
        let mut child = middle.get_table(3, 0)?;
        child.insert(1, 11)?;
        let one = child.into_handle();
        let two = middle.get_table(3, 0)?.into_handle();
        middle.close_table();
        first.close_table();
        tx.commit()?;
        one.close_table();
        tx.insert_table("descendants", 1, 0)?
            .get_table(2, 0)?
            .get_table(3, 0)?
            .insert(2, 22)?;
        let after = tx
            .insert_table("descendants", 1, 0)?
            .insert_or_skip(0, 20, false)?
            .pointer;
        assert_ne!(before, after);
        tx.commit()?;
        two.close_table();
        let reused = tx
            .insert_table("descendants", 1, 0)?
            .insert_or_skip(0, 30, false)?
            .pointer;
        assert_eq!(after, reused);
        tx.commit()?;
        let first = tx.select_table("descendants", 1, 0)?;
        let middle = first.get_table(2, 0)?;
        let leaf = middle.get_table(3, 0)?;
        middle.close_table()?;
        first.close_table()?;
        assert_eq!(leaf.select::<i32>(1)?, Some(11));
        assert_eq!(leaf.select::<i32>(2)?, Some(22));
    }
    Ok(())
}

#[test]
fn expanded_slots_restore_the_original_parent_on_repeated_rollback() -> Result<()> {
    for db in engines()? {
        let mut tx = db.get_transaction()?;
        tx.insert_table("slots", 42, 0)?.insert(1, 11)?;
        tx.insert_table("slots", 42, 1)?.insert(1, 12)?;
        tx.commit()?;
        let before = tx.select::<_, Vec<u8>>("slots", 42)?.link_to_value();
        let first = tx.insert_table("slots", 42, 0)?.into_handle();
        for i in [2, 3] {
            tx.insert_table("slots", 42, i)?.insert(9, 9)?;
            let mut late = tx.insert_table("slots", 42, 0)?;
            late.insert(3, 33)?;
            let open = late.into_handle();
            tx.insert_table("slots", 42, 4)?.insert(5, 5)?;
            tx.rollback();
            assert_eq!(
                tx.select::<_, Vec<u8>>("slots", 42)?.link_to_value(),
                before
            );
            assert_eq!(tx.select_table("slots", 42, 0)?.select::<i32>(3)?, None);
            assert_eq!(tx.select_table("slots", 42, 4)?.try_count()?, 0);
            open.close_table();
        }
        tx.insert_table("slots", 42, 0)?.insert(-1, 99)?;
        tx.commit()?;
        first.close_table();
        drop(tx);
        let check = db.get_transaction()?;
        let low = check.select_table("slots", 42, 0)?;
        assert_eq!(low.try_count()?, 2);
        assert_eq!(low.select::<i32>(1)?, Some(11));
        assert_eq!(low.select::<i32>(-1)?, Some(99));
        assert_eq!(
            check.select_table("slots", 42, 1)?.select::<i32>(1)?,
            Some(12)
        );
        assert_eq!(check.select_table("slots", 42, 2)?.try_count()?, 0);
    }
    Ok(())
}

#[test]
fn removed_slots_stay_detached_when_keys_and_siblings_are_reused() -> Result<()> {
    for db in engines()? {
        {
            let mut tx = db.get_transaction()?;
            for key in ["p", "q"] {
                let mut top = tx.insert_table("parents", key, 0)?;
                for child in ["a", "b", "c", "d"] {
                    top.get_table(child, 0)?.insert(1, 11)?;
                    top.get_table(child, 2)?.insert(1, 12)?;
                }
            }
            tx.commit()?;
        }
        let reader = db.get_transaction()?;
        let root = reader.select_table("parents", "p", 0)?;
        let a = root.get_table("a", 0)?;
        let sibling = root.get_table("a", 2)?;
        let b = root.get_table("b", 0)?;
        let c = root.get_table("c", 0)?;
        let d = root.get_table("d", 0)?;
        let row_child = reader
            .select::<_, Vec<u8>>("parents", "p")?
            .get_table(0)?
            .get_table("a", 0)?;
        let pinned = root.get_table("a", 0)?.pin_snapshot();
        let unaffected = reader.select_table("parents", "q", 0)?.get_table("a", 0)?;
        let mut scan = a.scan::<i32, i32>(dbreeze::Scan::default());
        let write = |f: fn(&mut dbreeze::Transaction<'_>) -> Result<()>| {
            std::thread::scope(|s| {
                s.spawn(|| {
                    let mut tx = db.get_transaction()?;
                    f(&mut tx)
                })
                .join()
                .unwrap()
            })
        };
        write(|tx| {
            let mut top = tx.insert_table("parents", "p", 0)?;
            top.remove_all_keys()?;
            top.get_table("a", 0)?.insert(9, 99)?;
            tx.rollback();
            tx.insert("parents", "side", 1)?;
            tx.commit()
        })?;
        assert_eq!(a.select::<i32>(1)?, Some(11));
        write(|tx| {
            let mut top = tx.insert_table("parents", "p", 0)?;
            assert!(top.remove_key("c")?);
            assert!(top.remove_returning("a")?.is_some());
            top.insert("b", Vec::<u8>::new())?;
            top.get_table("a", 0)?.insert(2, 22)?;
            top.get_table("b", 0)?.insert(2, 23)?;
            top.get_table("c", 0)?.insert(2, 24)?;
            top.get_table("d", 0)?.insert(2, 25)?;
            tx.commit()
        })?;
        let stale = |err| {
            assert_eq!(
                FieldError::from_io(&err),
                Some(FieldError::InvalidOperation)
            )
        };
        for old in [&a, &b, &c, &sibling, &row_child] {
            stale(old.try_count().unwrap_err());
            stale(old.select::<i32>(2).unwrap_err());
        }
        stale(scan.next().unwrap().err().unwrap());
        assert!(scan.next().is_none());
        assert_eq!(pinned.select::<i32>(1)?, Some(11));
        assert_eq!(unaffected.select::<i32>(1)?, Some(11));
        assert_eq!(d.select::<i32>(2)?, Some(25));
        let current = root.get_table("a", 0)?;
        assert_eq!(current.select::<i32>(2)?, Some(22));
        write(|tx| {
            let mut top = tx.insert_table("parents", "p", 0)?;
            top.remove_all_keys()?;
            top.get_table("a", 0)?.insert(3, 33)?;
            tx.commit()
        })?;
        stale(current.try_count().unwrap_err());
        stale(d.try_count().unwrap_err());
        let third = root.get_table("a", 0)?;
        assert_eq!(third.select::<i32>(3)?, Some(33));
        write(|tx| {
            tx.change_key("parents", "p", "r")?.unwrap();
            assert!(tx.remove_returning("parents", "r")?.is_some());
            tx.commit()?;
            tx.insert_table("parents", "p", 0)?
                .get_table("a", 0)?
                .insert(4, 44)?;
            tx.insert_table("parents", "r", 0)?
                .get_table("a", 0)?
                .insert(5, 55)?;
            tx.commit()
        })?;
        stale(root.try_count().unwrap_err());
        stale(third.try_count().unwrap_err());
        assert_eq!(unaffected.select::<i32>(1)?, Some(11));
        assert_eq!(pinned.select::<i32>(1)?, Some(11));
        assert_eq!(
            reader
                .select_table("parents", "p", 0)?
                .get_table("a", 0)?
                .select::<i32>(4)?,
            Some(44)
        );
    }
    Ok(())
}

#[test]
fn batched_unlinks_only_invalidate_removed_keys_including_the_empty_key() -> Result<()> {
    for db in engines()? {
        let keys: Vec<String> = (0..32).map(|i| "x".repeat(i)).collect();
        {
            let mut tx = db.get_transaction()?;
            for key in &keys {
                tx.insert_table("keys", key.as_str(), 0)?.insert(1, 11)?;
            }
            tx.commit()?;
        }
        let reader = db.get_transaction()?;
        let slots = keys
            .iter()
            .map(|k| reader.select_table("keys", k.as_str(), 0))
            .collect::<Result<Vec<_>>>()?;
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut tx = db.get_transaction()?;
                for key in keys.iter().step_by(2).rev() {
                    assert!(tx.remove_key("keys", key.as_str())?);
                }
                for key in &keys {
                    tx.insert_table("keys", key.as_str(), 0)?.insert(2, 22)?;
                }
                tx.commit()
            })
            .join()
            .unwrap()
        })?;
        for (i, t) in slots.iter().enumerate() {
            if i % 2 == 0 {
                assert_eq!(
                    FieldError::from_io(&t.try_count().unwrap_err()),
                    Some(FieldError::InvalidOperation)
                );
            } else {
                assert_eq!(t.try_count()?, 2);
                assert_eq!(t.select::<i32>(2)?, Some(22));
            }
        }
        let fresh = reader.select_table("keys", "", 0)?;
        assert_eq!(fresh.select::<i32>(2)?, Some(22));
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut tx = db.get_transaction()?;
                tx.insert_dictionary("keys", None, [("x", 77)], true)?;
                tx.commit()
            })
            .join()
            .unwrap()
        })?;
        for t in [&fresh, &slots[1], &slots[3]] {
            assert_eq!(
                FieldError::from_io(&t.try_count().unwrap_err()),
                Some(FieldError::InvalidOperation)
            );
        }
    }
    Ok(())
}

#[test]
fn live_slots_follow_parent_renames_and_reject_replaced_identities() -> Result<()> {
    for db in engines()? {
        {
            let mut tx = db.get_transaction()?;
            for (key, value) in [("a", 11), ("b", 22), ("c", 33)] {
                tx.insert_table("parents", key, 0)?.insert(1, value)?;
                tx.insert_table("parents", key, 3)?
                    .get_table("leaf", 1)?
                    .insert(1, value + 100)?;
            }
            tx.commit()?;
        }
        let reader = db.get_transaction()?;
        let source = reader.select_table("parents", "a", 0)?;
        let dest = reader.select_table("parents", "b", 0)?;
        let row_source = reader.select::<_, Vec<u8>>("parents", "a")?.get_table(0)?;
        let row_dest = reader.select::<_, Vec<u8>>("parents", "b")?.get_table(0)?;
        let last = reader.select_table_committed("parents", "c", 0)?;
        let child = reader
            .select_table("parents", "a", 3)?
            .get_table("leaf", 1)?;
        let replaced_child = reader
            .select_table("parents", "b", 3)?
            .get_table("leaf", 1)?;
        let pinned = reader.select_table("parents", "b", 0)?.pin_snapshot();
        let mut scan = dest.scan::<i32, i32>(dbreeze::Scan::default());
        let mut source_scan = source.scan::<i32, i32>(dbreeze::Scan::default());
        assert_eq!(source.select::<i32>(1)?, Some(11));
        assert_eq!(dest.select::<i32>(1)?, Some(22));
        let write = |f: fn(&mut dbreeze::Transaction<'_>) -> Result<()>| {
            std::thread::scope(|s| {
                s.spawn(|| {
                    let mut tx = db.get_transaction()?;
                    f(&mut tx)
                })
                .join()
                .unwrap()
            })
        };
        write(|tx| {
            tx.change_key("parents", "a", "b")?.unwrap();
            tx.change_key("parents", "b", "c")?.unwrap();
            tx.rollback();
            tx.insert("parents", "other", 77)?;
            tx.commit()
        })?;
        assert_eq!(source.select::<i32>(1)?, Some(11));
        assert_eq!(dest.select::<i32>(1)?, Some(22));
        write(|tx| {
            tx.change_key("parents", "a", "b")?.unwrap();
            tx.change_key("parents", "b", "c")?.unwrap();
            tx.insert_table("parents", "c", 0)?.insert(1, 44)?;
            tx.insert_table("parents", "a", 0)?.insert(1, 55)?;
            tx.commit()
        })?;
        let stale = |err| {
            assert_eq!(
                FieldError::from_io(&err),
                Some(FieldError::InvalidOperation)
            )
        };
        assert_eq!(source.select::<i32>(1)?, Some(44));
        assert_eq!(row_source.select::<i32>(1)?, Some(44));
        stale(row_dest.select::<i32>(1).unwrap_err());
        assert_eq!(source_scan.next().unwrap()?.value()?, Some(44));
        assert_eq!(child.select::<i32>(1)?, Some(111));
        stale(dest.select::<i32>(1).unwrap_err());
        stale(last.try_count().unwrap_err());
        stale(replaced_child.select::<i32>(1).unwrap_err());
        stale(scan.next().unwrap().err().unwrap());
        assert!(scan.next().is_none());
        assert_eq!(pinned.select::<i32>(1)?, Some(22));
        assert_eq!(
            reader.select_table("parents", "a", 0)?.select::<i32>(1)?,
            Some(55)
        );
        assert_eq!(
            reader.select_table("parents", "c", 0)?.select::<i32>(1)?,
            Some(44)
        );
        let new_parent = reader.select_table("parents", "c", 3)?;
        write(|tx| {
            let mut parent = tx.insert_table("parents", "c", 3)?;
            parent.change_key("leaf", "new")?.unwrap();
            parent.get_table("new", 1)?.insert(2, 222)?;
            tx.change_key("parents", "c", "")?.unwrap();
            tx.insert_table("parents", "b", 0)?.insert(1, 66)?;
            tx.commit()
        })?;
        assert_eq!(new_parent.get_table("new", 1)?.select::<i32>(2)?, Some(222));
        assert_eq!(child.select::<i32>(2)?, Some(222));
        stale(dest.try_count().unwrap_err());
        assert!(dest.into_handle()?.is_none());
        assert_eq!(
            reader.select_table("parents", "b", 0)?.select::<i32>(1)?,
            Some(66)
        );
        assert_eq!(source.select::<i32>(1)?, Some(44));
        assert_eq!(pinned.select::<i32>(1)?, Some(22));
    }
    Ok(())
}

#[test]
fn rejected_writes_preserve_both_tables_and_the_nested_draft() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    fn reason(error: std::io::Error, expected: Code) {
        assert_eq!(DBreezeException::from_io(&error).unwrap().code, expected);
    }

    let long = vec![0u8; 65536];
    let max = &long[..65535];
    let key = &[1u8][..];
    for db in engines()? {
        for action in ["commit", "rollback", "drop"] {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&[action, "side"])?;
            tx.insert(action, key, "abc")?;
            tx.insert("side", 1, 123)?;
            tx.insert_table(action, 3, 0)?.insert(key, "abc")?;
            tx.commit()?;
            tx.insert(action, key, "def")?;
            tx.insert("side", 1, 456)?;
            {
                let mut child = tx.insert_table(action, 3, 0)?;
                child.insert(key, "ghi")?;
                reason(
                    child.insert_part(key, None::<i32>, 1).unwrap_err(),
                    Code::NullPartialValue,
                );
                reason(
                    child.insert(long.as_slice(), 1).unwrap_err(),
                    Code::KeyTooLong,
                );
                reason(
                    child.change_key(key, long.as_slice()).unwrap_err(),
                    Code::KeyTooLong,
                );
                reason(
                    child.change_key(Some(key), None).unwrap_err(),
                    Code::NullKey,
                );
                assert_eq!(child.select::<String>(key)?.as_deref(), Some("ghi"));
            }
            reason(
                tx.insert(action, long.as_slice(), 1).unwrap_err(),
                Code::KeyTooLong,
            );
            reason(
                tx.remove_key(action, long.as_slice()).unwrap_err(),
                Code::KeyTooLong,
            );
            reason(
                tx.change_key(action, key, long.as_slice()).unwrap_err(),
                Code::KeyTooLong,
            );
            reason(
                tx.change_key(action, Some(key), None).unwrap_err(),
                Code::NullKey,
            );
            reason(
                tx.insert_part(action, long.as_slice(), None::<i32>, 1)
                    .unwrap_err(),
                Code::KeyTooLong,
            );
            reason(
                tx.insert_part(action, key, None::<i32>, 1).unwrap_err(),
                Code::NullPartialValue,
            );
            let error = tx
                .insert_part(action, key, None::<i32>, u32::MAX)
                .unwrap_err();
            assert_eq!(
                FieldError::from_io(&error),
                Some(FieldError::ArgumentOutOfRange)
            );
            assert_eq!(tx.change_key(action, long.as_slice(), key)?, None);
            assert_eq!(tx.change_key(action, &[8u8][..], long.as_slice())?, None);
            assert_eq!(
                tx.select::<_, String>(action, key)?.value()?.as_deref(),
                Some("def")
            );
            assert_eq!(tx.select::<_, i32>("side", 1)?.value()?, Some(456));
            tx.insert_part(action, key, "X", 1)?;
            tx.insert(action, max, 11)?;
            tx.insert_part(action, max, 22, 0)?;
            match action {
                "commit" => tx.commit()?,
                "rollback" => tx.rollback(),
                _ => {}
            }
            drop(tx);
            let tx = db.get_transaction()?;
            let committed = action == "commit";
            assert_eq!(
                tx.select::<_, String>(action, key)?.value()?.as_deref(),
                Some(if committed { "dXf" } else { "abc" })
            );
            assert_eq!(
                tx.select::<_, i32>(action, max)?.value()?,
                committed.then_some(22)
            );
            assert_eq!(
                tx.select::<_, i32>("side", 1)?.value()?,
                Some(if committed { 456 } else { 123 })
            );
            assert_eq!(
                tx.select_table(action, 3, 0)?
                    .select::<String>(key)?
                    .as_deref(),
                Some(if committed { "ghi" } else { "abc" })
            );
        }
    }
    Ok(())
}

fn object(id: u8, value: u8, length: usize, suffix: u8) -> Result<Net8Object<Vec<u8>>> {
    let mut input = ObjectWrite::new(
        vec![value; length],
        vec![
            ObjectIndex::new(2, suffix)?,
            ObjectIndex::new(1, id)?.primary(),
            ObjectIndex::new(3, id)?.unique(),
        ],
    );
    input.include_old_entity_into_result = true;
    Ok(input.into())
}

#[test]
fn fixed_links_resolve_the_last_queued_index_set_before_delete_or_replace() -> Result<()> {
    for db in engines()? {
        for fast in [false, true] {
            for flush in [false, true] {
                let name = format!("changes-{fast}-{flush}");
                let mut tx = db.get_transaction()?;
                let original = tx
                    .object_insert_net8(&name, &mut object(1, 1, 3, 10)?, false)?
                    .ptr_to_object
                    .unwrap();
                tx.commit()?;
                let mut current = original;
                for n in [1, 3, 193] {
                    for key in [&[1, 1][..], &[2, 20, 1], &[3, 1]] {
                        tx.object_insert_net8(&name, &mut object(1, 2, n, 20)?, fast)?;
                        if flush {
                            tx.flush(Some(&name))?;
                        }
                        tx.object_remove_net8(&name, Some(key), fast)?;
                        tx.flush(Some(&name))?;
                        assert_eq!(tx.count(&name)?, 0);
                        tx.rollback();
                        assert_eq!(tx.count(&name)?, 3);
                        assert_eq!(
                            tx.select::<_, BlockAddress>(&name, [2u8, 10, 1])?.value()?,
                            Some(current)
                        );
                    }
                    let updated = tx.object_insert_net8(&name, &mut object(1, 2, n, 20)?, fast)?;
                    if flush {
                        tx.flush(Some(&name))?;
                    }
                    let result = tx.object_insert_net8(&name, &mut object(1, 1, 3, 10)?, false)?;
                    assert!(result.old_entity_was_found && result.entity_was_inserted);
                    assert_eq!(result.old_entity, Some(vec![2; n]));
                    assert_eq!(result.ptr_to_object, updated.ptr_to_object);
                    current = updated.ptr_to_object.unwrap();
                    tx.commit()?;
                }
                tx.object_insert_net8(&name, &mut object(1, 3, 1, 30)?, fast)?;
                assert!(!tx.object_remove(&name, [2u8, 10, 1])?);
                tx.commit()?;
                assert!(tx.object_remove(&name, [1u8, 1])?);
                let replaced = tx.object_insert_net8(&name, &mut object(1, 4, 1, 40)?, fast)?;
                assert!(!replaced.old_entity_was_found);
                tx.commit()?;
                assert_eq!(tx.count(&name)?, 3);
                assert!(!tx.select::<_, BlockAddress>(&name, [2u8, 30, 1])?.exists());
                if fast {
                    assert_eq!(
                        tx.object_get_by_fixed_address::<Vec<u8>>(&name, original)?
                            .entity,
                        vec![1; 3]
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn only_the_current_owner_can_move_or_delete_an_object_index() -> Result<()> {
    for db in engines()? {
        for commit in [false, true] {
            for move_left in [false, true] {
                let name = format!("shared-{commit}-{move_left}");
                let mut tx = db.get_transaction()?;
                let mut left = object(1, 1, 1, 11)?;
                left.item.indexes[2] = ObjectIndex::new(3, 2u8)?.unique();
                tx.object_insert_net8(&name, &mut left, false)?;
                let right = tx
                    .object_insert_net8(&name, &mut object(2, 2, 1, 12)?, false)?
                    .ptr_to_object
                    .unwrap();
                if commit {
                    tx.commit()?;
                }
                if move_left {
                    left.item.indexes.pop();
                    tx.object_insert_net8(&name, &mut left, true)?;
                }
                assert!(tx.object_remove(&name, [1u8, 1])?);
                tx.commit()?;
                assert_eq!(tx.count(&name)?, 3);
                assert_eq!(
                    tx.select::<_, BlockAddress>(&name, [3u8, 2])?.value()?,
                    Some(right)
                );
            }
        }
        let mut tx = db.get_transaction()?;
        tx.object_insert_net8("saved", &mut object(1, 1, 1, 10)?, false)?;
        tx.commit()?;
        let mut saved = tx
            .select::<_, BlockAddress>("saved", [1u8, 1])?
            .object_get_net8::<Vec<u8>>()?
            .unwrap();
        tx.object_insert_net8("saved", &mut object(1, 2, 1, 20)?, false)?;
        tx.commit()?;
        saved.item.indexes = object(1, 3, 1, 30)?.item.indexes;
        saved.item.entity = vec![3];
        saved.item.include_old_entity_into_result = true;
        assert_eq!(
            tx.object_insert_net8("saved", &mut saved, false)?
                .old_entity,
            Some(vec![2])
        );
        tx.commit()?;
        let current = tx.object_insert_net8("saved", &mut object(1, 4, 1, 40)?, true)?;
        let err = tx
            .object_insert_net8("saved", &mut saved, false)
            .err()
            .unwrap();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
        tx.commit()?;
        assert_eq!(tx.count("saved")?, 3);
        assert_eq!(
            tx.select::<_, BlockAddress>("saved", [2u8, 40, 1])?
                .value()?,
            current.ptr_to_object
        );
    }
    Ok(())
}

#[test]
fn overwrite_policy_is_local_to_a_writer_even_with_a_retained_child() -> Result<()> {
    for db in engines()? {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["t", "other"])?;
        let first = tx.insert("t", 1, "abcd")?.pointer;
        let other = tx.insert("other", 1, "abcd")?.pointer;
        let child = tx
            .insert_table("t", 11, 0)?
            .insert_or_skip(1, "abcd", false)?
            .pointer;
        let sibling = tx
            .insert_table("t", 11, 2)?
            .insert_or_skip(1, "abcd", false)?
            .pointer;
        tx.commit()?;
        tx.technical_set_table_overwrite_is_not_allowed("t")?;
        tx.technical_set_table_overwrite_is_not_allowed("t")?;
        let published = tx.insert_part("t", 1, "B", 1)?.pointer;
        assert_ne!(published, first);
        assert_eq!(other, tx.insert_part("other", 1, "B", 1)?.pointer);
        let mut slot = tx.insert_table("t", 11, 0)?;
        slot.technical_set_table_overwrite_is_not_allowed();
        let updated = slot.insert_part(1, "B", 1)?.pointer;
        let held = slot.into_handle();
        assert_ne!(updated, child);
        assert_eq!(
            sibling,
            tx.insert_table("t", 11, 2)?.insert_part(1, "B", 1)?.pointer
        );
        tx.commit()?;
        assert_ne!(published, tx.insert_part("t", 1, "C", 2)?.pointer);
        assert_ne!(
            updated,
            tx.insert_table("t", 11, 0)?.insert_part(1, "C", 2)?.pointer
        );
        tx.rollback();
        assert_ne!(published, tx.insert("t", 1, "abcd")?.pointer);
        assert_ne!(
            updated,
            tx.insert_table("t", 11, 0)?
                .insert_or_skip(1, "abcd", false)?
                .pointer
        );
        drop(tx);
        db.get_transaction()?
            .technical_set_table_overwrite_is_not_allowed("t")?;
        let mut next = db.get_transaction()?;
        assert!(
            next.select_table("t", 11, 0)?
                .technical_set_table_overwrite_is_not_allowed()
                .is_err()
        );
        next.select_table("t", 12, 0)?
            .technical_set_table_overwrite_is_not_allowed()?;
        assert_eq!(published, next.insert_part("t", 1, "b", 1)?.pointer);
        assert_eq!(
            updated,
            next.insert_table("t", 11, 0)?
                .insert_part(1, "b", 1)?
                .pointer
        );
        next.commit()?;
        held.close_table();
        assert_eq!(
            next.select_table("t", 11, 0)?
                .select::<String>(1)?
                .as_deref(),
            Some("abcd")
        );
    }
    Ok(())
}

#[test]
fn parent_slot_growth_after_rollback_keeps_the_first_child() -> Result<()> {
    for db in engines()? {
        let mut tx = db.get_transaction()?;
        let mut slot = tx.insert_table("t", 11, 0)?;
        slot.insert(1, "initial")?;
        let held = slot.into_handle();
        tx.commit()?;
        let old = tx.select::<_, Vec<u8>>("t", 11)?.link_to_value();
        tx.technical_set_table_overwrite_is_not_allowed("t")?;
        tx.insert_table("t", 11, 2)?.insert(1, "draft")?;
        assert_ne!(old, tx.select::<_, Vec<u8>>("t", 11)?.link_to_value());
        tx.rollback();
        assert_eq!(old, tx.select::<_, Vec<u8>>("t", 11)?.link_to_value());
        tx.insert_table("t", 11, 0)?.insert(2, "another")?;
        tx.insert_table("t", 11, 2)?.insert(3, "new")?;
        tx.commit()?;
        held.close_table();
        let original = tx.select_table("t", 11, 0)?;
        assert_eq!(original.select::<String>(1)?.as_deref(), Some("initial"));
        assert_eq!(original.select::<String>(2)?.as_deref(), Some("another"));
        let added = tx.select_table("t", 11, 2)?;
        assert_eq!(added.select::<String>(1)?, None);
        assert_eq!(added.select::<String>(3)?.as_deref(), Some("new"));
    }
    Ok(())
}

#[test]
fn malformed_links_preserve_the_draft_and_never_redirect_writes() -> Result<()> {
    for db in engines()? {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["data", "marker"])?;
        tx.insert("marker", 1, 72)?;
        let data = tx.insert_data_block("data", "abcdef")?;
        let link = tx.insert_data_block_with_fixed_address("data", None, "payload")?;
        let child = tx
            .insert_table("data", 2, 0)?
            .insert_data_block(None, "nested")?;
        for n in [1, 15, 17, 24] {
            let bad = vec![1; n];
            for err in [
                tx.insert_data_block_net8("never", Some(&bad), Some(b"bad"))
                    .unwrap_err(),
                tx.insert_data_block_with_fixed_address_net8("never-fixed", Some(&bad), 42)
                    .unwrap_err(),
                tx.insert_table("data", 2, 0)?
                    .insert_data_block_net8(Some(&bad), None)
                    .unwrap_err(),
            ] {
                assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
            }
            assert_eq!(tx.select_data_block_net8("data", Some(&bad))?, None);
        }
        for table in ["never", "never-fixed"] {
            assert!(!db.scheme().if_user_table_exists(table)?);
        }
        let mut wrong = data;
        wrong[2] = 1;
        let forged_link = tx.insert_data_block("data", wrong)?;
        let mut wrong_child = child;
        wrong_child[2] = 1;
        let mut wrong_link = link;
        wrong_link[2] = 1;
        for append in [false, true] {
            if append {
                tx.technical_set_table_overwrite_is_not_allowed("data")?;
            }
            for bad in [data, wrong_link, forged_link] {
                let err = tx
                    .insert_data_block_with_fixed_address_net8("data", Some(&bad), "edit")
                    .unwrap_err();
                assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
            }
            let err = tx
                .insert_data_block_net8("data", Some(&wrong), Some(b"edit"))
                .unwrap_err();
            assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
            let mut slot = tx.insert_table("data", 2, 0)?;
            if append {
                slot.technical_set_table_overwrite_is_not_allowed();
            }
            let err = slot
                .insert_data_block_net8(Some(&wrong_child), Some(b"edit"))
                .unwrap_err();
            assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
            assert!(slot.select_data_block_net8(Some(&wrong_child)).is_err());
        }
        tx.commit()?;
        drop(tx);
        let tx = db.get_transaction()?;
        assert_eq!(tx.select::<_, i32>("marker", 1)?.value()?, Some(72));
        assert_eq!(tx.select_data_block("data", data)?, b"abcdef");
        assert_eq!(
            tx.select_table("data", 2, 0)?.select_data_block(child)?,
            b"nested"
        );
        assert_eq!(
            tx.select_data_block_with_fixed_address::<String>("data", link)?,
            "payload"
        );
    }
    Ok(())
}

#[test]
fn empty_updates_keep_reservations_and_survive_commit_and_rollback() -> Result<()> {
    for db in engines()? {
        let mut tx = db.get_transaction()?;
        let a = tx.insert_data_block("t", "abcdef")?;
        let f = tx.insert_data_block_with_fixed_address("t", None, "stored")?;
        let inner: BlockAddress = tx.select_data_block("t", f)?.try_into().unwrap();
        let c = tx
            .insert_table("t", 3, 0)?
            .insert_data_block(None, "nested")?;
        tx.commit()?;
        let empty = tx.update_data_block("t", a, "")?;
        assert_eq!(
            tx.insert_data_block_with_fixed_address("t", Some(f), "")?,
            f
        );
        let sub = tx.insert_table("t", 3, 0)?.insert_data_block(Some(c), "")?;
        tx.insert("t", 1, empty)?;
        tx.insert_table("t", 3, 0)?.insert(1, sub)?;
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        let raw: BlockAddress = tx.select_data_block("t", f)?.try_into().unwrap();
        for (old, new) in [(a, empty), (c, sub), (inner, raw)] {
            assert_eq!(&old[..12], &new[..12]);
            assert_eq!(&new[12..], &[0; 4]);
        }
        assert_eq!(
            tx.select::<_, BlockAddress>("t", 1)?.get_data_block(0)?,
            Some(vec![])
        );
        assert_eq!(
            tx.select_table("t", 3, 0)?
                .select_row::<_, BlockAddress>(1)?
                .get_data_block(0)?,
            Some(vec![])
        );
        assert_eq!(
            tx.select_data_block_with_fixed_address_net8::<Vec<u8>>("t", Some(&f))?,
            Some(vec![])
        );
        let null = tx.insert_nullable_data_block("t", Some(empty), None)?;
        assert_eq!(tx.select_nullable_data_block("t", null)?, None);
        assert_eq!(tx.update_data_block("t", null, "xyz")?[..12], a[..12]);
        tx.insert_table("t", 3, 0)?
            .insert_data_block(Some(sub), "rewrite")?;
        tx.insert_data_block_with_fixed_address("t", Some(f), "other")?;
        tx.rollback();
        assert_eq!(tx.select_data_block("t", a)?, b"abcdef");
        assert_eq!(tx.select_data_block("t", inner)?, b"stored");
        assert_eq!(tx.select_table("t", 3, 0)?.select_data_block(c)?, b"nested");
        assert_ne!(tx.update_data_block("t", empty, "0123456")?[..8], a[..8]);
    }
    Ok(())
}
