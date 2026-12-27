use dbreeze::{
    Configuration, DBreezeEngine, ResourceSettings, Result,
    backup::{Backup, BackupRestorationProcess, BackupRestorer},
    liana_trie::{LTrie, LTrieRow, Net8LTrieRow},
    objects::{ObjectIndex, ObjectInsertResult, ObjectWrite},
    storage::{StorageLayer, TrieSettings},
    utils::{BytesProcessing, FieldError},
};
use std::fmt::Write;

fn bit(b: bool) -> u8 {
    u8::from(b)
}
fn hex(bytes: Option<Vec<u8>>) -> String {
    bytes
        .as_deref()
        .map_or_else(|| "null".to_owned(), BytesProcessing::to_hex)
}
fn dir() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    std::path::PathBuf::from(".artifacts/test").join(format!(
        "access-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn trie(width: u16) -> Result<LTrie> {
    LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings {
            pointer_length: width,
        },
        Configuration::default(),
    )?)
}

#[test]
fn property_reads_writes_and_notifications_match_dll() -> Result<()> {
    let dir = dir();
    let archives = dir.join("ibp");
    let replay = dir.join("replay");
    let mut report = String::new();
    let backup = Backup::new(&archives)?;
    let config = Configuration {
        backup: Some(backup.clone()),
        ..Default::default()
    };
    config
        .backup
        .as_ref()
        .unwrap()
        .set_incremental_backup_file_interval_min(20)?;
    writeln!(
        report,
        "configuration {} {} {}",
        config.storage() as u8,
        bit(backup.incremental_backup_file_interval_min()? == 20),
        bit(backup.backup_folder_name()? == archives)
    )
    .unwrap();
    backup.dispose()?;
    let restore = BackupRestorer::new(&archives, &replay);
    let status = BackupRestorationProcess {
        readiness_in_procent: 137,
        finished: true,
    };
    writeln!(
        report,
        "restore {} {} {} {}",
        bit(restore.backup_folder == archives),
        bit(restore.data_base_folder == replay),
        status.readiness_in_procent,
        bit(status.finished)
    )
    .unwrap();
    let (mut removed, mut live) = (0, 0);
    {
        let mut events = restore.on_restore();
        let token = events.subscribe(|_| removed += 1);
        events.subscribe(|_| live += 1);
        assert!(events.unsubscribe(&token));
        assert!(!events.unsubscribe(&token));
        events.start_restoration()?;
    }
    writeln!(report, "events {removed} {live}").unwrap();
    let order = std::cell::RefCell::new(Vec::new());
    {
        let mut events = restore.on_restore();
        let left = |_| order.borrow_mut().push(1);
        let first = events.subscribe(left);
        events.subscribe(|_| order.borrow_mut().push(2));
        let last = events.subscribe(left);
        events.start_restoration()?;
        assert!(events.unsubscribe(&last));
        events.start_restoration()?;
        assert!(events.unsubscribe(&first));
        assert!(!events.unsubscribe(&first));
        events.start_restoration()?;
    }
    writeln!(
        report,
        "order {}",
        order
            .into_inner()
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    )
    .unwrap();
    {
        let db = DBreezeEngine::memory()?;
        let mut t = db.get_transaction()?;
        t.insert("rows", 1, 2)?;
        let mut row = t.select::<_, i32>("rows", 1)?;
        row.table_name = Some("alias".into());
        writeln!(
            report,
            "row {} {} {}",
            row.table_name.as_deref().unwrap(),
            row.key,
            row.value()?.unwrap()
        )
        .unwrap();
    }
    for i in -1..32 {
        let s = if i < 0 {
            ResourceSettings::default()
        } else {
            ResourceSettings {
                hold_in_memory: i & 1 != 0,
                hold_on_disk: i & 2 != 0,
                fast_updates: i & 4 != 0,
                insert_with_verification: i & 8 != 0,
                sorting_ascending: i & 16 != 0,
            }
        };
        writeln!(
            report,
            "options {i} {}{}{}{}{}",
            bit(s.hold_in_memory),
            bit(s.hold_on_disk),
            bit(s.fast_updates),
            bit(s.insert_with_verification),
            bit(s.sorting_ascending)
        )
        .unwrap();
    }
    let mut item = ObjectWrite::new(
        "x",
        vec![
            ObjectIndex::new(1, 1)?.primary(),
            ObjectIndex::new(2, "alice")?.unique(),
        ],
    );
    item.new_entity = true;
    item.include_old_entity_into_result = true;
    let [a, b] = &item.indexes[..] else {
        unreachable!()
    };
    writeln!(
        report,
        "indexes {}{}{}{} {}{}",
        bit(a.primary_index),
        bit(a.append_primary),
        bit(b.primary_index),
        bit(b.append_primary),
        bit(item.new_entity),
        bit(item.include_old_entity_into_result)
    )
    .unwrap();
    let result = ObjectInsertResult {
        old_entity: Some("prev"),
        old_entity_was_found: true,
        entity_was_inserted: false,
        ptr_to_object: Some([0; 16]),
    };
    writeln!(
        report,
        "result {} {} {} {}",
        result.old_entity.unwrap(),
        bit(result.old_entity_was_found),
        bit(result.entity_was_inserted),
        result.ptr_to_object.unwrap().len()
    )
    .unwrap();
    for width in 1..=8 {
        let mut tree = trie(width)?;
        let (a, _) = tree.add(&[1], Some(&[10, 11, 12]), false)?;
        let (b, _) = tree.add(&[2], Some(&[20, 21, 22, 23]), false)?;
        tree.commit()?;
        let saved = tree.dt_table_fixed;
        tree.dt_table_fixed = i64::MIN;
        let changed = tree.dt_table_fixed;
        tree.dt_table_fixed = saved;
        writeln!(
            report,
            "trie {width} {changed} {}",
            bit(tree.dt_table_fixed == saved)
        )
        .unwrap();
        let root = tree.get_trie_read_node();
        for cache in [false, true] {
            let c = bit(cache);
            let mut row = LTrieRow::from_link(&root, a.as_slice());
            writeln!(
                report,
                "first {c} {} {} {} {}",
                bit(row.exists()),
                bit(row.link_to_value() == a),
                hex(row.read_full_value(cache)?),
                row.value_full_length
            )
            .unwrap();
            row.set_link_to_value(b.as_slice());
            writeln!(
                report,
                "again {c} {} {} {} {}",
                bit(row.exists()),
                bit(row.link_to_value() == b),
                hex(row.read_full_value(cache)?),
                row.value_full_length
            )
            .unwrap();
            row.set_link_to_value(vec![0; width as usize]);
            writeln!(
                report,
                "zero {c} {} {}",
                bit(row.exists()),
                hex(row.read_full_value(cache)?)
            )
            .unwrap();
            let mut fresh = LTrieRow::from_link(&root, b.as_slice());
            writeln!(
                report,
                "other {c} {} {}",
                hex(fresh.read_partial_value(1, 2, cache)?),
                hex(fresh.read_full_value(cache)?)
            )
            .unwrap();
            for lazy in [false, true] {
                let mut row = tree.get_key(&[1], cache, lazy)?;
                row.set_link_to_value(b.as_slice());
                writeln!(
                    report,
                    "edited {c} {} {} {} {}",
                    bit(lazy),
                    bit(row.exists()),
                    hex(row.read_full_value(cache)?),
                    BytesProcessing::to_hex(&row.key)
                )
                .unwrap();
            }
        }
        for n in 0..=9 {
            let mut link = vec![0u8; n];
            if let Some(last) = link.last_mut() {
                *last = 1;
            }
            let mut row = LTrieRow::from_link(&root, link);
            writeln!(
                report,
                "size {n} {} {}",
                bit(row.exists()),
                row.link_to_value().len()
            )
            .unwrap();
            if n > 0 {
                assert!(row.read_full_value(true).is_err());
            }
        }
    }
    assert_eq!(report, include_str!("accessors.txt").replace("\r\n", "\n"));
    Ok(())
}

