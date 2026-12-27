use dbreeze::{DBreezeEngine, Result};

#[test]
fn empty_write_never_creates_a_schema_row_and_clear_is_rollbackable() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.insert_dictionary::<i32, String>("unused", None, [], true)?;
    t.insert_hash_set::<i32>("other", None, [], false)?;
    t.commit()?;
    assert!(!db.scheme().if_user_table_exists("unused")?);
    assert!(!db.scheme().if_user_table_exists("other")?);
    t.insert_hash_set("data", None, [1, 2], true)?;
    t.commit()?;
    t.insert_hash_set::<i32>("data", None, [], false)?;
    assert_eq!(t.count("data")?, 2);
    t.insert_hash_set::<i32>("data", None, [], true)?;
    assert_eq!(t.count("data")?, 0);
    t.rollback();
    assert_eq!(t.count("data")?, 2);
    Ok(())
}

#[test]
fn retained_dictionary_entries_keep_eligible_direct_links() -> Result<()> {
    let path = std::path::PathBuf::from(".artifacts/test").join(format!(
        "collections-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for db in [DBreezeEngine::memory()?, DBreezeEngine::open(path)?] {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["main", "nested"])?;
        let parent = Some(([17u8].as_slice(), 1));
        for (name, slot) in [("main", None), ("nested", parent)] {
            t.insert_dictionary(name, slot, [(1, "one"), (2, "two"), (3, "end")], false)?;
        }
        t.commit()?;
        let a = t.select::<_, String>("main", 2)?.link_to_value().unwrap();
        let b = t
            .select_table("nested", 17u8, 1)?
            .select_row::<_, String>(2)?
            .link_to_value()
            .unwrap();
        for (name, slot) in [("main", None), ("nested", parent)] {
            t.insert_dictionary(name, slot, [(2, "TWO"), (4, "four")], true)?;
            let map = t.select_dictionary::<i32, String>(name, slot)?;
            assert_eq!(map.into_keys().collect::<Vec<_>>(), [2, 4]);
        }
        t.commit()?;
        assert_eq!(t.select::<_, String>("main", 2)?.link_to_value(), Some(a));
        assert_eq!(
            t.select_direct::<i32, String>("main", a)?
                .value()?
                .as_deref(),
            Some("TWO")
        );
        let nested = t.select_table("nested", 17u8, 1)?;
        assert_eq!(nested.select_row::<_, String>(2)?.link_to_value(), Some(b));
        assert_eq!(
            nested.select_direct::<i32, String>(b)?.value()?.as_deref(),
            Some("TWO")
        );
    }
    Ok(())
}

#[test]
fn row_table_name_and_partial_read_boundaries_follow_net8() -> Result<()> {
    use dbreeze::Scan;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1, [1, 2, 3])?;
    tx.insert("b", 2, Vec::<u8>::new())?;
    tx.insert_null("b", 3)?;
    tx.commit()?;
    for lazy in [true, false] {
        tx.values_lazy_loading_is_on = lazy;
        let row = tx.select::<_, Vec<u8>>("a", 1)?;
        assert!(row.table_name.is_none());
        assert_eq!(row.get_value_from(1)?, Some(vec![2, 3]));
        assert_eq!(row.get_value_from(3)?, Some(vec![]));
        assert_eq!(row.get_value_from(4)?, None);
        assert_eq!(row.get_value_part(usize::MAX, 0)?, Some(vec![]));
        assert_eq!(row.get_value_part(usize::MAX, usize::MAX)?, None);
        assert_eq!(row.is_value_loaded(), !lazy);
        assert_eq!(
            tx.select::<_, Vec<u8>>("b", 2)?.get_value_from(9)?,
            Some(vec![])
        );
        for key in [3, 4] {
            assert_eq!(tx.select::<_, Vec<u8>>("b", key)?.get_value_from(0)?, None);
        }
        let direct = tx.select_direct::<i32, Vec<u8>>("a", row.link_to_value().unwrap())?;
        assert!(direct.table_name.is_none());
        for item in tx.select_forward::<i32, Vec<u8>>("a")? {
            assert!(item?.table_name.is_none());
        }
        let merged = tx
            .multi_scan::<i32, Vec<u8>>(&["a", "b"], Scan::default())?
            .collect::<Result<Vec<_>>>()?;
        let sources: Vec<_> = merged.iter().map(|r| r.table_name.as_deref()).collect();
        assert_eq!(sources, [Some("a"), Some("b"), Some("b")]);
    }
    Ok(())
}

