use dbreeze::{
    BlockAddress, DBreezeEngine, Result,
    data_types::to_index,
    objects::{ObjectIndex, ObjectWrite},
};

fn item(id: i32, name: &str, entity: &str) -> Result<ObjectWrite<String>> {
    Ok(ObjectWrite::new(
        entity.to_owned(),
        vec![
            ObjectIndex::new(1, id)?.primary(),
            ObjectIndex::new(2, name)?,
            ObjectIndex::from_parts(3, &[&"id", &id])?.unique(),
        ],
    ))
}

#[test]
fn sorter_defers_table_creation_and_flushes_per_table() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    let mut s = t.random_key_sorter();
    assert_eq!(*s.automatic_flush_limit_quantity_per_table(), 1_000_000);
    *s.automatic_flush_limit_quantity_per_table() = 1;
    s.insert("b", 2, 3)?;
    s.insert("a", 1, 1)?;
    s.remove("a", 1)?;
    s.insert("a", 1, 2)?;
    s.insert("a", 2, 4)?;
    assert!(!e.scheme().if_user_table_exists("a")?);
    assert!(!e.scheme().if_user_table_exists("b")?);
    t.synchronize_tables(&["a", "b"])?;
    t.flush(Some("missing"))?;
    t.flush(Some("a"))?;
    assert_eq!(t.select::<_, i32>("a", 1)?.value()?, Some(2));
    assert!(!e.scheme().if_user_table_exists("b")?);
    t.rollback();
    t.commit()?;
    assert_eq!(t.count("a")?, 0);
    assert_eq!(t.count("b")?, 0);
    Ok(())
}

#[test]
fn identities_use_pending_values_and_release_on_rollback() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    assert_eq!(
        tx.object_get_new_identity_as::<u16>("i", None, 65535)?,
        65535
    );
    assert_eq!(tx.object_get_new_identity_as::<u16>("i", None, 0)?, 0);
    assert_eq!(tx.count("i")?, 0);
    tx.commit()?;
    assert_eq!(tx.select::<_, u16>("i", [0])?.value()?, Some(0));
    tx.object_get_new_identity_as::<u16>("i", None, 20)?;
    tx.rollback();
    assert_eq!(tx.object_get_new_identity_as::<u16>("i", None, 0)?, 1);
    assert_eq!(
        tx.object_get_new_identity_as::<i16>("i", Some(b"custom"), 32768)?,
        i16::MIN
    );
    tx.flush(None)?;
    assert_eq!(
        tx.object_get_new_identity_as::<i16>("i", Some(b"custom"), 1)?,
        i16::MIN + 1
    );
    Ok(())
}

#[test]
fn concurrent_identities_have_no_gaps_or_duplicates() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut values = std::thread::scope(|s| -> Result<Vec<i64>> {
        let mut threads = Vec::new();
        for _ in 0..4 {
            threads.push(s.spawn(|| -> Result<Vec<i64>> {
                let mut ids = Vec::new();
                for _ in 0..10 {
                    let mut tx = db.get_transaction()?;
                    for _ in 0..5 {
                        ids.push(tx.object_get_new_identity("seq", None, 1)?);
                    }
                    tx.commit()?;
                }
                Ok(ids)
            }));
        }
        let mut all = Vec::new();
        for t in threads {
            all.extend(t.join().unwrap()?);
        }
        Ok(all)
    })?;
    values.sort_unstable();
    assert_eq!(values, (1..=200).collect::<Vec<_>>());
    Ok(())
}