#[test]
fn restore_event_order_reuse_and_subscription_identity() -> Result<()> {
    let folder = dir();
    let restore = BackupRestorer::new(folder.join("src"), folder.join("dst"));
    let calls = std::cell::RefCell::new(Vec::new());
    let mut group = restore.on_restore();
    let mut other = restore.on_restore();
    let first = group.subscribe(|p| calls.borrow_mut().push((1, p.finished)));
    group.subscribe(|p| calls.borrow_mut().push((2, p.finished)));
    let last = other.subscribe(|p| calls.borrow_mut().push((3, p.finished)));
    assert!(!group.unsubscribe(&last));
    assert!(!other.unsubscribe(&first));
    group.start_restoration()?;
    assert!(group.unsubscribe(&first));
    group.start_restoration()?;
    other.start_restoration()?;
    assert_eq!(
        *calls.borrow(),
        [(1, true), (2, true), (2, true), (3, true)]
    );
    Ok(())
}

#[test]
fn assigned_links_defer_reads_and_preserve_typed_pointers() -> Result<()> {
    let mut tree = trie(5)?;
    let (link, _) = tree.add(b"x", Some(b"ok"), false)?;
    let (absent, _) = tree.add(b"y", None, false)?;
    let (empty, _) = tree.add(b"z", Some(&[]), false)?;
    tree.commit()?;
    let root = tree.get_trie_read_node();
    let mut row = LTrieRow::from_link(&root, link.as_slice());
    assert_eq!(row.value_start_pointer, -1);
    row.key = b"x".to_vec();
    let row = row.typed::<String, String>()?;
    let ptr = row.link_to_value().unwrap();
    assert_eq!(ptr[3..], link);
    assert_eq!(row.value()?.as_deref(), Some("ok"));
    assert_eq!(
        LTrieRow::from_link(&root, absent).read_full_value(true)?,
        None
    );
    assert_eq!(
        LTrieRow::from_link(&root, empty).read_full_value(true)?,
        Some(Vec::new())
    );
    let mut overflow = LTrieRow::from_link(&root, vec![255u8; 8]);
    assert!(!overflow.exists());
    assert_eq!(overflow.read_full_value(true)?, None);
    Ok(())
}

