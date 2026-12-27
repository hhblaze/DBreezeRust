use dbreeze::{
    Configuration, Result, Scan,
    liana_trie::LTrie,
    storage::{Storage, StorageLayer, TrieSettings},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn memory(width: u16) -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings {
            pointer_length: width,
        },
        Configuration::default(),
    )?)
}
fn path() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    PathBuf::from(".artifacts/test")
        .join(format!(
            "direct-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
        .join("10000001")
}
fn file(path: &Path, width: u16) -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        path,
        TrieSettings {
            pointer_length: width,
        },
        Configuration {
            folder: Some(path.parent().unwrap().into()),
            ..Default::default()
        },
    )?)
}

#[test]
fn subrange_update_keeps_offset_and_self_rename_moves_record() -> Result<()> {
    let mut t = memory(5)?;
    let mut bytes = vec![42; 1_100_000];
    let (ptr, _) = t.add(b"large", Some(&bytes), false)?;
    t.commit()?;
    let end = t.storage().length();
    let (same, offset, existed) = t.add_partially(b"large", b"1234", 42)?;
    assert!(existed && offset > 64);
    assert_eq!(ptr, same);
    t.itr_commit()?;
    assert_eq!(
        t.get_key(b"large", true, true)?
            .get_partial_value(42, 4, true)?,
        Some(vec![42; 4])
    );
    t.itr_commit_finished()?;
    assert_eq!(end, t.storage().length());
    bytes[42..46].copy_from_slice(b"1234");
    let moved = t.change_key(b"large", b"large")?.unwrap();
    assert_ne!(&moved[3..], ptr);
    assert_eq!(t.count(false), 1);
    assert_eq!(
        t.get_key(b"large", false, true)?
            .get_full_value(false)?
            .unwrap(),
        bytes
    );
    t.rollback()?;
    assert_eq!(t.get_key(b"large", false, true)?.link_to_value(), ptr);
    Ok(())
}

#[test]
fn raw_views_keep_in_place_updates_private_through_prepare() -> Result<()> {
    for w in 1..=8 {
        let mut t = memory(w)?;
        let key = &[1, 2];
        let (p, exists) = t.add(key, Some(b"0123456789"), false)?;
        assert!(!exists);
        assert_eq!(p.len(), w as usize);
        assert_eq!(t.count(true), 0);
        t.commit()?;
        let epoch = t.dt_table_fixed;
        assert_eq!(t.add(key, Some(b"abcd"), false)?, (p.clone(), true));
        let (same, offset, exists) = t.add_partially(key, b"xy", 4)?;
        assert!(exists && offset > 64);
        assert_eq!(same, p);
        for prepare in [false, true] {
            if prepare {
                t.itr_commit()?;
            }
            let stored = t.get_trie_read_node();
            assert_eq!(stored.records_count(), 1);
            assert_eq!(stored.link_to_zero_node().len(), w as usize);
            assert_eq!(
                stored.get_key(key, true)?.get_full_value(true)?.unwrap(),
                b"0123456789"
            );
            let r = t.get_key(key, false, true)?;
            assert!(!r.value_is_read_out);
            assert_eq!(r.value_start_pointer, offset as i64);
            assert_eq!(r.get_full_value(false)?.unwrap(), b"abcdxy");
            assert_eq!(r.get_partial_value(5, 100, false)?, Some(vec![b'y']));
            assert_eq!(r.get_partial_value(6, 1, false)?, Some(vec![]));
            assert_eq!(r.get_partial_value(7, 1, false)?, None);
        }
        assert!(t.add(key, None, false).is_err());
        let prepared = t.draft_root().link_to_zero_node().to_vec();
        t.itr_commit()?;
        assert_eq!(t.dt_table_fixed, epoch);
        assert_eq!(t.draft_root().link_to_zero_node(), prepared);
        assert_eq!(
            t.get_key(key, true, false)?.value.as_deref(),
            Some(&b"0123456789"[..])
        );
        t.rollback()?;
        assert_ne!(t.dt_table_fixed, epoch);
        assert_eq!(t.get_key(key, false, false)?.value.unwrap(), b"0123456789");
        t.remove_all(false)?;
        assert_eq!(t.count(false), 0);
        t.rollback()?;
        assert_eq!(t.count(false), 1);
        t.remove_all(true)?;
        assert_eq!(t.storage().length(), 64);
        assert_eq!(t.count(true), 0);
        t.commit()?;
    }
    Ok(())
}