#[test]
fn clr_replacement_compares_reloaded_reference_keys_by_identity() -> Result<()> {
    use dbreeze::data_types::{DbUtf8, Net8ArrayKey};
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let addr = |t: &dbreeze::Transaction<'_>, k: &[u8]| -> Result<_> {
        Ok(t.select::<_, i32>("arrays", k)?.link_to_value().unwrap())
    };
    tx.insert_dictionary("arrays", None, [(vec![], 1), (vec![9u8], 2)], false)?;
    tx.commit()?;
    let empty = addr(&tx, &[])?;
    let nine = addr(&tx, &[9])?;
    tx.insert_dictionary(
        "arrays",
        None,
        [(&[][..], 3), (&[9][..], 4), (&[9][..], 5)],
        true,
    )?;
    assert_eq!(addr(&tx, &[])?, empty);
    assert_ne!(addr(&tx, &[9])?, nine);
    assert_eq!(
        tx.select_direct::<Vec<u8>, i32>("arrays", nine)?.value()?,
        Some(2)
    );
    assert_eq!(tx.select::<_, i32>("arrays", [9u8])?.value()?, Some(5));
    tx.commit()?;
    tx.insert_dictionary("arrays", None, [(Net8ArrayKey(&[]), 6)], true)?;
    assert_ne!(addr(&tx, &[])?, empty);
    assert_eq!(tx.count("arrays")?, 1);
    tx.rollback();
    assert_eq!(addr(&tx, &[])?, empty);
    let mut t = tx.insert_table("arrays", b"owner", 0)?;
    t.insert_hash_set([DbUtf8("key".into())], true)?;
    let old = t.select_row::<_, Vec<u8>>("key")?.link_to_value();
    t.insert_hash_set([DbUtf8("key".into())], true)?;
    assert_ne!(t.select_row::<_, Vec<u8>>("key")?.link_to_value(), old);
    Ok(())
}

#[test]
fn clr_collections_handle_empty_terminal_key_and_default_values() -> Result<()> {
    use dbreeze::Net8DictionaryComparer;
    let db = DBreezeEngine::memory()?;
    for parent in [None, Some((&[1u8][..], 0))] {
        let mut tx = db.get_transaction()?;
        let table = if parent.is_some() { "nested" } else { "main" };
        tx.insert_hash_set(table, parent, ["a", ""], false)?;
        tx.commit()?;
        for lazy in [true, false] {
            tx.values_lazy_loading_is_on = lazy;
            assert_eq!(
                tx.select_hash_set_net8::<String>(table, parent)?,
                [Some("a".to_owned()), Some(String::new())].into()
            );
            let map = tx.select_dictionary_net8::<String, i32>(table, parent)?;
            assert_eq!(map[&Some(String::new())], 0);
            for comparer in [
                Net8DictionaryComparer::Default,
                Net8DictionaryComparer::Custom,
            ] {
                tx.insert_dictionary_net8::<String, i32>(table, parent, [], true, comparer)?;
                assert!(
                    tx.select_dictionary_net8::<String, i32>(table, parent)?
                        .is_empty()
                );
                tx.rollback();
            }
            tx.insert_hash_set::<String>(table, parent, [], true)?;
            assert!(tx.select_hash_set_net8::<String>(table, parent)?.is_empty());
            tx.rollback();
        }
    }
    Ok(())
}

#[test]
fn clr_dictionary_rejects_duplicate_decoded_keys_and_child_resets_lazy_loading() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", [0xfeu8], 1_i32)?;
    tx.insert("t", [0xffu8], 2_i32)?;
    let err = tx
        .select_dictionary_net8::<String, i32>("t", None)
        .unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
    tx.values_lazy_loading_is_on = false;
    {
        let mut first = tx.insert_table("t", 1u8, 0)?;
        assert!(!first.values_lazy_loading_is_on);
        let mut second = first.get_table(2u8, 0)?;
        assert!(second.values_lazy_loading_is_on);
        second.insert(3, 4)?;
    }
    tx.commit()?;
    let first = tx.select_table("t", 1u8, 0)?;
    assert!(!first.values_lazy_loading_is_on);
    assert!(first.get_table(2u8, 0)?.values_lazy_loading_is_on);
    Ok(())
}