#[test]
fn raw_committed_header_refreshes_even_without_a_payload_read() -> Result<()> {
    for width in 1..=8 {
        let mut tree = trie(width)?;
        for (key, value) in [(1, None), (2, Some(&[][..])), (3, Some(&[1, 2, 3][..]))] {
            tree.add(&[key], value, false)?;
        }
        tree.commit()?;
        let root = tree.get_trie_read_node();
        for key in 1..=3 {
            let original = root.get_key(&[key], true)?;
            let link = original.link_to_value();
            for committed in [false, true] {
                let mut row = LTrieRow::from_link(&root, link.as_slice());
                let expected = if key == 1 { None } else { Some(vec![]) };
                assert_eq!(row.read_partial_value(u32::MAX, 0, committed)?, expected);
                assert_eq!(
                    row.value_start_pointer,
                    if committed {
                        original.value_start_pointer
                    } else {
                        -1
                    }
                );
                assert_eq!(row.value_full_length, original.value_full_length);
                assert!(!row.value_is_read_out);
                assert_eq!(
                    row.read_full_value(committed)?,
                    original.get_full_value(true)?
                );
            }
        }
    }
    Ok(())
}

#[test]
fn clr_link_uses_a_positive_int64_with_arbitrary_zero_padding() -> Result<()> {
    let tree = trie(5)?;
    let root = tree.get_trie_read_node();
    let mut row = Net8LTrieRow::new(&root);
    assert!(row.key.is_none());
    assert_eq!(row.link_to_value(), Some(&[0; 5][..]));
    row.set_link_to_value(Some(vec![42]))?;
    row.link_to_value_mut().unwrap()[0] = 0;
    assert!(!row.exists());
    row.set_link_to_value(None)?;
    assert!(!row.exists() && row.link_to_value().is_none());
    assert_eq!(row.read_full_value(false)?, None);
    assert_eq!(row.read_full_value(true)?, None);
    for link in [
        vec![],
        vec![0; 65536],
        vec![1, 0, 0, 0, 0, 0, 0, 0, 1],
        (1u64 << 63).to_be_bytes().to_vec(),
    ] {
        assert!(!LTrieRow::from_link(&root, link.as_slice()).exists());
        row.set_link_to_value(Some(link))?;
        assert!(!row.exists());
        assert_eq!(row.read_full_value(true)?, None);
    }
    row.set_link_to_value(Some(i64::MAX.to_be_bytes().to_vec()))?;
    assert!(row.exists());
    let mut link = vec![0; 65538];
    link[65537] = 1;
    row.set_link_to_value(Some(link))?;
    assert!(row.exists());
    row.value = Some(vec![8, 9]);
    row.value_is_read_out = true;
    assert_eq!(row.read_partial_value(1, 99, true)?, Some(vec![9]));
    Ok(())
}

