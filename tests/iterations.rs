use dbreeze::{
    Configuration, Result,
    liana_trie::{
        LTrie, LTrieRootNode, OpenTable, Transactable,
        iterations::{Backward, Forward, Iteration},
    },
    storage::{StorageLayer, TrieSettings},
};

fn table() -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)
}

#[test]
fn branch_depth_matches_the_materialized_tree() -> Result<()> {
    let mut trie = table()?;
    let mut key = vec![7; 2048];
    key.push(1);
    trie.add(&key, Some(&[1]), false)?;
    key[2048] = 2;
    trie.add(&key, Some(&[2]), false)?;
    trie.add(&[9, 8, 7], None, false)?;
    for pass in 0..3 {
        if pass == 1 {
            trie.itr_commit()?;
        }
        if pass == 2 {
            trie.itr_commit_finished()?;
        }
        let root = LTrieRootNode::new(&trie);
        let mut f = Forward::new(&root, true);
        let b = Backward::new(&root, false);
        for (k, depth, n) in [
            (&key[..], 2048, 1),
            (&key[..2048], 2047, 2),
            (&[9, 8, 6], 0, 1),
            (&[10], -1, 0),
        ] {
            assert_eq!(
                f.closest_prefix(k, false)?
                    .collect::<Result<Vec<_>>>()?
                    .len(),
                n
            );
            assert_eq!(f.prefix_deep, depth);
            assert_eq!(
                b.closest_prefix(k, false)?
                    .collect::<Result<Vec<_>>>()?
                    .len(),
                n
            );
            assert_eq!(
                f.closest_prefix(k, true)?
                    .collect::<Result<Vec<_>>>()?
                    .len(),
                if pass == 2 { n } else { 0 }
            );
            assert_eq!(f.prefix_deep, if pass == 2 { depth } else { -1 });
        }
    }
    Ok(())
}
#[test]
fn scan_flags_and_snapshot_selection() -> Result<()> {
    let mut t = table()?;
    t.add(&[0], Some(&[4]), false)?;
    t.add(&[0, 255], Some(&[5]), false)?;
    t.commit()?;
    t.add(&[0], Some(&[6]), false)?;
    t.add(&[1], Some(&[7]), false)?;
    let root = t.get_trie_read_node();
    let mut f = Forward::new(&root, true);
    let b = Backward::new(&root, false);
    let first = f.iterate(true).next().unwrap()?;
    assert!(!first.value_is_read_out);
    assert_eq!(first.get_full_value(true)?, Some(vec![4]));
    f.return_key_value_pair = true;
    let r = f.iterate(false).next().unwrap()?;
    assert!(r.value_is_read_out);
    assert_eq!(r.value, Some(vec![6]));
    assert_eq!(b.for_maximal(true)?.key, [0, 255]);
    assert_eq!(b.for_maximal(false)?.key, [1]);
    assert!(b.skip(u64::MAX, false).next().is_none());
    assert!(f.from_to(&[1], &[0], true, true, false)?.next().is_none());
    assert!(b.starts_with(&[], true)?.next().is_none());
    Ok(())
}
#[test]
fn finished_session_aborts_unfinished_participants() -> Result<()> {
    let mut t = table()?;
    assert_eq!(t.modification_session_id(), 0);
    t.modification_thread_id(42);
    t.modification_thread_id(42);
    assert_eq!(t.modification_session_id(), 1);
    t.add(&[1], Some(&[1]), false)?;
    t.single_commit()?;
    t.modification_thread_id(2);
    t.add(&[2], None, false)?;
    let p: &mut dyn Transactable = &mut t;
    p.itr_commit()?;
    p.transaction_is_finished(99)?;
    assert_eq!(t.modification_session_id(), 3);
    assert_eq!(t.count(false), 1);
    assert_eq!(t.count(true), 1);
    t.modification_thread_id(2);
    assert_eq!(t.modification_session_id(), 4);
    Ok(())
}
#[test]
fn table_usage_is_checked_and_atomic() -> Result<()> {
    let open = OpenTable::new(table()?);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..2000 {
                    open.add().unwrap();
                    assert!(!open.remove(1).unwrap());
                }
            });
        }
    });
    assert!(open.remove(2).is_err());
    assert!(open.remove(u64::MAX).is_err());
    assert_eq!(open.usage_count(), 1);
    assert!(open.remove(1)?);
    assert!(open.remove(0)?);
    open.add()?;
    assert_eq!(open.usage_count(), 1);
    open.dispose();
    Ok(())
}

#[test]
fn raw_iteration_distinguishes_an_empty_key_from_a_missing_extreme() -> Result<()> {
    let mut tree = table()?;
    let missing = tree.iterate_forward_for_minimal(true, true)?;
    assert_eq!(missing.key_bytes(), None);
    assert_eq!(missing.into_net8().key, None);
    assert_eq!(tree.get_key(&[], true, true)?.key_bytes(), Some(&[][..]));
    tree.add(&[], Some(&[1, 2]), false)?;
    tree.add(&[1], None, false)?;
    tree.commit()?;
    let root = tree.get_trie_read_node();
    let mut first = root.iterate_forward_for_minimal(true)?;
    assert_eq!(first.key_bytes(), Some(&[][..]));
    assert_eq!(
        (first.value_start_pointer, first.value_full_length),
        (-1, 0)
    );
    assert_eq!(first.read_partial_value(0, 0, true)?, Some(vec![]));
    assert!(first.value_start_pointer >= 64);
    assert_eq!(first.value_full_length, 2);
    assert_eq!(first.into_net8().key, Some(vec![]));
    let mut last = tree.iterate_backward_for_maximal(false, true)?;
    assert_eq!((last.value_start_pointer, last.value_full_length), (-1, 0));
    assert_eq!(last.read_full_value(false)?, None);
    assert_eq!((last.value_start_pointer, last.value_full_length), (-1, 0));
    Ok(())
}

#[test]
fn null_iteration_bounds_preserve_call_and_first_step_errors() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut tree = table()?;
    tree.add(&[4, 5], Some(&[1]), false)?;
    tree.commit()?;
    let root = tree.get_trie_read_node();
    let mut f = Forward::new(&root, true);
    f.prefix_deep = 17;
    let err = f
        .iterate_net8(Iteration::ClosestPrefix(None), true)
        .err()
        .unwrap();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    assert_eq!(f.prefix_deep, 17);
    for (q, error) in [
        (Iteration::StartsWith(None), FieldError::NullReference),
        (Iteration::SkipFrom(None, 0), FieldError::NullReference),
        (Iteration::StartFrom(None, false), FieldError::NullReference),
    ] {
        let mut rows = f.iterate_net8(q, true)?;
        let err = rows.next().unwrap().err().unwrap();
        assert_eq!(FieldError::from_io(&err), Some(error));
        assert!(rows.next().is_none());
    }
    let bound = |key| Iteration::FromTo {
        start: Some(key),
        stop: None,
        include_start: true,
        include_stop: true,
    };
    for (backward, absent) in [(true, &[3][..]), (false, &[5][..])] {
        assert!(
            root.iterate_net8(bound(absent), backward, true)?
                .next()
                .is_none()
        );
        let err = tree
            .iterate_net8(bound(&[4]), backward, true, true)?
            .next()
            .unwrap()
            .err()
            .unwrap();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    }
    let result = f
        .iterate_net8(Iteration::ClosestPrefix(Some(&[4, 9])), true)?
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(f.prefix_deep, 0);
    assert_eq!(result[0].key, [4, 5]);
    Ok(())
}
