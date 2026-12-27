use dbreeze::{
    DBreezeEngine, Result,
    data_structures::{DataAsTree, TreeNode},
};

#[test]
fn tree_edits_rename_delete_and_rollback() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    {
        let mut r = DataAsTree::new("tree", &mut tx, false);
        let folder = r.add_node(0, TreeNode::new("Folder", None)?)?;
        let mut nodes = [
            TreeNode::new("Name", Some(vec![1, 2, 3]))?,
            TreeNode::new("NAME", Some(vec![]))?,
        ];
        r.add_nodes(folder.node_id, &mut nodes)?;
        assert_eq!(nodes[0].node_id, 2);
        assert_eq!(r.get_nodes_by_name("na")?.len(), 2);
        assert!(r.get_nodes_by_name("NA")?.is_empty());
        assert_eq!(r.get_content(&nodes[1])?, Some(vec![]));
        assert_eq!(r.get_content(&folder)?, None);
    }
    tx.commit()?;
    {
        let mut r = DataAsTree::new("tree", &mut tx, true);
        let mut first = r.get_node_by_parent_id_and_node_id(1, 2)?.unwrap();
        assert_eq!(first.node_content, None);
        assert_eq!(r.get_content(&first)?, Some(vec![1, 2, 3]));
        let prior = first.clone();
        first.node_name = "renamed".into();
        first.node_content = Some(vec![4, 5, 6, 7]);
        let moved = r.add_node(0, first)?;
        assert_eq!(r.get_content(&moved)?, Some(vec![4, 5, 6, 7]));
        assert!(r.get_content(&prior).is_err());
        assert_eq!(r.get_nodes_by_name("na")?.len(), 1);
        assert_eq!(r.get_nodes_by_name("ren")?.len(), 1);
        let mut last = r.get_node_by_parent_id_and_node_id(1, 3)?.unwrap();
        last.node_name = "local edit".into();
        assert!(r.remove(&last)?);
        assert!(!r.remove_node(1, 3)?);
        assert!(r.get_nodes_by_name("na")?.is_empty());
    }
    tx.rollback();
    let mut r = DataAsTree::new("tree", &mut tx, false);
    assert_eq!(r.get_nodes_by_name("na")?.len(), 2);
    assert_eq!(r.get_children(1)?.len(), 2);
    assert!(r.remove_node(0, 1)?);
    assert!(r.get_children(0)?.is_empty());
    assert_eq!(r.get_children(1)?.len(), 2);
    Ok(())
}

#[test]
fn tree_names_are_measured_in_utf8_bytes_and_empty_is_distinct_from_null() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = DataAsTree::new("tree", &mut tx, false);
    assert!(TreeNode::new("", None).is_err());
    assert!(TreeNode::new("я".repeat(129), None).is_err());
    tree.add_node(0, TreeNode::new("a".repeat(255), Some(Vec::new()))?)?;
    tree.add_node(0, TreeNode::new("я".repeat(128), None)?)?;
    let rows = tree.get_children(0)?;
    assert_eq!(rows[0].node_name.len(), 255);
    assert_eq!(rows[1].node_name, "я".repeat(128));
    assert_eq!(tree.get_content(&rows[0])?, Some(Vec::new()));
    assert_eq!(tree.get_content(&rows[1])?, None);
    Ok(())
}

#[test]
fn tree_traversal_is_preorder_and_reports_cycles() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut r = DataAsTree::new("tree", &mut tx, false);
    r.add_nodes(
        0,
        &mut [TreeNode::new("a", None)?, TreeNode::new("b", None)?],
    )?;
    r.add_nodes(
        1,
        &mut [TreeNode::new("c", None)?, TreeNode::new("d", None)?],
    )?;
    r.add_node(3, TreeNode::new("e", None)?)?;
    let ids = r
        .read_out_all_children_nodes_from_current_recursively(0)?
        .into_iter()
        .map(|n| n.node_id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [1, 3, 5, 4, 2]);
    let mut cycle = TreeNode::new("loop", None)?;
    cycle.node_id = 1;
    cycle.parent_node_id = 5;
    r.add_node(0, cycle)?;
    assert!(
        r.read_out_all_children_nodes_from_current_recursively(0)
            .is_err()
    );
    Ok(())
}

