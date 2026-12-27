use dbreeze::{
    Configuration, Result,
    liana_trie::{LTrie, Net8OpenTable, SharedTrie, Transactable},
    storage::{Net8StorageLayer, Storage, StorageLayer, TrieSettings},
    utils::FieldError,
};

fn compatible() -> Result<LTrie<Net8StorageLayer>> {
    LTrie::new(Net8StorageLayer::new(
        "memory",
        Some(TrieSettings::default()),
        Some(Configuration::default()),
    )?)
}

#[test]
fn raw_participant_can_distinguish_an_empty_name_from_an_unset_name() -> Result<()> {
    let mut tree = compatible()?;
    assert_eq!(tree.table_name_net8(), None);
    let p: &mut dyn Transactable = &mut tree;
    p.set_table_name(String::new());
    assert_eq!(p.table_name_net8(), Some(""));
    p.set_table_name_net8(None);
    assert_eq!(tree.table_name_net8(), None);
    tree.dt_table_fixed = i64::MIN;
    let (root, stamp) = tree.get_trie_read_node_with_version();
    assert_eq!(root.records_count(), 0);
    assert_eq!(stamp, i64::MIN);
    Ok(())
}

#[test]
fn native_participant_rejects_out_of_order_finish_and_writes() -> Result<()> {
    let mut tree = LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?;
    tree.add(&[1], Some(&[1]), false)?;
    assert!(tree.itr_commit_finished().is_err());
    tree.itr_commit()?;
    assert!(tree.add(&[1], Some(&[2]), false).is_err());
    tree.itr_commit()?;
    tree.itr_commit_finished()?;
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![1]));
    Ok(())
}

#[test]
fn compatible_participant_rejects_late_writes_and_preserves_a_missing_prepare() -> Result<()> {
    let mut tree = compatible()?;
    tree.add(&[1], Some(&[99]), false)?;
    tree.commit()?;
    tree.add(&[1], Some(&[1]), false)?;
    tree.itr_commit()?;
    let err = tree.add(&[1], Some(&[3]), false).unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
    assert!(tree.single_commit().is_err());
    tree.itr_commit()?;
    tree.itr_commit_finished()?;
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![1]));
    assert_eq!(tree.get_key(&[1], false, false)?.value, Some(vec![1]));
    tree.single_commit()?;
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![1]));
    tree.add(&[1], Some(&[4]), false)?;
    tree.single_commit()?;
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![4]));
    tree.add(&[1], Some(&[5]), false)?;
    let err = tree.itr_commit_finished().unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![4]));
    assert_eq!(tree.get_key(&[1], false, false)?.value, Some(vec![5]));
    tree.single_commit()?;
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![5]));
    Ok(())
}

#[test]
fn idempotent_prepare_freezes_all_writers_including_nested_slots() -> Result<()> {
    fn refused<T>(result: Result<T>) {
        let err = result.err().expect("prepared trie accepted a mutation");
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
    }

    fn exercise<S: Storage>(mut tree: LTrie<S>) -> Result<()> {
        tree.insert_table(&[9], 0)?.insert(1_i32, 41_i32)?;
        tree.single_commit()?;
        let version = tree.dt_table_fixed;
        tree.itr_commit_finished()?;
        assert_eq!(tree.dt_table_fixed, version);
        tree.add(&[10], Some(&[61]), false)?;
        refused(tree.itr_commit_finished());
        assert_eq!(tree.count(false), 2);
        assert_eq!(tree.count(true), 1);
        let reader = tree.get_trie_read_node().link_to_zero_node().to_vec();
        tree.itr_commit()?;
        let link = tree.draft_root().link_to_zero_node().to_vec();
        let prepared = tree.storage().table_read(false, 0, 4096)?;
        tree.itr_commit()?;
        assert_eq!(tree.get_trie_read_node().link_to_zero_node(), reader);
        assert_eq!(tree.draft_root().link_to_zero_node(), link);
        assert_eq!(tree.count(true), 1);
        refused(tree.add(&[10], Some(&[88]), true));
        refused(tree.add_partially(&[10], &[1], 0));
        refused(tree.remove(&[10], true));
        refused(tree.change_key(&[10], &[11]));
        refused(tree.remove_all(true));
        refused(tree.remove_all(false));
        refused(tree.insert_data_block(None, Some(&[99])));
        refused(tree.insert_table(&[9], 0));
        refused(tree.insert_table_net8(&[9], 1));
        refused(tree.save_gm_nodes_starting_from(0));
        refused(tree.edit_root().add_key(Some(&[1]), None, false));
        refused(tree.single_commit());
        assert_eq!(tree.dt_table_fixed, version);
        assert_eq!(tree.storage().table_read(false, 0, 4096)?, prepared);
        let child = tree.get_table(&[9], 0, true)?;
        assert_eq!(child.select::<i32, i32>(1)?.value()?, Some(41));
        assert!(!child.select::<i32, i32>(2)?.exists());
        tree.itr_commit_finished()?;
        let version = tree.dt_table_fixed;
        tree.itr_commit_finished()?;
        assert_eq!(tree.dt_table_fixed, version);
        assert_eq!(tree.count(true), 2);
        assert_eq!(tree.get_key(&[10], true, false)?.value, Some(vec![61]));
        tree.insert_table(&[9], 0)?.insert(2_i32, 42_i32)?;
        tree.itr_commit()?;
        tree.itr_commit_finished()?;
        assert_eq!(
            tree.get_table(&[9], 0, true)?
                .select::<i32, i32>(2)?
                .value()?,
            Some(42)
        );
        Ok(())
    }

    exercise(compatible()?)?;
    exercise(LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?)
}

#[test]
fn nullable_open_table_releases_only_the_reference_present_at_disposal() -> Result<()> {
    let first = SharedTrie::new(compatible()?);
    let replacement = SharedTrie::new(compatible()?);
    let mut open = Net8OpenTable::new(Some(first.clone()));
    assert!(open.remove(1)?);
    assert!(!first.is_closed());
    open.trie = Some(replacement.clone());
    open.dispose();
    assert!(replacement.is_closed());
    assert!(open.trie.as_ref().unwrap().same_trie(&replacement));
    let err = replacement.with(|t| t.commit()).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::ObjectDisposed));
    open.trie = Some(first.clone());
    open.dispose();
    assert!(!first.is_closed());
    first.with(|tree| tree.single_rollback())?;
    open.add()?;
    assert!(open.remove(1)?);
    let err = open.remove(u64::MAX).unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
    assert_eq!(open.usage_count(), 0);
    Ok(())
}