#[test]
fn object_index_edits_results_and_address_lifetime() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let p = to_index(1, &[&42])?;
    let s = to_index(2, &[&"foo", &42])?;
    let u = to_index(3, &[&"id", &42])?;
    let created = tx.object_insert_with_options("o", item(42, "foo", "a")?, false)?;
    let address = created.ptr_to_object.unwrap();
    assert!(created.entity_was_inserted && !created.old_entity_was_found);
    assert!(!tx.select::<_, BlockAddress>("o", &p)?.exists());
    tx.commit()?;
    for k in [&p, &s, &u] {
        assert_eq!(
            tx.select::<_, BlockAddress>("o", k)?.value()?,
            Some(address)
        );
    }
    let unrequested = tx.object_insert_with_options("o", item(42, "foo", "a")?, false)?;
    assert!(!unrequested.entity_was_inserted && unrequested.old_entity_was_found);
    assert_eq!(unrequested.old_entity, None);
    let mut edit = item(42, "foo", "a")?;
    edit.include_old_entity_into_result = true;
    let skipped = tx.object_insert_with_options("o", edit.clone(), false)?;
    assert!(!skipped.entity_was_inserted && skipped.old_entity_was_found);
    assert_eq!(skipped.old_entity.as_deref(), Some("a"));
    assert_eq!(skipped.ptr_to_object, None);
    edit.entity = "b".into();
    edit.indexes[1] = ObjectIndex::from_parts(2, &[&None::<i32>])?;
    let changed = tx.object_insert_with_options("o", edit, false)?;
    assert_eq!(changed.ptr_to_object, Some(address));
    tx.commit()?;
    assert!(!tx.select::<_, BlockAddress>("o", &s)?.exists());
    let saved = tx.object_get_by_fixed_address::<String>("o", address)?;
    let mut write = saved.into_write(vec![ObjectIndex::new(1, 42)?.primary()]);
    write.entity = "c".into();
    let moved = tx
        .object_insert_with_options("o", write, true)?
        .ptr_to_object
        .unwrap();
    assert_ne!(moved, address);
    tx.commit()?;
    assert_eq!(
        tx.object_get_by_fixed_address::<String>("o", address)?
            .entity,
        "b"
    );
    assert_eq!(tx.select::<_, BlockAddress>("o", &u)?.value()?, Some(moved));
    assert!(tx.object_remove_with_options("o", &u, true)?);
    assert_eq!(tx.count("o")?, 2);
    tx.commit()?;
    assert_eq!(tx.count("o")?, 0);
    Ok(())
}

#[test]
fn primary_validation_and_key_limits_include_the_suffix_before_enqueue() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    use dbreeze::objects::Net8Object;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let primary = ObjectIndex::new(1, 10u8)?.primary();
    let mut input = Net8Object::from(ObjectWrite::new(
        7,
        vec![primary.clone(), ObjectIndex::new(2, 8u8)?],
    ));
    let mut copy = tx
        .object_insert_net8("t", &mut input, false)?
        .ptr_to_object
        .unwrap();
    copy.fill(0);
    for fresh in [true, false] {
        for (indexes, expected) in [
            (vec![ObjectIndex::remove(1)?.primary()], Code::NullKey),
            (
                vec![primary.clone(), ObjectIndex::new(3, vec![7u8; 65534])?],
                Code::KeyTooLong,
            ),
        ] {
            let mut bad = Net8Object::from(ObjectWrite::new(22, indexes));
            bad.item.new_entity = fresh;
            let e = tx.object_insert_net8("t", &mut bad, false).err().unwrap();
            assert_eq!(DBreezeException::from_io(&e).unwrap().code, expected);
        }
    }
    tx.commit()?;
    assert_eq!(tx.count("t")?, 2);
    let saved = tx.select::<_, BlockAddress>("t", [2u8, 8, 10])?;
    assert_ne!(saved.value()?, Some(copy));
    assert_eq!(saved.object_get::<i32>()?.unwrap().entity, 7);
    let result = tx.object_insert_net8("t", &mut input, false)?;
    assert!(result.old_entity_was_found && !result.entity_was_inserted);
    assert!(result.ptr_to_object.is_none());
    let mut empty = ObjectWrite::new(9, vec![ObjectIndex::new(3, [0u8; 0])?.primary()]);
    empty.new_entity = true;
    tx.object_insert_with_options("t", empty, false)?;
    tx.commit()?;
    assert_eq!(
        tx.select::<_, BlockAddress>("t", [3u8])?
            .object_get::<i32>()?
            .unwrap()
            .entity,
        9
    );
    Ok(())
}