#[test]
fn raw_ranges_and_long_prefixes_survive_reopen() -> Result<()> {
    let path = path();
    let mut t = file(&path, 5)?;
    for key in [
        vec![],
        vec![0],
        vec![0, 255],
        vec![1],
        vec![1, 0],
        vec![1, 255],
        vec![255],
        vec![255, 255],
    ] {
        t.add(&key, Some(&key), false)?;
    }
    let long = vec![7; 4096];
    t.add(&long, None, false)?;
    t.add(&long[..4095], Some(&[]), false)?;
    t.commit()?;
    drop(t);
    let mut t = file(&path, 5)?;
    let root = t.get_trie_read_node();
    assert_eq!(root.records_count(), 10);
    assert_eq!(root.iterate_forward_for_minimal(false)?.value, Some(vec![]));
    assert_eq!(root.iterate_backward_for_maximal(true)?.key, [255, 255]);
    let keys = |scan| {
        root.iterate(scan)
            .map(|r| r.map(|row| row.key))
            .collect::<Result<Vec<_>>>()
    };
    assert_eq!(
        keys(Scan::default().backward().prefix(&[255u8][..])?)?,
        [vec![255, 255], vec![255]]
    );
    assert_eq!(
        keys(Scan::default().closest_prefix(&[1u8, 7][..])?.skip(1))?,
        [vec![1, 0], vec![1, 255]]
    );
    assert_eq!(
        keys(
            Scan::default()
                .start(&[0u8][..], false)?
                .stop(&[1u8][..], true)?
        )?,
        [vec![0, 255], vec![1]]
    );
    assert_eq!(
        keys(
            Scan::default()
                .backward()
                .start(&[1u8][..], true)?
                .leading(1)
                .skip(1)
        )?[..2],
        [vec![1, 0], vec![0, 255]]
    );
    assert!(keys(Scan::default().start(3u8, true)?.stop(2u8, true)?)?.is_empty());
    assert_eq!(root.get_key(&long, false)?.value, None);
    assert!(root.get_key(&long, true)?.exists());
    assert!(!root.get_key(&[4], false)?.exists());
    assert_eq!(t.remove(&long, true)?, (true, None));
    assert_eq!(t.remove(&long, true)?, (false, None));
    assert_eq!(t.change_key(&long, &[])?, None);
    t.remove_all(false)?;
    t.commit()?;
    drop(t);
    let t = file(&path, 5)?;
    assert_eq!(t.count(true), 0);
    assert!(!t.iterate_forward_for_minimal(true, false)?.exists());
    Ok(())
}

#[test]
fn dynamic_blocks_reuse_move_null_and_rollback() -> Result<()> {
    let mut t = memory(5)?;
    let a = t.insert_data_block(None, Some(b"abcd"))?;
    let z = t.insert_data_block(None, None)?;
    let e = t.insert_data_block(None, Some(b""))?;
    assert_eq!(t.select_data_block(&z, false)?, None);
    assert_eq!(t.select_data_block(&e, false)?, Some(vec![]));
    t.commit()?;
    let b = t.insert_data_block(Some(a), Some(b"xy"))?;
    assert_eq!(a[..12], b[..12]);
    let c = t.insert_data_block(Some(b), None)?;
    assert_eq!(t.select_data_block(&c, false)?, None);
    assert_eq!(t.select_data_block(&b, false)?.unwrap(), b"xy");
    let d = t.insert_data_block(Some(c), Some(b"12345"))?;
    assert_ne!(d[..8], c[..8]);
    t.itr_commit()?;
    assert_eq!(t.select_data_block(&d, false)?.unwrap(), b"12345");
    assert_eq!(t.select_data_block(&a, true)?.unwrap(), b"abcd");
    t.rollback()?;
    assert_eq!(t.select_data_block(&a, false)?.unwrap(), b"abcd");
    let mut bad = a;
    bad[15] = 5;
    assert!(t.select_data_block(&bad, true).is_err());
    Ok(())
}

#[test]
fn overflow_and_invalid_pointers_never_publish_the_draft() -> Result<()> {
    let path = path();
    let mut t = file(&path, 1)?;
    t.add(&[1], Some(&[1]), false)?;
    t.commit()?;
    assert!(t.add(&vec![0; 65536], None, false).is_err());
    assert!(t.add_partially(&[0], &[1], u32::MAX).is_err());
    t.add(&[2], Some(&[2; 190]), false)?;
    assert!(t.commit().is_err());
    t.rollback()?;
    drop(t);
    assert_eq!(file(&path, 1)?.count(false), 1);
    assert!(file(&path, 2).is_err());
    let bytes = fs::read(&path)?;
    let pos = bytes[2] as usize;
    for (offset, byte) in [
        (2, 1),
        (pos + 1, 0),
        (pos + 4, 0),
        (pos + 5, 0),
        (pos + 5, 255),
        (64, 3),
        (10, 9),
    ] {
        let mut bad = bytes.clone();
        bad[offset] = byte;
        fs::write(&path, &bad)?;
        assert!(file(&path, 1).is_err(), "offset {offset}");
        assert_eq!(fs::read(&path)?, bad);
    }
    fs::write(&path, &bytes[..pos + 3])?;
    assert!(file(&path, 1).is_err());
    Ok(())
}

#[test]
fn prepared_drop_restores_in_place_data_and_published_root() -> Result<()> {
    let path = path();
    let mut t = file(&path, 8)?;
    t.add(b"a", Some(b"abcd"), false)?;
    t.commit()?;
    t.add(b"a", Some(b"1234"), false)?;
    t.add(b"b", Some(b"extra"), false)?;
    t.itr_commit()?;
    drop(t);
    let t = file(&path, 8)?;
    assert_eq!(t.count(true), 1);
    assert_eq!(
        t.get_key(b"a", true, true)?.get_full_value(true)?.unwrap(),
        b"abcd"
    );
    Ok(())
}