#[test]
fn edited_links_refresh_typed_and_detached_rows_without_changing_the_key() -> Result<()> {
    use dbreeze::liana_trie::Net8DirectRow;
    for width in 1..=8 {
        let mut tree = trie(width)?;
        let (a, _) = tree.add(&[1], Some(b"aaa"), false)?;
        let (b, _) = tree.add(&[2], Some(b"next"), false)?;
        tree.commit()?;
        for committed in [false, true] {
            for lazy in [false, true] {
                let raw = tree.get_key(&[1], committed, lazy)?.into_net8();
                let mut row = Net8DirectRow::<u8, Vec<u8>>::from_raw(Some(raw), committed)?;
                assert_eq!(row.value_bytes()?, Some(b"aaa".as_slice()));
                let raw = row.raw_mut().unwrap();
                raw.link_to_value_mut().unwrap().copy_from_slice(&a);
                assert_eq!(row.value_bytes()?, Some(b"aaa".as_slice()));
                assert!(row.raw().unwrap().value_is_read_out);
                row.raw_mut()
                    .unwrap()
                    .link_to_value_mut()
                    .unwrap()
                    .copy_from_slice(&b);
                assert_eq!(row.value_bytes()?, Some(b"next".as_slice()));
                assert_eq!(row.get_value_part(1, 2)?, Some(b"ex".to_vec()));
                assert_eq!(row.key(), &1);
                row.raw_mut().unwrap().link_to_value_mut().unwrap().fill(0);
                assert!(!row.raw().unwrap().exists());
                assert!(row.exists());
                assert_eq!(row.value_bytes()?, None);
                let mut raw = row.into_raw().unwrap();
                raw.link_to_value_mut().unwrap().copy_from_slice(&a);
                let mut saved = raw.detach();
                assert_eq!(
                    saved.read_full_value(&tree, committed)?,
                    Some(b"aaa".to_vec())
                );
                saved.set_link_to_value(Some(b.clone()))?;
                assert_eq!(
                    saved.read_full_value(&tree, committed)?,
                    Some(b"next".to_vec())
                );
                saved.set_link_to_value(None)?;
                assert!(!saved.exists(&tree)?);
                assert_eq!(saved.read_full_value(&tree, committed)?, None);
            }
            for size in [9, 65538] {
                let mut padded = vec![0; size];
                padded[size - b.len()..].copy_from_slice(&b);
                let root = tree.get_trie_read_node();
                let mut row = LTrieRow::from_link(&root, padded);
                assert_eq!(
                    row.read_partial_value(1, 2, committed)?,
                    Some(b"ex".to_vec())
                );
                let mut raw = row.into_net8();
                assert_eq!(raw.read_full_value(committed)?, Some(b"next".to_vec()));
                raw.set_link_to_value(Some(raw.link_to_value().unwrap().to_vec()))?;
                assert_eq!(raw.value_start_pointer, -1);
                assert_eq!(raw.read_full_value(committed)?, Some(b"next".to_vec()));
            }
        }
    }
    Ok(())
}

#[test]
fn clr_draft_address_and_committed_epoch_follow_manual_changes() -> Result<()> {
    let mut tree = trie(5)?;
    let (a, _) = tree.add(&[1], Some(&[10, 11, 12]), false)?;
    let (b, _) = tree.add(&[2], Some(&[20, 21, 22]), false)?;
    tree.commit()?;
    let mut r = tree.get_key(&[1], false, true)?.into_net8();
    r.set_link_to_value(Some(b))?;
    assert_eq!(r.read_full_value(false)?, Some(vec![20, 21, 22]));
    assert_eq!(r.read_full_value(true)?, Some(vec![20, 21, 22]));
    r.set_link_to_value(Some(a))?;
    assert_eq!((r.value_start_pointer, r.value_full_length), (-1, 0));
    assert_eq!(r.read_full_value(true)?, Some(vec![10, 11, 12]));
    r.value_start_pointer += 1;
    r.value_full_length = 2;
    assert_eq!(r.read_partial_value(0, 7, true)?, Some(vec![11, 12]));
    r.value_start_pointer = -1;
    assert_eq!(r.read_full_value(true)?, Some(vec![10, 11, 12]));
    r.value_start_pointer = i64::MAX;
    let err = r.read_partial_value(1, 1, true).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Overflow));
    r.value_start_pointer = 64;
    r.value_full_length = u32::MAX;
    let err = r.read_full_value(true).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Overflow));
    Ok(())
}