#[test]
fn tree_skips_an_explicit_id_and_rejects_corrupt_indices() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut r = DataAsTree::new("tree", &mut tx, false);
    let mut manual = TreeNode::new("manual", None)?;
    manual.node_id = 1;
    r.add_node(0, manual)?;
    assert_eq!(r.add_node(0, TreeNode::new("auto", None)?)?.node_id, 2);
    assert_eq!(r.get_nodes_by_name("manual")?[0].node_name, "manual");
    tx.rollback();
    tx.insert_table("tree", 3u8, 0)?
        .insert("name", vec![0u8; 15])?;
    let r = DataAsTree::new("tree", &mut tx, false);
    assert!(r.get_nodes_by_name("na").is_err());
    Ok(())
}

#[test]
fn clr_tree_refreshes_absent_read_handles_on_first_write() -> Result<()> {
    use dbreeze::data_structures::Net8DataAsTree;
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut r = Net8DataAsTree::new("tree", Some(&mut tx), false)?;
    assert!(r.get_children(None)?.is_empty());
    let mut item = TreeNode::new_net8(Some("Alpha"), Some(vec![10]))?;
    r.add_node(None, Some(&mut item))?;
    assert_eq!(item.node_id, 1);
    assert_eq!(r.get_children(None)?.len(), 1);
    assert_eq!(r.get_nodes_by_name("a")?.len(), 1);
    assert_eq!(r.get_content(&item)?, Some(vec![10]));
    tx.commit()?;
    let r = Net8DataAsTree::new("tree", Some(&mut tx), false)?;
    assert_eq!(r.get_children(None)?.len(), 1);
    let read = r.get_nodes_by_name("a")?.pop().unwrap();
    assert_eq!(r.get_content(&read)?, Some(vec![10]));
    Ok(())
}

#[test]
fn clr_child_insert_updates_structure_counter_and_name() -> Result<()> {
    use dbreeze::data_structures::Net8DataAsTree;
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut r = Net8DataAsTree::new("tree", Some(&mut tx), false)?;
    let mut a = TreeNode::new("Alpha", None)?;
    let mut b = TreeNode::new("Beta", None)?;
    r.add_node(None, Some(&mut a))?;
    r.add_node(Some(&a), Some(&mut b))?;
    assert_eq!(r.get_children(Some(&a))?.len(), 1);
    assert_eq!(
        r.transaction().select::<_, i64>("tree", 1u8)?.value()?,
        Some(2)
    );
    assert_eq!(r.get_nodes_by_name("b")?[0].node_id, b.node_id);
    tx.rollback();
    assert_eq!(tx.count("tree")?, 0);
    Ok(())
}

#[test]
fn clr_tree_keeps_manual_node_and_scans_the_structure_for_children() -> Result<()> {
    use dbreeze::data_structures::Net8DataAsTree;
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = Net8DataAsTree::new("tree", Some(&mut tx), false)?;
    let mut manual = TreeNode::new("abcdefghijklmnop", None)?;
    manual.node_id = 1;
    tree.add_node(None, Some(&mut manual))?;
    tree.add_node(None, Some(&mut TreeNode::new("Beta", None)?))?;
    assert_eq!(
        tree.get_nodes_by_name("abc")?[0].node_name,
        "abcdefghijklmnop"
    );
    assert_eq!(tree.get_children(None)?.len(), 2);
    assert_eq!(
        tree.get_first_level_children_nodes_by_parent_id(0)?.len(),
        2
    );
    let parent = i64::from_be_bytes(*b"abcdefgh") ^ i64::MIN;
    assert!(
        tree.get_first_level_children_nodes_by_parent_id(parent)?
            .is_empty()
    );
    Ok(())
}

#[test]
fn clr_tree_consumes_the_source_exactly_once() -> Result<()> {
    use dbreeze::data_structures::Net8DataAsTree;
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = Net8DataAsTree::new("t", Some(&mut tx), false)?;
    let mut calls = 0;
    let mut source = vec![Some(TreeNode::new("one", None)?)];
    tree.add_nodes_enumerable(None, || {
        calls += 1;
        std::mem::take(&mut source)
    })?;
    assert_eq!(calls, 1);
    assert_eq!(tree.get_children(None)?[0].node_name, "one");
    assert_eq!(
        tree.transaction().select::<_, i64>("t", 1u8)?.value()?,
        Some(1)
    );
    Ok(())
}

