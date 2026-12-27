use dbreeze::{
    Configuration, DBreezeEngine, Result,
    liana_trie::{LTrie, Net8DirectRow},
    storage::{StorageLayer, TrieSettings},
};
fn tree() -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)
}
#[test]
fn direct_row_freezes_key_and_presence_but_uses_live_fields() -> Result<()> {
    let mut t = tree()?;
    t.add(&[1], Some(&[1, 2, 3]), false)?;
    t.commit()?;
    let raw = t.get_key(&[1], true, true)?.into_net8();
    let mut r = Net8DirectRow::<u8, i32>::from_raw(Some(raw), true)?;
    assert_eq!(r.key(), &1);
    assert!(r.exists());
    assert_eq!(r.get_value_from(1)?, Some(vec![2, 3]));
    assert!(!r.raw().unwrap().value_is_read_out);
    assert!(r.value().is_err());
    assert!(r.raw().unwrap().value_is_read_out);
    assert_eq!(r.value_bytes()?, Some([1, 2, 3].as_slice()));
    let raw = r.raw_mut().unwrap();
    raw.value = Some(vec![128, 0, 0, 42]);
    raw.key = Some(vec![2]);
    assert_eq!(r.value()?, 42);
    let raw = r.raw_mut().unwrap();
    raw.set_link_to_value(Some(vec![0; 5]))?;
    assert!(!raw.exists());
    assert!(r.exists());
    assert_eq!(r.key(), &1);
    assert_eq!(r.value_bytes()?, None);
    assert_eq!(r.link_to_value()?, Some(vec![0; 8]));
    r.raw_mut().unwrap().set_link_to_value(None)?;
    assert_eq!(r.value_bytes()?, None);
    assert_eq!(r.link_to_value()?, Some(vec![0; 8]));
    Ok(())
}
#[test]
fn missing_and_null_values_cache_differently() -> Result<()> {
    let mut t = tree()?;
    t.add(&[1], None, false)?;
    t.commit()?;
    let mut missing = Net8DirectRow::<u8, String>::from_raw(None, true)?;
    assert_eq!(missing.value()?, None);
    assert_eq!(missing.key(), &0);
    assert!(missing.get_table(0)?.is_none());
    let mut found = Net8DirectRow::<u8, String>::from_raw(
        Some(t.get_key(&[1], true, true)?.into_net8()),
        true,
    )?;
    assert!(found.exists());
    assert_eq!(found.value()?, None);
    assert!(found.raw().unwrap().value_is_read_out);
    assert_eq!(found.get_value_part(0, 0)?, None);
    Ok(())
}
#[test]
fn direct_block_and_object_reads_leave_lazy_fields_untouched() -> Result<()> {
    let mut t = tree()?;
    let data = [0, 4, 128, 0, 0, 7, 2, 1, 1];
    let inner = t.insert_data_block_net8(None, Some(&data))?;
    let addr = t.insert_data_block_net8(None, Some(&inner))?;
    t.add(&[1], Some(&addr), false)?;
    t.commit()?;
    let mut r = Net8DirectRow::<u8, Vec<u8>>::from_raw(
        Some(t.get_key(&[1], true, true)?.into_net8()),
        true,
    )?;
    assert_eq!(r.get_data_block(0)?, Some(inner.to_vec()));
    assert_eq!(
        r.get_data_block_with_fixed_address::<Vec<u8>>(0)?,
        Some(data.to_vec())
    );
    let object = r.object_get::<i32>()?.unwrap();
    assert_eq!(object.item.existing_address, Some(addr));
    assert_eq!(object.item.entity, 7);
    assert!(!r.raw().unwrap().value_is_read_out);
    assert_eq!(r.value()?, Some(addr.to_vec()));
    assert_eq!(r.object_get::<i32>()?.unwrap().item.entity, 7);
    Ok(())
}
#[test]
fn clr_slot_wrap_is_opt_in_for_transaction_writes() -> Result<()> {
    const WRAP: u32 = 1 << 26;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert_table("p", 1, 2)?
        .get_table(3, 2)?
        .insert(4, "before")?;
    tx.commit()?;
    assert_eq!(tx.select_table("p", 1, WRAP + 2)?.try_count()?, 0);
    assert!(tx.insert_table("p", 1, WRAP + 2).is_err());
    assert!(tx.insert_table_net8("p", 1, WRAP + 2).is_err());
    tx.rollback();
    tx.insert_table_replay_net8("p", 1, WRAP + 2)?
        .get_table_replay_net8(3, WRAP + 2)?
        .insert(4, "after")?;
    tx.commit()?;
    let parent = tx.select_table("p", 1, 2)?;
    assert_eq!(
        parent.get_table(3, 2)?.select::<String>(4)?.as_deref(),
        Some("after")
    );
    let via_row = tx.select::<_, Vec<u8>>("p", 1)?.get_table_net8(WRAP + 2)?;
    assert_eq!(via_row.try_count()?, 0);
    let via_row = tx.select::<_, Vec<u8>>("p", 1)?.get_table_net8(2)?;
    assert_eq!(via_row.get_table_net8(3, WRAP + 2)?.try_count()?, 0);
    assert_eq!(
        via_row
            .get_table_net8(3, 2)?
            .select::<String>(4)?
            .as_deref(),
        Some("after")
    );
    assert_eq!(tx.select_table_net8("p", 1, u32::MAX)?.try_count()?, 0);
    Ok(())
}

#[test]
fn print_out_never_loads_or_decodes_a_row() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.insert("log", 1, vec![42u8; 3])?;
    tx.commit()?;
    tx.values_lazy_loading_is_on = true;
    for key in [1, 2] {
        let row = tx.select::<i32, i64>("log", key)?;
        assert!(!row.is_value_loaded());
        row.print_out("")?;
        row.print_out_net8(None);
        row.print_out_net8(Some("a\0🌍"));
        assert!(!row.is_value_loaded());
        if key == 1 {
            assert!(row.value().is_err());
            assert!(row.is_value_loaded());
            row.print_out("cached")?;
        }
    }
    Ok(())
}

#[test]
fn raw_constructor_captures_key_and_keeps_bytes_across_registry_changes() -> Result<()> {
    use dbreeze::data_types::{Net8CustomSerializator, Net8DataTypesConvertor};
    let mut t = tree()?;
    t.add(&[1], Some(&[10]), false)?;
    t.commit()?;
    let mut registry = Net8DataTypesConvertor::default();
    let mut codec = Net8CustomSerializator::default();
    let make = || t.get_key(&[1], true, true).map(|row| Some(row.into_net8()));
    let first = Net8DirectRow::<u8, u8>::from_raw_with_registry(make()?, true, &registry, &codec)?;
    assert_eq!(*first.key(), 1);
    let absent = Net8DirectRow::<u8, u8>::from_raw_with_registry(None, true, &registry, &codec)?;
    assert!(!absent.exists());
    assert_eq!(*absent.key(), 0);
    codec.byte_array_deserializator = Some(Box::new(|_, _| Ok(Some(Box::new(23u8)))));
    let mut row =
        Net8DirectRow::<u8, u8>::from_raw_with_registry(make()?, true, &registry, &codec)?;
    assert_eq!(*row.key(), 1);
    codec.byte_array_deserializator = None;
    assert_eq!(row.value_with_registry(&registry, &codec)?, 10);
    assert_eq!(row.value_bytes()?, Some([10].as_slice()));
    registry.initialize()?;
    assert_eq!(row.value_with_registry(&registry, &codec)?, 10);
    assert_eq!(*row.key(), 1);
    Ok(())
}