#[test]
fn replacing_a_queued_object_does_not_remove_a_reassigned_unique_key() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for id in [1u8, 2] {
        let mut input = ObjectWrite::new(
            id,
            vec![
                ObjectIndex::new(1, id)?.primary(),
                ObjectIndex::new(2, 11u8)?,
                ObjectIndex::new(3, 3u8)?.unique(),
            ],
        );
        input.new_entity = true;
        tx.object_insert_with_options("t", input, false)?;
    }
    let mut again = ObjectWrite::new(9u8, vec![ObjectIndex::new(1, 1u8)?.primary()]);
    again.new_entity = true;
    let replaced = tx.object_insert_with_options("t", again, false)?;
    assert!(!replaced.old_entity_was_found);
    tx.commit()?;
    assert_eq!(tx.count("t")?, 4);
    assert!(!tx.select::<_, BlockAddress>("t", [2u8, 11, 1])?.exists());
    assert_eq!(
        tx.select::<_, BlockAddress>("t", [3u8, 3])?
            .object_get::<u8>()?
            .unwrap()
            .entity,
        2
    );
    assert_eq!(
        tx.select::<_, BlockAddress>("t", [1u8, 1])?
            .object_get::<u8>()?
            .unwrap()
            .entity,
        9
    );
    Ok(())
}

#[test]
fn invalid_index_sets_do_not_partially_write() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for indexes in [
        vec![],
        vec![ObjectIndex::new(1, 1)?],
        vec![ObjectIndex::new(1, 1)?.primary(), ObjectIndex::new(1, 2)?],
        vec![
            ObjectIndex::new(1, 1)?.primary(),
            ObjectIndex::new(2, 2)?.primary(),
        ],
        vec![ObjectIndex::remove(1)?.primary()],
    ] {
        assert!(
            tx.object_insert_with_options("o", ObjectWrite::new(42, indexes), false)
                .is_err()
        );
    }
    tx.commit()?;
    assert!(!db.scheme().if_user_table_exists("o")?);
    Ok(())
}

#[test]
fn buffered_fast_then_ordinary_keeps_all_keys_by_default() -> Result<()> {
    for flush in [false, true] {
        for (next, name) in [("old", "base"), ("new", "base"), ("new", "branch")] {
            let db = DBreezeEngine::memory()?;
            let mut t = db.get_transaction()?;
            t.object_insert_with_options("o", item(1, "base", "old")?, false)?;
            t.commit()?;
            t.object_insert_with_options("o", item(1, "temp", "fast")?, true)?;
            if flush {
                t.flush(None)?;
            }
            t.object_insert_with_options("o", item(1, name, next)?, false)?;
            t.commit()?;
            assert_eq!(t.count("o")?, 3);
            for k in [
                to_index(1, &[&1])?,
                to_index(2, &[&name, &1])?,
                to_index(3, &[&"id", &1])?,
            ] {
                let obj = t
                    .select::<_, BlockAddress>("o", k)?
                    .object_get::<String>()?
                    .unwrap();
                assert_eq!(obj.entity, next);
                assert_eq!(obj.indexes.len(), 3);
            }
            assert!(
                !t.select::<_, BlockAddress>("o", to_index(2, &[&"temp", &1])?)?
                    .exists()
            );
        }
    }
    Ok(())
}