#[test]
fn clr_tree_old_reference_retains_original_content_after_shorter_write() -> Result<()> {
    use dbreeze::data_structures::Net8DataAsTree;
    let e = DBreezeEngine::memory()?;
    for (name, fast, expected) in [("normal", false, [1, 2, 3]), ("fast", true, [1, 2, 3])] {
        let mut tx = e.get_transaction()?;
        let mut tree = Net8DataAsTree::new(name, Some(&mut tx), fast)?;
        let mut node = TreeNode::new("node", Some(vec![1, 2, 3]))?;
        tree.add_node(None, Some(&mut node))?;
        tx.commit()?;
        let mut tree = Net8DataAsTree::new(name, Some(&mut tx), fast)?;
        let old = tree.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
        let mut edit = old.clone();
        edit.node_content = Some(vec![4, 5]);
        tree.add_node(None, Some(&mut edit))?;
        assert_eq!(tree.get_content(&old)?, Some(expected.to_vec()));
        assert_eq!(tree.get_content(&edit)?, Some(vec![4, 5]));
    }
    Ok(())
}

#[test]
fn batch_publishes_only_valid_nodes_on_input_failure() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    for (name, fast) in [("slow", false), ("fast", true)] {
        let mut tx = e.get_transaction()?;
        let mut tree = DataAsTree::new(name, &mut tx, fast);
        assert!(tree.add_nodes(0, &mut []).is_err());
        let mut cycle = TreeNode::new("loop", None)?;
        cycle.node_id = 1;
        cycle.parent_node_id = 1;
        assert!(tree.add_node(0, cycle).is_err());
        let mut batch = [
            TreeNode::new("first", Some(vec![1]))?,
            TreeNode::new("bad", Some(vec![2]))?,
            TreeNode::new("last", None)?,
        ];
        batch[1].node_name.clear();
        assert!(tree.add_nodes(0, &mut batch).is_err());
        assert_eq!(batch.map(|n| n.node_id), [1, 0, 0]);
        assert_eq!(tree.get_children(0)?.len(), 1);
        assert!(tree.get_nodes_by_name("")?.is_empty());
        assert_eq!(tx.select::<_, i64>(name, 1u8)?.value()?, Some(1));
        assert_eq!(tx.select_table(name, 3u8, 0)?.count(), 1);
        tx.commit()?;
        drop(tx);
        let mut tx = e.get_transaction()?;
        let mut tree = DataAsTree::new(name, &mut tx, fast);
        let first = tree.get_nodes_by_name("fir")?.pop().unwrap();
        assert_eq!(tree.get_content(&first)?, Some(vec![1]));
        assert_eq!(tree.add_node(0, TreeNode::new("next", None)?)?.node_id, 2);
        tx.rollback();
        assert_eq!(tx.select::<_, i64>(name, 1u8)?.value()?, Some(1));
        assert_eq!(tx.select_table(name, 2u8, 0)?.count(), 1);
    }
    Ok(())
}

#[test]
fn stale_counter_skips_occupied_keys_and_exhaustion_keeps_the_prefix() -> Result<()> {
    use dbreeze::utils::FieldError;
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = DataAsTree::new("t", &mut tx, false);
    let mut batch = [
        TreeNode::new("eight", Some(vec![8]))?,
        TreeNode::new("nine", None)?,
        TreeNode::new("ten", None)?,
    ];
    batch[0].node_id = 8;
    tree.add_nodes(0, &mut batch)?;
    assert_eq!(batch.map(|n| n.node_id), [8, 9, 10]);
    tx.insert("t", 1u8, 7i64)?;
    tx.commit()?;
    let mut tree = DataAsTree::new("t", &mut tx, false);
    assert_eq!(tree.add_node(0, TreeNode::new("new", None)?)?.node_id, 11);
    let eight = tree.get_node_by_parent_id_and_node_id(0, 8)?.unwrap();
    assert_eq!(tree.get_content(&eight)?, Some(vec![8]));
    assert_eq!(tree.get_children(0)?.len(), 4);
    assert_eq!(
        tree.add_node(99, TreeNode::new("child", None)?)?.node_id,
        100
    );
    let mut end = [TreeNode::new("max", None)?, TreeNode::new("extra", None)?];
    end[0].node_id = i64::MAX;
    let error = tree.add_nodes(0, &mut end).unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::Overflow));
    assert_eq!(end[1].node_id, 0);
    assert!(tree.get_nodes_by_name("extra")?.is_empty());
    assert_eq!(tree.get_nodes_by_name("max")?[0].node_id, i64::MAX);
    assert_eq!(tx.select::<_, i64>("t", 1u8)?.value()?, Some(i64::MAX));
    tx.rollback();
    let mut tree = DataAsTree::new("t", &mut tx, false);
    assert!(tree.get_nodes_by_name("max")?.is_empty());
    assert_eq!(tree.add_node(0, TreeNode::new("retry", None)?)?.node_id, 11);
    Ok(())
}