#[test]
fn staged_and_prepared_links_belong_to_the_draft_until_publication() -> Result<()> {
    for width in 1..=8 {
        let mut tree = memory(width)?;
        let zero = vec![0; width as usize];
        tree.add(&[1, 2], Some(&[1]), false)?;
        tree.add(&[1, 3], Some(&[2]), false)?;
        tree.save_gm_nodes_starting_from(1)?;
        assert_eq!(tree.draft_root().link_to_zero_node(), zero);
        tree.save_gm_nodes_starting_from(0)?;
        let staged = tree.draft_root().link_to_zero_node().to_vec();
        assert_ne!(staged, zero);
        assert_eq!(tree.get_trie_read_node().link_to_zero_node(), zero);
        tree.save_gm_nodes_starting_from(-1)?;
        assert_eq!(tree.draft_root().link_to_zero_node(), staged);
        tree.itr_commit()?;
        assert_eq!(tree.draft_root().link_to_zero_node(), staged);
        assert_eq!(tree.get_trie_read_node().link_to_zero_node(), zero);
        tree.rollback()?;
        assert_eq!(tree.draft_root().link_to_zero_node(), zero);
        tree.add(&[1], Some(&[7]), false)?;
        tree.itr_commit()?;
        let prepared = tree.draft_root().link_to_zero_node().to_vec();
        assert_ne!(prepared, zero);
        assert_eq!(tree.get_trie_read_node().link_to_zero_node(), zero);
        tree.itr_commit_finished()?;
        assert_eq!(tree.get_trie_read_node().link_to_zero_node(), prepared);
        tree.add(&[2], Some(&[8]), false)?;
        tree.save_gm_nodes_starting_from(0)?;
        assert_ne!(tree.draft_root().link_to_zero_node(), prepared);
        tree.remove(&[2], false)?;
        assert_eq!(tree.draft_root().link_to_zero_node(), prepared);
        tree.rollback()?;
    }
    Ok(())
}

