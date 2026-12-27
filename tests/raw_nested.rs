use dbreeze::{
    Configuration, Result, Scan,
    liana_trie::{DirectRow, LTrie},
    storage::{Storage, StorageLayer, TrieSettings},
};

fn table(width: u16) -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings {
            pointer_length: width,
        },
        Configuration::default(),
    )?)
}
#[test]
fn staged_generations_reuse_addresses_without_publishing_a_root() -> Result<()> {
    let mut t = table(5)?;
    t.add(b"abcd", Some(b"d"), false)?;
    t.add(b"abce", Some(b"e"), false)?;
    let records = t.storage().table_read(false, 0u64, 4096)?.len();
    t.save_gm_nodes_starting_from(8)?;
    assert_eq!(t.storage().table_read(false, 0u64, 4096)?.len(), records);
    t.save_gm_nodes_starting_from(3)?;
    let leaves = t.storage().table_read(false, 0u64, 4096)?.len();
    assert!(leaves > records);
    t.save_gm_nodes_starting_from(3)?;
    assert_eq!(t.storage().table_read(false, 0u64, 4096)?.len(), leaves);
    t.save_gm_nodes_starting_from(-1)?;
    let all = t.storage().table_read(false, 0u64, 4096)?.len();
    assert!(all > leaves);
    assert_eq!(t.storage().table_read(false, 0u64, 64)?, vec![0; 64]);
    assert_eq!(t.count(true), 0);
    t.itr_commit()?;
    assert_eq!(t.storage().table_read(false, 0u64, 4096)?.len(), all);
    assert!(t.save_gm_nodes_starting_from(0).is_err());
    t.itr_commit_finished()?;
    assert_eq!(t.count(true), 2);
    t.add(b"abc", None, false)?;
    t.save_gm_nodes_starting_from(0)?;
    t.remove(b"abcd", false)?;
    t.commit()?;
    assert!(t.get_key(b"abc", true, true)?.exists());
    assert!(!t.get_key(b"abcd", true, true)?.exists());
    Ok(())
}
#[test]
fn nested_siblings_relocation_and_rollback_after_prepare() -> Result<()> {
    let mut t = table(5)?;
    assert!(!t.get_table(b"key", 0, false)?.exists());
    t.insert_table(b"key", 0)?.insert(1_i32, "first")?;
    let mut two = t.insert_table(b"key", 2)?;
    two.insert(-5_i32, "second")?;
    let mut sub = two.get_table(4_i32, 1)?;
    sub.insert(17_i32, "third")?;
    t.commit()?;
    t.insert_table(b"key", 3)?.insert(1_i32, "fourth")?;
    let mut two = t.insert_table(b"key", 2)?;
    two.get_table(4_i32, 1)?.insert(17_i32, "different")?;
    two.remove(-5_i32)?;
    t.itr_commit()?;
    let draft = t.get_table(b"key", 2, false)?;
    assert_eq!(draft.count(), 1);
    assert_eq!(
        draft
            .get_table(4_i32, 1)?
            .select::<i32, String>(17)?
            .value()?
            .unwrap(),
        "different"
    );
    let row = DirectRow::<String, Vec<u8>>::from_raw(t.get_key(b"key", true, false)?)?;
    assert_eq!(row.key.as_deref(), Some("key"));
    assert_eq!(row.value()?.unwrap().len(), 192);
    assert_eq!(row.get_table(2)?.count(), 2);
    assert!(!row.get_table(3)?.exists());
    t.rollback()?;
    let deep = t.get_table(b"key", 2, true)?.get_table(4_i32, 1)?;
    assert_eq!(deep.select::<i32, String>(17)?.value()?.unwrap(), "third");
    assert_eq!(
        t.get_table(b"key", 0, true)?
            .select::<i32, String>(1)?
            .value()?
            .unwrap(),
        "first"
    );
    Ok(())
}
#[test]
fn nested_descriptors_fit_both_the_master_and_the_child() -> Result<()> {
    use dbreeze::utils::FieldError;
    for width in [2, 4, 5, 6, 8] {
        let mut t = table(width)?;
        let mut slot = t.insert_table(b"k", 0)?;
        let link = slot.insert_data_block(None, Some(b"kept"))?;
        let mut bad = link;
        bad[7 - usize::from(width.min(5))] = 1;
        let err = slot
            .insert_data_block(Some(bad), Some(b"lost"))
            .unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        let saved = slot.insert(1, bad)?;
        let read = slot.as_read();
        let row = read.select::<i32, Vec<u8>>(1)?;
        let direct = read.select_direct::<i32, Vec<u8>>(saved.pointer)?;
        let scanned = read.scan::<i32, Vec<u8>>(Scan::default()).next().unwrap()?;
        for error in [
            read.select_data_block(&bad).unwrap_err(),
            row.get_data_block(0).unwrap_err(),
            direct.get_data_block(0).unwrap_err(),
            scanned.get_data_block(0).unwrap_err(),
        ] {
            assert_eq!(FieldError::from_io(&error), Some(FieldError::Argument));
        }
        assert_eq!(read.select_data_block(&link)?, Some(b"kept".to_vec()));
    }
    Ok(())
}
#[test]
fn typed_nested_rows_partial_values_direct_and_block_links() -> Result<()> {
    let mut t = table(5)?;
    let mut sub = t.insert_table(b"k", 1)?;
    let ptr = sub.insert_data_block(None, Some(b"payload"))?;
    let link = sub.insert_data_block(None, Some(&ptr))?;
    let info = sub.insert(7_i32, link.to_vec())?;
    let same = sub.insert_or_skip(7_i32, "skip", true)?;
    assert_eq!(info.pointer, same.pointer);
    assert!(same.was_updated);
    sub.insert_part(9_i32, 3, b"y")?;
    sub.insert_part(9_i32, 0, b"x")?;
    let mut read = sub.as_read();
    read.values_lazy_loading_is_on = false;
    let r = read.select_direct::<i32, Vec<u8>>(info.pointer)?;
    assert_eq!(r.key, Some(7));
    assert_eq!(r.get_data_block(0)?.unwrap(), ptr);
    assert_eq!(
        r.get_data_block_with_fixed_address::<String>(0)?.unwrap(),
        "payload"
    );
    let rows = read
        .scan::<i32, Vec<u8>>(Scan::default().backward())
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(rows[0].value()?.unwrap(), b"x\0\0y");
    assert_eq!(rows[1].link_to_value(), Some(info.pointer));
    let absent = read.select::<i32, Vec<u8>>(404)?;
    assert!(!absent.exists());
    assert_eq!(absent.key, None);
    assert_eq!(absent.value()?, None);
    assert!(
        read.select_direct::<i32, i32>(u64::MAX.to_be_bytes())
            .is_err()
    );
    sub.clear()?;
    assert_eq!(sub.count(), 0);
    t.commit()?;
    assert_eq!(t.get_table(b"k", 1, true)?.count(), 0);
    Ok(())
}
#[test]
fn reject_slot_overflow_before_mutation() -> Result<()> {
    for width in 1..=8 {
        let mut t = table(width)?;
        let slot = u32::MAX;
        assert!(t.insert_table(b"k", slot).is_err());
        assert!(!t.get_table(b"k", slot, false)?.exists());
        assert_eq!(t.count(false), 0);
        assert_eq!(t.storage().table_read(false, 0u64, 4096)?.len(), 64);
    }
    Ok(())
}
#[test]
fn nested_direct_links_and_rollback_on_every_master_width() -> Result<()> {
    for width in 1..=8 {
        let mut t = table(width)?;
        let link = t.insert_table(b"k", 0)?.insert(1u8, vec![1u8, 2])?.pointer;
        t.commit()?;
        t.insert_table(b"k", 0)?.insert(1u8, vec![3u8, 4])?;
        assert_eq!(
            t.get_table(b"k", 0, false)?
                .select::<u8, Vec<u8>>(1)?
                .value()?
                .unwrap(),
            [3, 4]
        );
        t.rollback()?;
        let child = t.get_key(b"k", true, true)?.get_table(0)?;
        assert_eq!(child.count(), 1);
        let direct = child.select_direct::<u8, Vec<u8>>(link)?;
        assert_eq!(direct.key, Some(1));
        assert_eq!(direct.value()?.unwrap(), [1, 2]);
    }
    Ok(())
}
#[test]
fn mixed_width_rejection_preserves_the_header_and_other_edits() -> Result<()> {
    for width in [4, 8] {
        let mut t = table(width)?;
        let mut root = [0; 64];
        root[..2].copy_from_slice(&[1, 1]);
        let signature = 10 + usize::from(width);
        root[signature..signature + 18].copy_from_slice(b"dbreeze.tiesky.com");
        t.add(&[4], Some(&root), false)?;
        t.add(&[5], Some(&[1]), false)?;
        t.commit()?;
        t.add(&[5], Some(&[2]), false)?;
        assert!(t.get_table(&[4], 0, true).is_err());
        assert!(t.insert_table(&[4], 0).is_err());
        let mut row = t.get_key(&[4], true, true)?.into_net8();
        assert!(t.get_table_net8(&mut row, 0, true).is_err());
        assert!(t.insert_table_net8(&[4], 0).is_err());
        assert_eq!(
            t.get_key(&[5], false, true)?
                .get_full_value(false)?
                .unwrap(),
            [2]
        );
        t.commit()?;
        assert_eq!(
            t.get_key(&[5], true, true)?.get_full_value(true)?.unwrap(),
            [2]
        );
        assert_eq!(
            t.get_key(&[4], true, true)?.get_full_value(true)?.unwrap(),
            root
        );
    }
    Ok(())
}
#[test]
fn direct_rejects_bad_inputs_before_undoing_edits() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    use dbreeze::utils::FieldError;
    let oversized = vec![1; 65536];
    for width in 1..=8 {
        let mut t = table(width)?;
        t.add(&[2], Some(&[10]), false)?;
        t.commit()?;
        t.add(&[2], Some(&[20]), false)?;
        let err = t.insert_table_net8(&oversized, 0).err().unwrap();
        assert_eq!(
            DBreezeException::from_io(&err).unwrap().code,
            DBreezeErrorCode::KeyTooLong
        );
        let err = t.insert_table(&oversized, 1 << 26).err().unwrap();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::ArgumentOutOfRange)
        );
        t.insert_table_net8(&[], 0)?.insert(1, 1)?;
        t.commit()?;
        assert_eq!(t.count(true), 2);
        assert_eq!(
            t.get_key(&[2], true, true)?.get_full_value(true)?.unwrap(),
            [20]
        );
        let mut row = t.get_key(&[], true, true)?.into_net8();
        assert_eq!(t.get_table_net8(&mut row, 0, true)?.count(), 1);
        row.key = None;
        assert!(!t.get_table_net8(&mut row, 0, true)?.exists());
    }
    Ok(())
}
#[test]
fn child_uses_five_byte_offsets_independent_of_master() -> Result<()> {
    for width in 1..=8 {
        let mut t = table(width)?;
        t.insert_table_net8(&[4], 0)?.insert(7i32, "one")?;
        t.commit()?;
        let mut row = t.get_key(&[4], true, true)?.into_net8();
        let child = t.get_table_net8(&mut row, 0, true)?;
        assert_eq!(child.count(), 1);
        assert_eq!(
            child.select::<i32, String>(7)?.value()?.as_deref(),
            Some("one")
        );
        assert!(!t.get_table_net8(&mut row, u32::MAX, true)?.exists());
        let mut typed =
            dbreeze::liana_trie::Net8DirectRow::<Vec<u8>, Vec<u8>>::from_raw(Some(row), true)?;
        assert!(typed.get_table(1 << 26)?.is_none());
        assert_eq!(typed.get_table(0)?.unwrap().count(), 1);
    }
    Ok(())
}
#[test]
fn child_at_second_level_keeps_its_own_width() -> Result<()> {
    let mut t = table(2)?;
    t.insert_table_net8(b"k", 1)?
        .get_table(17i32, 2)?
        .insert(-2i32, "deep")?;
    t.commit()?;
    let mut row = t.get_key(b"k", true, true)?.into_net8();
    assert!(!t.get_table_net8(&mut row, (1 << 26) + 1, true)?.exists());
    let top = t.get_table_net8(&mut row, 1, true)?;
    let inner = top.get_table(17i32, 2)?;
    assert_eq!(
        inner.select::<i32, String>(-2)?.value()?.as_deref(),
        Some("deep")
    );
    Ok(())
}
#[test]
fn get_table_checks_ownership_and_only_historical_replay_reverts_the_draft() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    use dbreeze::utils::FieldError;
    let mut t = table(5)?;
    t.insert_table_net8(b"k", 0)?.insert(7i32, "retained")?;
    t.commit()?;
    for slot in [(1 << 25) - 1, 1 << 25, u32::MAX] {
        t.add(b"draft", Some(&[1]), false)?;
        t.insert_table_net8(b"k", 0)?.insert(7i32, "altered!")?;
        let rejection = t.insert_table_net8(b"k", slot).err().unwrap();
        assert_eq!(
            FieldError::from_io(&rejection),
            Some(FieldError::ArgumentOutOfRange)
        );
        assert!(t.get_key(b"draft", false, true)?.exists());
        assert_eq!(
            t.get_table(b"k", 0, false)?
                .select::<i32, String>(7)?
                .value()?
                .as_deref(),
            Some("altered!")
        );
        let error = t.insert_table_replay_net8(b"k", slot).err().unwrap();
        assert_eq!(
            FieldError::from_io(&error).unwrap().exception_name(),
            "ArgumentOutOfRangeException"
        );
        assert!(!t.get_key(b"draft", false, true)?.exists());
        assert_eq!(
            t.get_table(b"k", 0, false)?
                .select::<i32, String>(7)?
                .value()?
                .as_deref(),
            Some("retained")
        );
    }
    let other = table(5)?;
    let mut row = t.get_key(b"k", true, true)?.into_net8();
    let error = other.get_table_net8(&mut row, 0, true).err().unwrap();
    assert_eq!(
        DBreezeException::from_io(&error).unwrap().code,
        DBreezeErrorCode::StaleTableLinks
    );
    Ok(())
}