#[test]
fn checked_remove_rejects_a_shared_key_even_in_the_sorter() -> Result<()> {
    let a = to_index(1, &[&1])?;
    let b = to_index(1, &[&2])?;
    let shared = to_index(2, &[&"shared"])?;
    for flush in 0..=2 {
        let db = DBreezeEngine::memory()?;
        let mut t = db.get_transaction()?;
        for id in 1..=2 {
            t.object_insert(
                "o",
                id,
                ObjectIndex::new(1, id)?,
                &[ObjectIndex::new(2, "shared")?.unique()],
            )?;
        }
        match flush {
            1 => t.flush(None)?,
            2 => t.commit()?,
            _ => {}
        }
        assert_eq!(
            t.object_remove_checked("o", &a).unwrap_err().to_string(),
            "object index ownership conflict"
        );
        t.commit()?;
        assert_eq!(t.count("o")?, 3);
        assert_eq!(
            t.select::<_, BlockAddress>("o", &shared)?
                .object_get::<i32>()?
                .unwrap()
                .entity,
            2
        );
        assert!(t.object_remove_checked("o", &b)?);
        assert!(!t.object_remove_checked("o", &shared)?);
        t.commit()?;
        assert_eq!(t.count("o")?, 1);
        assert!(t.select::<_, BlockAddress>("o", &a)?.exists());
    }
    Ok(())
}

#[test]
fn fixed_address_reuses_capacity_without_altering_pinned_payload() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let fixed = t.insert_data_block_with_fixed_address("o", None, "original")?;
    t.insert("o", 1, fixed)?;
    t.commit()?;
    let baseline = t.select_data_block("o", fixed)?;
    drop(t);
    let reader = db.get_transaction()?;
    let held = reader.select::<_, BlockAddress>("o", 1)?.pin_snapshot();
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut t = db.get_transaction()?;
            for s in ["short", "12345678", "y"] {
                assert_eq!(
                    t.insert_data_block_with_fixed_address("o", Some(fixed), s)?,
                    fixed
                );
                let current = t.select_data_block("o", fixed)?;
                assert_eq!(&current[..12], &baseline[..12]);
                assert_eq!(
                    t.select_data_block_with_fixed_address::<String>("o", fixed)?,
                    s
                );
            }
            t.rollback();
            assert_eq!(
                t.select_data_block_with_fixed_address::<String>("o", fixed)?,
                "original"
            );
            t.insert_data_block_with_fixed_address("o", Some(fixed), "longer payload")?;
            t.commit()?;
            assert_ne!(&t.select_data_block("o", fixed)?[..8], &baseline[..8]);
            t.insert_data_block_with_fixed_address("o", Some(fixed), "done")?;
            t.commit()?;
            Ok(())
        })
        .join()
        .unwrap()
    })?;
    assert_eq!(
        held.get_data_block_with_fixed_address::<String>(0)?
            .as_deref(),
        Some("original")
    );
    Ok(())
}

#[test]
fn empty_field_zero_and_short_addresses_keep_distinct_outcomes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let a = to_index(1, &[&1])?;
    let data = item(1, "name", "")?;
    let p = t
        .object_insert_with_options("o", data.clone(), false)?
        .ptr_to_object
        .unwrap();
    t.commit()?;
    let row = t.select::<_, Vec<u8>>("o", &a)?;
    let obj = row.object_get_nullable::<String>()?.unwrap();
    assert_eq!(obj.entity, None);
    assert_eq!(obj.address, p);
    assert!(
        t.select::<_, Vec<u8>>("o", b"absent".as_slice())?
            .object_get_nullable::<String>()?
            .is_none()
    );
    let mut unchanged = data.clone();
    unchanged.include_old_entity_into_result = true;
    let r = t.object_insert_with_options("o", unchanged, false)?;
    assert!(!r.entity_was_inserted && r.old_entity_was_found && r.old_entity.is_none());
    for n in 0..16 {
        t.insert("o", &a, &p[..n])?;
        t.commit()?;
        assert!(
            t.object_insert_with_options("o", data.clone(), false)
                .is_err()
        );
        assert!(t.object_remove("o", &a).is_err());
        assert!(
            t.select::<_, Vec<u8>>("o", &a)?
                .object_get::<String>()
                .is_err()
        );
        t.rollback();
        assert_eq!(t.count("o")?, 3);
    }
    Ok(())
}