#[test]
fn lazy_terminal_reads_update_metadata_without_loading_the_row() -> Result<()> {
    for key in [&[][..], &[1]] {
        for value in [None, Some(&[][..]), Some(&[7, 8, 9][..])] {
            let mut tree = memory(5)?;
            tree.add(key, value, false)?;
            tree.add(&[1, 2], Some(&[4]), false)?;
            tree.commit()?;
            for lazy in [true, false] {
                let mut row = tree.get_key(key, false, lazy)?;
                assert!(row.exists() && !row.value_is_read_out);
                assert_eq!((row.value_start_pointer, row.value_full_length), (-1, 0));
                assert_eq!(row.read_partial_value(20, 0, false)?, value.map(|_| vec![]));
                assert_eq!(row.value_start_pointer, -1);
                assert_eq!(row.value_full_length, value.map_or(0, |v| v.len() as u32));
                assert_eq!(row.read_full_value(false)?.as_deref(), value);
                assert_eq!(
                    row.value_start_pointer > 0,
                    value.is_some_and(|v| !v.is_empty())
                );
                assert!(!row.value_is_read_out && row.value.is_none());
                let mut missing = tree.get_key(&[9], true, lazy)?;
                assert_eq!(missing.read_full_value(true)?, None);
                assert_eq!(
                    (missing.value_start_pointer, missing.value_full_length),
                    (-1, 0)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn direct_net8_validation_preserves_the_draft_and_table_version() -> Result<()> {
    use dbreeze::{
        exceptions::{DBreezeErrorCode as Code, DBreezeException},
        utils::FieldError,
    };
    let mut t = memory(5)?;
    t.add_net8(Some(b"base"), Some(b"saved"), false)?;
    t.commit()?;
    let version = t.dt_table_fixed;
    t.add_net8(Some(b"prior"), None, false)?;
    let long = vec![5; 65536];
    for err in [
        t.add_partially_net8(None, None, u32::MAX).unwrap_err(),
        t.add_net8(None, Some(b"bad"), false).unwrap_err(),
        t.change_key_net8(None, Some(&long)).unwrap_err(),
        t.change_key_net8(Some(b"base"), None).unwrap_err(),
    ] {
        assert_eq!(DBreezeException::from_io(&err).unwrap().code, Code::NullKey);
    }
    let err = t
        .add_partially_net8(Some(b"base"), None, u32::MAX)
        .unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::ArgumentOutOfRange)
    );
    let err = t.add_partially_net8(Some(b"base"), None, 0).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        Code::NullPartialValue
    );
    for err in [
        t.add_net8(Some(&long), None, false).unwrap_err(),
        t.add_partially_net8(Some(&long), None, 0).unwrap_err(),
        t.remove_net8(Some(&long), true).unwrap_err(),
        t.change_key_net8(Some(b"base"), Some(&long)).unwrap_err(),
    ] {
        assert_eq!(
            DBreezeException::from_io(&err).unwrap().code,
            Code::KeyTooLong
        );
    }
    assert_eq!(t.remove_net8(None, true)?, (false, None));
    assert_eq!(t.change_key_net8(Some(b"missing"), Some(&long))?, None);
    assert_eq!(t.change_key_net8(Some(&long), Some(b"base"))?, None);
    assert_eq!(version, t.dt_table_fixed);
    assert_eq!(t.count(false), 2);
    assert!(t.get_key(b"base", false, true)?.exists());
    t.rollback()?;
    assert_eq!(t.count(false), 1);
    Ok(())
}

#[test]
fn direct_net8_reads_distinguish_terminal_links_and_null_searches() -> Result<()> {
    for w in 1..=8 {
        let mut t = memory(w)?;
        let p = t.add_net8(Some(&[1]), Some(&[42]), false)?.0;
        assert_eq!(p.len(), w as usize);
        t.add_net8(Some(&[1, 2]), Some(&[2]), false)?;
        t.commit()?;
        let root = t.get_trie_read_node();
        let missing = root.get_key_core(None, false)?;
        assert!(!missing.exists() && missing.key_bytes().is_none());
        let mut r = root.get_key_core(Some(&[1]), false)?;
        assert_eq!(r.link_to_value(), p);
        assert!(!r.value_is_read_out);
        assert_eq!(r.value_start_pointer, -1);
        assert_eq!(r.read_full_value(true)?, Some(vec![42]));
        assert_eq!(root.get_key_net8(Some(&[1]), false)?.value, Some(vec![42]));
        assert_eq!(
            root.get_key_core(Some(&[1, 2]), false)?.value,
            Some(vec![2])
        );
    }
    Ok(())
}

#[test]
fn empty_terminal_at_end_of_file_keeps_an_empty_key_in_both_scan_modes() -> Result<()> {
    let path = path();
    let mut t = file(&path, 5)?;
    t.add(&[], Some(&[1]), false)?;
    t.add(&[1], Some(&[10]), false)?;
    t.commit()?;
    let end = t.storage().length();
    let root = t.get_trie_read_node().link_to_zero_node().to_vec();
    for rollback in [true, false] {
        t.add(&[], None, false)?;
        t.itr_commit()?;
        assert_eq!(t.get_key(&[], true, false)?.value, Some(vec![1]));
        if rollback {
            t.rollback()?;
            assert_eq!(t.get_key(&[], true, false)?.value, Some(vec![1]));
        } else {
            t.itr_commit_finished()?;
        }
    }
    // Rollback restores the root and leaves the first appended header in place.
    assert_eq!(t.storage().length(), end + 2 * 11);
    assert_eq!(t.get_trie_read_node().link_to_zero_node(), root);
    drop(t);
    let t = file(&path, 5)?;
    let lazy = t.iterate(Scan::default().committed()).next().unwrap()?;
    assert!(lazy.exists());
    assert_eq!(lazy.key_bytes(), Some(&[][..]));
    assert_eq!(lazy.get_full_value(true)?, None);
    assert_eq!(t.get_key(&[], true, true)?.key_bytes(), Some(&[][..]));
    assert_eq!(
        t.iterate(Scan::default().committed().eager())
            .next()
            .unwrap()?
            .key_bytes(),
        Some(&[][..])
    );
    Ok(())
}

#[test]
fn reusing_generation_nodes_does_not_expose_a_pending_key_after_recovery() -> Result<()> {
    for w in 1..=8 {
        let path = path();
        let mut t = file(&path, w)?;
        for k in 1..4 {
            t.add(&[k], Some(&[k]), false)?;
        }
        t.commit()?;
        let link = t.get_trie_read_node().link_to_zero_node().to_vec();
        let end = t.storage().length();
        t.add(&[4], Some(&[4]), false)?;
        t.itr_commit()?;
        assert_eq!(link, t.draft_root().link_to_zero_node());
        assert_eq!(end, t.storage().length());
        drop(t);
        let t = file(&path, w)?;
        assert_eq!(t.count(true), 3);
        assert!(!t.get_key(&[4], true, true)?.exists());
        for k in 1..4 {
            assert_eq!(t.get_key(&[k], true, false)?.value, Some(vec![k]));
        }
    }
    Ok(())
}

#[test]
fn standalone_blocks_commit_a_real_empty_root_and_preserve_the_old_bytes() -> Result<()> {
    for w in 1..=8 {
        let path = path();
        let mut t = file(&path, w)?;
        assert!(
            t.insert_data_block_net8(Some(&[1, 2]), Some(b"abcdef"))
                .is_err()
        );
        let addr = t.insert_data_block_net8(None, Some(b"abcdef"))?;
        t.itr_commit()?;
        assert_eq!(t.storage().table_read(true, 0, 64)?, [0; 64]);
        assert_eq!(
            t.select_data_block_net8(Some(&addr), true)?,
            Some(Vec::new())
        );
        t.itr_commit_finished()?;
        drop(t);
        let mut t = file(&path, w)?;
        let root = t.storage().table_read(true, 0, 64)?;
        assert_eq!(&root[..2], &[1, 1]);
        let at = w as usize + 10;
        assert_eq!(&root[at..at + 18], b"dbreeze.tiesky.com");
        assert_eq!(t.count(true), 0);
        assert!(t.select_data_block_net8(None, true)?.is_none());
        assert!(t.select_data_block_net8(Some(&addr[..15]), true)?.is_none());
        let empty = t.insert_data_block_net8(Some(&addr), Some(b""))?;
        assert_eq!(empty[..12], addr[..12]);
        assert_eq!(empty[12..], [0; 4]);
        assert_eq!(t.select_data_block_net8(Some(&empty), false)?, Some(vec![]));
        assert_eq!(t.select_data_block(&addr, false)?, Some(b"abcdef".to_vec()));
        t.rollback()?;
        let short = t.insert_data_block_net8(Some(&addr), Some(b"xy"))?;
        assert_eq!(
            t.select_data_block_net8(Some(&short), true)?,
            Some(b"ab".to_vec())
        );
        assert_eq!(
            t.select_data_block_net8(Some(&addr), false)?,
            Some(b"xycdef".to_vec())
        );
        t.itr_commit()?;
        t.rollback()?;
        assert_eq!(t.select_data_block(&addr, true)?, Some(b"abcdef".to_vec()));
    }
    Ok(())
}

#[test]
fn block_addresses_are_checked_at_full_width_before_any_io() -> Result<()> {
    use dbreeze::utils::FieldError;
    for w in 1..=8 {
        let mut t = memory(w)?;
        let addr = t.insert_data_block_net8(None, Some(b"abcdef"))?;
        t.commit()?;
        let mut wide = addr;
        if w < 8 {
            wide[7 - w as usize] = 1;
        } else {
            wide[..8].copy_from_slice(&i64::MAX.to_be_bytes());
        }
        let mut root = addr;
        root[..8].copy_from_slice(&63u64.to_be_bytes());
        let mut zero = addr;
        zero[..8].fill(0);
        let mut over = addr;
        over[15] = 7;
        let mut invalid_null = addr;
        invalid_null[12] = 128;
        let mut too_large = addr;
        too_large[8] = 128;
        for bad in [wide, root, zero, over, invalid_null, too_large] {
            for error in [
                t.select_data_block(&bad, true).unwrap_err(),
                t.select_data_block_net8(Some(&bad), true).unwrap_err(),
                t.insert_data_block(Some(bad), Some(b"xx")).unwrap_err(),
                t.insert_data_block_net8(Some(&bad), None).unwrap_err(),
                t.insert_data_block_net8(Some(&bad), Some(&[])).unwrap_err(),
            ] {
                assert_eq!(FieldError::from_io(&error), Some(FieldError::Argument));
            }
        }
        assert_eq!(t.select_data_block(&addr, false)?, Some(b"abcdef".to_vec()));
        let no_data = t.insert_data_block_net8(Some(&addr), None)?;
        assert_eq!(no_data[..12], addr[..12]);
        let empty = t.insert_data_block_net8(Some(&no_data), Some(&[]))?;
        assert_eq!(empty[..12], addr[..12]);
        assert_eq!(t.select_data_block_net8(Some(&empty), false)?, Some(vec![]));
        let short = t.insert_data_block_net8(Some(&empty), Some(b"xy"))?;
        assert_eq!(short[..12], addr[..12]);
        assert_eq!(t.select_data_block(&addr, false)?, Some(b"xycdef".to_vec()));
        t.rollback()?;
    }
    Ok(())
}

#[test]
fn raw_root_rejects_bad_rename_keys_before_removing_the_source() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    let mut t = memory(5)?;
    t.add(b"a", Some(b"saved"), false)?;
    t.commit()?;
    let version = t.dt_table_fixed;
    {
        let mut r = t.edit_root();
        assert_eq!(r.add_key(None, Some(b"ignored"), false)?, (None, false));
        assert_eq!(r.add_key_partially(None, None, 0)?, (None, -1, false));
        r.add_key(Some(b"draft"), None, false)?;
        let long = vec![7; 65536];
        let e = r.change_key(Some(b"a"), Some(&long)).unwrap_err();
        assert_eq!(
            DBreezeException::from_io(&e).unwrap().code,
            Code::KeyTooLong
        );
        assert!(r.get_key(Some(b"draft"), true)?.exists());
        assert!(r.change_key(Some(b"a"), None).is_err());
        assert!(r.change_key(None, Some(b"a")).is_err());
        assert!(r.get_key(Some(b"a"), true)?.exists());
        assert_eq!(r.records_count(), 2);
        r.rollback()?;
        assert_eq!(r.get_key(Some(b"a"), false)?.value, Some(b"saved".to_vec()));
        assert!(!r.get_key(Some(b"draft"), true)?.exists());
        r.remove_all(true)?;
        let e = r.get_key(Some(b"a"), true).err().unwrap();
        assert_eq!(
            DBreezeException::from_io(&e).unwrap().code,
            Code::StaleTableLinks
        );
    }
    assert_eq!(version, t.dt_table_fixed);
    assert_eq!(t.edit_root().records_count(), 0);
    Ok(())
}

#[test]
fn direct_root_staging_abort_and_commit_survive_reopen() -> Result<()> {
    for width in 1..=8 {
        let path = path();
        let mut t = file(&path, width)?;
        let version = t.dt_table_fixed;
        {
            let mut r = t.edit_root();
            let a = Some(&b"ac"[..]);
            let b = Some(&b"ad"[..]);
            r.add_key(a, Some(b"one"), false)?;
            r.add_key_partially(b, Some(b"hi"), 1)?;
            r.save_gm_nodes_starting_from(1)?;
            assert_eq!(r.link_to_zero_node(), r.empty_pointer());
            r.save_gm_nodes_starting_from(0)?;
            assert_ne!(r.link_to_zero_node(), r.empty_pointer());
            r.commit()?;
            assert!(r.change_key(a, Some(b"moved"))?.is_some());
            r.transactional_commit()?;
            r.transactional_rollback()?;
            assert!(r.get_key(a, true)?.exists());
            assert_eq!(r.remove_key(b, true)?, (true, Some(vec![0, b'h', b'i'])));
            r.commit()?;
            assert_eq!(r.tree().dt_table_fixed, version);
        }
        drop(t);
        let t = file(&path, width)?;
        assert_eq!(t.count(true), 1);
        assert_eq!(t.get_key(b"ac", true, false)?.value, Some(b"one".to_vec()));
    }
    Ok(())
}

#[test]
fn same_length_overwrites_preserve_nodes_and_nullable_flags() -> Result<()> {
    let path = path();
    let mut t = file(&path, 5)?;
    for i in 0..1024_u32 {
        t.add(&i.to_be_bytes(), Some(b"orig"), false)?;
    }
    t.add(&[], None, false)?;
    t.add(b"e", Some(&[]), false)?;
    t.commit()?;
    let end = t.storage().length();
    let link = t.get_trie_read_node().link_to_zero_node().to_vec();
    for rollback in [true, false] {
        let p = t.get_key(&[0; 4], true, true)?.link_to_value();
        assert_eq!(t.add(&[0; 4], Some(b"test"), true)?, (p.clone(), true));
        assert_eq!(
            t.get_key(&[0; 4], false, false)?.value,
            Some(b"orig".to_vec())
        );
        // Cross two random-write buffer flushes and then replace one
        // earlier subrange. The committed view must survive both flushes.
        for i in 0..1024_u32 {
            assert!(t.add(&i.to_be_bytes(), Some(b"next"), false)?.1);
        }
        t.add_partially(&[0; 4], b"ab", 1)?;
        assert_eq!(t.add(&[0; 4], Some(b"last"), false)?, (p, true));
        assert!(t.add(&[], None, false)?.1);
        assert!(t.add(b"e", Some(&[]), false)?.1);
        t.itr_commit()?;
        for (i, draft) in [(0_u32, b"last"), (501, b"next"), (1023, b"next")] {
            assert_eq!(
                t.get_key(&i.to_be_bytes(), true, false)?.value,
                Some(b"orig".to_vec())
            );
            assert_eq!(
                t.get_key(&i.to_be_bytes(), false, false)?.value,
                Some(draft.to_vec())
            );
        }
        if rollback {
            t.rollback()?
        } else {
            t.itr_commit_finished()?
        }
        assert_eq!(t.storage().length(), end);
        assert_eq!(t.get_trie_read_node().link_to_zero_node(), link);
    }
    drop(t);
    let mut t = file(&path, 5)?;
    assert_eq!(t.count(true), 1026);
    assert_eq!(
        t.get_key(&[0; 4], true, false)?.value,
        Some(b"last".to_vec())
    );
    assert_eq!(t.get_key(&[], true, false)?.value, None);
    assert_eq!(t.get_key(b"e", true, false)?.value, Some(vec![]));
    t.add(&[], Some(&[]), false)?;
    t.add(b"e", None, false)?;
    t.commit()?;
    assert_eq!(t.get_key(&[], true, false)?.value, Some(vec![]));
    assert_eq!(t.get_key(b"e", true, false)?.value, None);
    Ok(())
}

#[test]
fn replacements_patch_only_leaf_and_terminal_links_across_prepare_and_reopen() -> Result<()> {
    let keys: &[&[u8]] = &[b"", b"a", b"ab", b"ab1", b"ab2", b"b"];
    for width in 2..=8 {
        let path = path();
        let mut t = file(&path, width)?;
        for &k in keys {
            t.add(k, Some(b"x"), false)?;
        }
        t.commit()?;
        drop(t);
        for state in 0..3 {
            let mut t = file(&path, width)?;
            let end = t.storage().length();
            let link = t.get_trie_read_node().link_to_zero_node().to_vec();
            for &k in keys {
                let (p, u) = t.add(k, Some(b"longer"), false)?;
                assert!(u);
                assert_ne!(t.get_key(k, true, true)?.link_to_value(), p);
                assert_eq!(t.get_key(k, false, true)?.link_to_value(), p);
                t.add_partially(k, b"+", 1)?;
            }
            t.itr_commit()?;
            assert_eq!(t.draft_root().link_to_zero_node(), link);
            for (committed, expected) in [(true, &b"x"[..]), (false, b"l+nger")] {
                let root = if committed {
                    t.get_trie_read_node()
                } else {
                    t.draft_root()
                };
                let rows = root
                    .iterate(Scan::default().eager())
                    .collect::<Result<Vec<_>>>()?;
                assert_eq!(rows.len(), keys.len());
                for (i, row) in rows.iter().enumerate() {
                    assert_eq!(row.key, keys[i]);
                    assert_eq!(row.value.as_deref(), Some(expected));
                }
                for row in [
                    root.iterate_forward_for_minimal(false)?,
                    root.iterate_backward_for_maximal(false)?,
                ] {
                    assert_eq!(row.value.as_deref(), Some(expected));
                }
            }
            match state {
                0 => t.rollback()?,
                1 => drop(t),
                _ => {
                    t.itr_commit_finished()?;
                    let appended: u64 = keys.iter().map(|k| 11 + 6 + k.len() as u64).sum();
                    assert_eq!(t.storage().length(), end + appended);
                }
            }
        }
        let t = file(&path, width)?;
        for &k in keys {
            assert_eq!(t.get_key(k, true, false)?.value, Some(b"l+nger".to_vec()));
        }
    }
    Ok(())
}

#[test]
fn pending_replacements_survive_a_structural_edit_and_cross_the_batch_limit() -> Result<()> {
    let path = path();
    let mut t = file(&path, 5)?;
    for i in 0..300_u32 {
        t.add(&i.to_be_bytes(), None, false)?;
    }
    t.commit()?;
    for n in [1, 256, 257, 300] {
        for i in 0..n as u32 {
            let key = i.to_be_bytes();
            t.add(&key, Some(&key), false)?;
            t.add(&key, Some(&[i as u8; 7]), false)?;
        }
        t.itr_commit()?;
        for i in 0..n as u32 {
            let key = i.to_be_bytes();
            assert_eq!(t.get_key(&key, true, false)?.value, None);
            assert_eq!(t.get_key(&key, false, false)?.value, Some(vec![i as u8; 7]));
        }
        t.rollback()?;
    }
    t.add(&[0; 4], Some(b"move"), false)?;
    t.add(&1u32.to_be_bytes(), Some(b"keep"), false)?;
    t.add(&2u32.to_be_bytes(), Some(b"remove"), false)?;
    t.change_key(&[0; 4], b"new")?;
    assert_eq!(
        t.remove(&2u32.to_be_bytes(), true)?,
        (true, Some(b"remove".to_vec()))
    );
    t.add(b"added", Some(b"more"), false)?;
    t.save_gm_nodes_starting_from(0)?;
    t.commit()?;
    drop(t);
    let t = file(&path, 5)?;
    assert_eq!(t.count(true), 300);
    assert_eq!(
        t.get_key(b"new", true, false)?.value,
        Some(b"move".to_vec())
    );
    assert_eq!(
        t.get_key(&1u32.to_be_bytes(), true, false)?.value,
        Some(b"keep".to_vec())
    );
    assert!(!t.get_key(&2u32.to_be_bytes(), true, false)?.exists());
    Ok(())
}

#[test]
fn enlarged_nested_parent_uses_replacement_metadata_before_commit() -> Result<()> {
    let path = path();
    let mut t = file(&path, 5)?;
    t.insert_table(b"key", 0)?.insert(1_i32, "first")?;
    t.commit()?;
    t.insert_table(b"key", 1)?.insert(2_i32, "second")?;
    assert!(!t.get_table(b"key", 1, true)?.exists());
    assert_eq!(t.get_table(b"key", 1, false)?.count(), 1);
    t.insert_table(b"key", 1)?.insert(3_i32, "third")?;
    t.commit()?;
    drop(t);
    let t = file(&path, 5)?;
    assert_eq!(t.get_table(b"key", 0, true)?.count(), 1);
    assert_eq!(t.get_table(b"key", 1, true)?.count(), 2);
    Ok(())
}

#[test]
fn detached_rows_keep_committed_root_fields_and_expire_on_recreation() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    let mut t = memory(5)?;
    t.add(b"a", Some(b"first"), false)?;
    t.commit()?;
    let old = t.dt_table_fixed;
    let mut loaded = t.get_key(b"a", true, false)?.into_net8().detach();
    let mut lazy = t.get_key(b"a", true, true)?.into_net8().detach();
    let draft = t.get_key(b"a", false, true)?.into_net8().detach();
    let mut other = memory(5)?;
    other.dt_table_fixed = old;
    assert!(lazy.exists(&other).is_err());
    t.add(b"a", Some(b"later"), false)?;
    t.itr_commit()?;
    assert_eq!(
        lazy.read_partial_value(&t, 1, 3, true)?.as_deref(),
        Some(&b"irs"[..])
    );
    assert_eq!(
        lazy.read_full_value(&t, false)?.as_deref(),
        Some(&b"later"[..])
    );
    t.itr_commit_finished()?;
    assert_eq!(
        lazy.read_full_value(&t, true)?.as_deref(),
        Some(&b"later"[..])
    );
    t.remove_all(false)?;
    t.commit()?;
    assert_eq!(lazy.root(&t)?.records_count, 1);
    assert_eq!(draft.root(&t)?.records_count, 0);
    t.remove_all(true)?;
    t.dt_table_fixed = old;
    t.add(b"b", Some(b"fresh"), false)?;
    t.commit()?;
    assert!(lazy.exists(&t).is_err());
    assert!(loaded.root(&t).is_err());
    assert!(loaded.link_to_value(&t).is_err());
    let error = lazy.read_full_value(&t, true).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&error).unwrap().code,
        DBreezeErrorCode::StaleTableLinks
    );
    assert_eq!(
        loaded.read_full_value(&t, false)?.as_deref(),
        Some(&b"first"[..])
    );
    assert_eq!(
        loaded.read_partial_value(&t, 2, 2, true)?.as_deref(),
        Some(&b"rs"[..])
    );
    loaded.value_is_read_out = false;
    assert!(loaded.read_full_value(&t, false).is_err());
    Ok(())
}