#[test]
fn automatic_ids_skip_null_and_malformed_occupied_rows_without_decoding_them() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let key = |id: i64| [i64::MIN.to_be_bytes(), (id ^ i64::MIN).to_be_bytes()].concat();
    {
        let mut rows = tx.insert_table("t", 2u8, 0)?;
        rows.insert(key(1), None::<Vec<u8>>)?;
        rows.insert(key(2), vec![0u8, 1])?;
    }
    let mut tree = DataAsTree::new("t", &mut tx, false);
    assert_eq!(tree.add_node(0, TreeNode::new("safe", None)?)?.node_id, 3);
    tx.commit()?;
    let rows = tx.select_table("t", 2u8, 0)?;
    let first = rows.select_row::<_, Vec<u8>>(key(1))?;
    assert!(first.exists());
    assert_eq!(first.value()?, None);
    assert_eq!(rows.select::<Vec<u8>>(key(2))?, Some(vec![0, 1]));
    Ok(())
}

#[test]
fn batch_renames_and_content_edits_keep_the_order_of_equal_names() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = DataAsTree::new("t", &mut tx, true);
    let a = tree.add_node(0, TreeNode::new("file", None)?)?;
    let b = tree.add_node(0, TreeNode::new("FILE", None)?)?;
    let mut edit = a.clone();
    edit.node_content = Some(vec![10]);
    let mut moved = b.clone();
    moved.node_name = "other".into();
    let mut back = b.clone();
    back.node_name = "File".into();
    tree.add_nodes(0, &mut [edit, moved, back])?;
    assert!(tree.get_nodes_by_name("oth")?.is_empty());
    let rows = tree.get_nodes_by_name("file")?;
    assert_eq!(rows.iter().map(|n| n.node_id).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(tree.get_content(&rows[0])?, Some(vec![10]));
    assert_eq!(rows[1].node_name, "File");
    Ok(())
}

#[test]
fn tree_producer_observes_each_counter_and_can_insert_between_yields() -> Result<()> {
    use dbreeze::data_structures::Net8DataAsTree;
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = Net8DataAsTree::new("t", Some(&mut tx), false)?;
    let mut step = 0;
    let error = tree
        .try_add_nodes_with(None, |view| {
            step += 1;
            match step {
                1 => Ok(Some(TreeNode::new("first", None)?)),
                2 => {
                    assert_eq!(
                        view.transaction().select::<_, i64>("t", 1u8)?.value()?,
                        Some(1)
                    );
                    let mut manual = TreeNode::new("manual", None)?;
                    manual.node_id = 90;
                    view.add_node(None, Some(&mut manual))?;
                    Ok(Some(TreeNode::new("last", None)?))
                }
                3 => Err(std::io::Error::other("producer stopped")),
                _ => panic!("read past failed item"),
            }
        })
        .unwrap_err();
    assert_eq!(step, 3);
    assert_eq!(error.to_string(), "producer stopped");
    let ids = tree
        .get_children(None)?
        .into_iter()
        .map(|n| n.node_id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [1, 90, 91]);
    tx.commit()?;
    let mut tree = DataAsTree::new("t", &mut tx, false);
    assert_eq!(tree.add_node(0, TreeNode::new("next", None)?)?.node_id, 92);
    Ok(())
}