#[test]
fn shared_sorter_value_is_frozen_per_table_and_the_key_is_owned() -> Result<()> {
    use dbreeze::storage::StorageBuffer;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    let mut key = vec![7u8];
    let data = StorageBuffer::new(vec![10, 20]);
    tx.random_key_sorter()
        .insert_net8(Some("a"), &key, Some(&data))?;
    tx.insert_random_key_sorter_net8(Some("b"), &key, Some(&data))?;
    key[0] = 1;
    data.overwrite(0, &[11])?;
    tx.flush(Some("a"))?;
    data.overwrite(1, &[21])?;
    tx.commit()?;
    data.overwrite(0, &[12])?;
    assert!(!tx.select::<_, Vec<u8>>("a", &key)?.exists());
    assert_eq!(
        tx.select::<_, Vec<u8>>("a", [7u8])?.value()?,
        Some(vec![11, 20])
    );
    assert_eq!(
        tx.select::<_, Vec<u8>>("b", [7u8])?.value()?,
        Some(vec![11, 21])
    );
    tx.insert_random_key_sorter_net8(Some("b"), [7u8], Some(&data))?;
    tx.rollback();
    tx.commit()?;
    assert_eq!(
        tx.select::<_, Vec<u8>>("b", [7u8])?.value()?,
        Some(vec![11, 21])
    );
    Ok(())
}

#[test]
fn shared_identity_and_detached_sorter_follow_clr_rules() -> Result<()> {
    use dbreeze::{Encode, RandomKeySorter, storage::StorageBuffer, utils::FieldError};
    let mut detached = RandomKeySorter::detached();
    assert_eq!(
        *detached.automatic_flush_limit_quantity_per_table(),
        1_000_000
    );
    assert_eq!(
        FieldError::from_io(&detached.flush(None).unwrap_err()),
        Some(FieldError::NullReference)
    );
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let data = StorageBuffer::new(1_i32.encode()?);
    tx.insert_random_key_sorter_net8(Some("seq"), [0u8], Some(&data))?;
    data.overwrite(0, &12_i32.encode()?)?;
    assert_eq!(tx.object_get_new_identity_as::<i32>("seq", None, 0)?, 13);
    data.overwrite(0, &42_i32.encode()?)?;
    let e = tx.random_key_sorter().flush_table_net8(None).unwrap_err();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::ArgumentNull));
    assert_eq!(tx.count("seq")?, 0);
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("seq", [0u8])?.value()?, Some(13));
    Ok(())
}

#[test]
fn clr_constructor_distinguishes_null_empty_and_rejects_zero() -> Result<()> {
    use dbreeze::objects::{Net8Object, Net8ObjectInsertResult};
    let mut write = Net8Object::<Option<Vec<u8>>>::default();
    assert!(write.indexes_net8().is_none());
    write.set_indexes_net8(Some(Vec::new()));
    assert_eq!(write.indexes_net8().map(<[_]>::len), Some(0));
    assert!(ObjectIndex::from_parts_net8(0, Some(&[&88u8])).is_err());
    let mut zero = ObjectIndex::new(1, 88u8)?.primary();
    zero.number = 0;
    assert!(ObjectIndex::new(0, 88u8).is_err());
    let other = ObjectIndex::new(1, 77u8)?.unique();
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    assert!(
        tx.object_insert("o", [1u8, 2, 3], zero.clone(), std::slice::from_ref(&other))
            .is_err()
    );
    write.item.entity = Some(vec![1, 2, 3]);
    write.set_indexes_net8(Some(vec![zero, other.clone()]));
    assert!(
        tx.object_insert_nullable_net8("o", Some(&mut write), false)
            .is_err()
    );
    write.set_indexes_net8(Some(vec![other]));
    let outcome: Net8ObjectInsertResult<_> =
        tx.object_insert_nullable_net8("o", Some(&mut write), false)?;
    assert!(outcome.entity_was_inserted && !outcome.old_entity_was_found);
    tx.commit()?;
    assert_eq!(tx.count("o")?, 1);
    let link = outcome.ptr_to_object.unwrap();
    let read = tx
        .object_get_by_link_net8::<Vec<u8>>("o", Some(&link))?
        .unwrap();
    assert_eq!(read.item.entity, Some(vec![1, 2, 3]));
    assert!(read.indexes_net8().is_none());
    assert!(
        tx.object_get_by_link_net8::<Vec<u8>>("o", Some(&link[..15]))?
            .is_none()
    );
    assert!(
        tx.select::<_, Vec<u8>>("o", [1u8, 76])?
            .object_get_converted_net8::<Vec<u8>>()?
            .is_none()
    );
    Ok(())
}