#[test]
fn detached_links_refresh_on_storage_publication_even_if_version_is_unchanged() -> Result<()> {
    let mut tree = memory(5)?;
    tree.add(b"a", Some(b"first"), false)?;
    tree.add(b"b", Some(b"two"), false)?;
    tree.commit()?;
    let mut row = tree.get_key(b"a", true, true)?.into_net8().detach();
    row.set_link_to_value(Some(tree.get_key(b"b", true, true)?.link_to_value()))?;
    assert_eq!(
        row.read_full_value(&tree, true)?.as_deref(),
        Some(&b"two"[..])
    );
    let version = tree.dt_table_fixed;
    let mut editor = tree.edit_root();
    editor.add_key(Some(b"b"), Some(b"new"), false)?;
    editor.commit()?;
    assert_eq!(tree.dt_table_fixed, version);
    assert_eq!(
        row.read_full_value(&tree, true)?.as_deref(),
        Some(&b"new"[..])
    );
    assert_eq!(row.value_full_length, 3);
    Ok(())
}

#[test]
fn net8_root_fields_are_independent_of_physical_root() -> Result<()> {
    use dbreeze::liana_trie::Net8LTrieRootNode;
    let mut tree = memory(3)?;
    tree.add(b"a", Some(b"item"), false)?;
    let mut view = Net8LTrieRootNode::new(Some(&tree))?;
    assert_eq!(view.records_count, 0);
    assert_eq!(tree.draft_root().into_net8().records_count, 1);
    view.records_count = u64::MAX;
    view.link_to_zero_node = None;
    view.empty_pointer = Some(vec![9, 8, 7]);
    let row = view.new_row()?;
    assert!(!row.exists());
    assert_eq!(row.link_to_value(), Some(&[0, 0, 0][..]));
    assert_eq!(view.empty_pointer.as_deref(), Some(&[9, 8, 7][..]));
    assert_eq!(row.root_with_fields(&view)?.count(), u64::MAX);
    view.tree = None;
    assert!(row.root_with_fields(&view).is_err());
    view.tree = Some(&tree);
    view.empty_pointer = None;
    assert!(view.new_row()?.link_to_value().is_none());
    assert_eq!(tree.get_trie_read_node().link_to_zero_node(), [0, 0, 0]);
    tree.commit()?;
    assert_eq!(tree.count(true), 1);
    Ok(())
}