#[test]
fn shared_index_keeps_one_suffix_after_a_duplicate_aborts_the_call() -> Result<()> {
    use dbreeze::{objects::Net8Object, storage::StorageBuffer};
    let buf = StorageBuffer::new(vec![10]);
    let pk = ObjectIndex::from_buffers_net8(1, std::slice::from_ref(&buf))?.primary();
    let second = ObjectIndex::new(2, 30u8)?;
    let mut input = Net8Object::from(ObjectWrite::new(
        vec![1u8],
        vec![pk, second, ObjectIndex::new(2, 40u8)?],
    ));
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    assert!(tx.object_insert_net8("o", &mut input, false).is_err());
    assert_eq!(input.item.indexes[1].key, [30]);
    input.item.indexes.pop();
    buf.overwrite(0, &[11])?;
    tx.object_insert_net8("o", &mut input, false)?;
    buf.overwrite(0, &[12])?;
    tx.commit()?;
    assert_eq!(tx.count("o")?, 2);
    assert!(tx.select::<_, Vec<u8>>("o", [1u8, 11])?.exists());
    assert!(tx.select::<_, Vec<u8>>("o", [2u8, 30, 11])?.exists());
    Ok(())
}

#[test]
fn clr_object_get_reads_row_prefix_and_converts_zero_length_entity_to_null() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let address = tx.object_insert("o", Vec::<u8>::new(), ObjectIndex::new(1, 10u8)?, &[])?;
    let mut bytes = address.to_vec();
    bytes.push(255);
    tx.insert("o", [9u8], &bytes)?;
    tx.commit()?;
    assert!(
        tx.object_get_by_link_net8::<Vec<u8>>("o", Some(&bytes))?
            .is_none()
    );
    let row = tx.select::<_, Vec<u8>>("o", [9u8])?;
    let read = row.object_get_converted_net8::<Vec<u8>>()?.unwrap();
    assert_eq!(read.item.existing_address, Some(address));
    assert_eq!(read.item.entity, None);
    Ok(())
}

#[test]
fn clr_remove_after_shrinking_a_draft_reads_its_new_index_set() -> Result<()> {
    use dbreeze::objects::Net8Object;
    let db = DBreezeEngine::memory()?;
    for (name, key, remaining) in [
        ("primary", &[1u8, 8][..], 0),
        ("pending", &[2u8, 20, 8][..], 0),
    ] {
        let record = |entity: Vec<u8>, n: u8| -> Result<_> {
            Ok(Net8Object::from(ObjectWrite::new(
                entity,
                vec![
                    ObjectIndex::new(1, 8u8)?.primary(),
                    ObjectIndex::new(2, n)?,
                    ObjectIndex::new(3, 255u8)?.unique(),
                ],
            )))
        };
        {
            let mut tx = db.get_transaction()?;
            tx.object_insert_net8(name, &mut record(vec![7, 8, 9], 10)?, false)?;
            tx.commit()?;
        }
        let mut tx = db.get_transaction()?;
        tx.object_insert_net8(name, &mut record(vec![1], 20)?, false)?;
        tx.object_remove_net8(name, Some(key), false)?;
        tx.commit()?;
        assert_eq!(tx.count(name)?, remaining);
        assert!(!tx.select::<_, Vec<u8>>(name, [1u8, 8])?.exists());
        assert_eq!(
            tx.select::<_, Vec<u8>>(name, [2u8, 20, 8])?.exists(),
            remaining > 0
        );
        assert_eq!(
            tx.select::<_, Vec<u8>>(name, [3u8, 255])?.exists(),
            remaining > 0
        );
    }
    Ok(())
}