#[test]
fn logical_clear_keeps_an_empty_physical_node_through_prepare_and_reopen() -> Result<()> {
    for w in 1..=8 {
        for staged in [false, true] {
            let path = path();
            let mut t = file(&path, w)?;
            t.add(b"a", Some(b"x"), false)?;
            t.commit()?;
            t.remove_all(false)?;
            if staged {
                t.save_gm_nodes_starting_from(0)?;
            }
            t.itr_commit()?;
            assert_eq!(t.count(true), 1);
            assert!(t.draft_root().link_to_zero_node().iter().any(|b| *b != 0));
            t.rollback()?;
            assert!(t.get_key(b"a", true, true)?.exists());
            t.remove_all(false)?;
            if staged {
                t.save_gm_nodes_starting_from(0)?;
            }
            t.commit()?;
            drop(t);
            let mut t = file(&path, w)?;
            assert_eq!(t.count(true), 0);
            assert!(!t.get_key(b"a", true, true)?.exists());
            assert!(
                t.get_trie_read_node()
                    .link_to_zero_node()
                    .iter()
                    .any(|b| *b != 0)
            );
            t.add(b"b", Some(b"y"), false)?;
            t.commit()?;
            assert!(t.get_key(b"b", true, true)?.exists());
        }
    }
    Ok(())
}
#[test]
fn interface_arguments_use_the_supplied_tree_and_count_field() -> Result<()> {
    use dbreeze::{liana_trie::TrieRootNode, utils::FieldError};
    struct Other;
    impl TrieRootNode for Other {}
    let mut t = memory(5)?;
    t.add(b"a", Some(b"saved"), false)?;
    t.commit()?;
    t.add(b"b", Some(b"draft"), false)?;
    let owner = memory(5)?;
    let saved = t.get_trie_read_node();
    assert_eq!(owner.count_root_net8(Some(&saved))?, 1);
    assert_eq!(owner.count_root_net8(None)?, 0);
    assert_eq!(t.count_root_net8(None)?, 2);
    assert!(
        owner
            .resolve_root_net8(Some(&saved))?
            .get_key(b"a", true)?
            .exists()
    );
    assert!(
        !owner
            .resolve_root_net8(Some(&saved))?
            .get_key(b"b", true)?
            .exists()
    );
    let mut edited = saved.into_net8();
    edited.records_count = u64::MAX;
    assert_eq!(owner.count_root_net8(Some(&edited))?, u64::MAX);
    assert_eq!(owner.resolve_root_net8(Some(&edited))?.records_count(), 1);
    edited.tree = None;
    assert_eq!(owner.count_root_net8(Some(&edited))?, u64::MAX);
    assert_eq!(
        FieldError::from_io(&owner.resolve_root_net8(Some(&edited)).err().unwrap()),
        Some(FieldError::NullReference)
    );
    let err = owner.count_root_net8(Some(&Other)).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::InvalidCast));
    let editor = t.edit_root();
    assert_eq!(owner.count_root_net8(Some(&editor))?, 2);
    Ok(())
}
