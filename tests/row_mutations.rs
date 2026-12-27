use dbreeze::{DBreezeEngine, Result, utils::FieldError};

#[test]
fn same_key_gets_fresh_address_and_null_is_explicit() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode as Code, DBreezeException};
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let old = tx.insert("t", "a", "alpha")?.pointer;
    let child = tx
        .insert_table("t", "n", 0)?
        .insert_or_skip("a", "alpha", false)?
        .pointer;
    tx.commit()?;
    assert_ne!(tx.change_key("t", "a", "a")?.unwrap(), old);
    {
        let mut t = tx.insert_table("t", "n", 0)?;
        assert_ne!(t.change_key("a", "a")?.unwrap(), child);
        t.insert("b", "beta!")?;
        let e = t.change_key(Some("b"), None).unwrap_err();
        assert_eq!(DBreezeException::from_io(&e).unwrap().code, Code::NullKey);
        assert_eq!(t.select::<String>("b")?.as_deref(), Some("beta!"));
        let target = t.select_row::<_, String>("b")?.link_to_value();
        assert_eq!(t.change_key("a", "b")?, target);
        assert_eq!(t.select::<String>("b")?.as_deref(), Some("alpha"));
        assert!(t.change_key_net8(Some("b"), None).is_err());
        assert!(t.change_key_net8(None, Some("b")).is_err());
        assert_eq!(t.count(), 1);
    }
    tx.rollback();
    assert_eq!(tx.select::<_, String>("t", "a")?.link_to_value(), Some(old));
    let mut t = tx.insert_table("t", "n", 0)?;
    assert_eq!(t.select_row::<_, String>("a")?.link_to_value(), Some(child));
    assert!(t.change_key_net8(Some("a"), None).is_err());
    drop(t);
    tx.commit()?;
    assert_eq!(tx.select_table("t", "n", 0)?.try_count()?, 1);
    Ok(())
}

#[test]
fn explicit_close_releases_only_the_last_handle_of_that_slot() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut left = tx.insert_table("t", 0, 0)?;
    let ptr = left.insert_or_skip(1, 111, false)?.pointer;
    let first = left.into_handle();
    let mut right = tx.insert_table("t", 0, 1)?;
    let sibling = right.insert_or_skip(1, 222, false)?.pointer;
    right.close_table();
    tx.commit()?;
    for slot in [0, 1] {
        let mut t = tx.insert_table("t", 0, slot)?;
        t.technical_set_table_overwrite_is_not_allowed();
        t.close_table();
    }
    tx.rollback();
    assert_ne!(
        tx.insert_table("t", 0, 0)?
            .insert_or_skip(1, 333, false)?
            .pointer,
        ptr
    );
    assert_eq!(
        tx.insert_table("t", 0, 1)?
            .insert_or_skip(1, 444, false)?
            .pointer,
        sibling
    );
    tx.rollback();
    first.close_table();
    assert_eq!(
        tx.insert_table("t", 0, 0)?
            .insert_or_skip(1, 333, false)?
            .pointer,
        ptr
    );
    tx.commit()?;
    Ok(())
}

#[test]
fn detached_handle_follows_renames_and_cannot_clear_a_replacement() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut child = tx.insert_table("t", 1, 0)?;
    let original = child.insert_or_skip(1, 111, false)?.pointer;
    child.technical_set_table_overwrite_is_not_allowed();
    let held = child.into_handle();
    tx.commit()?;
    tx.change_key("t", 1, 2)?;
    tx.commit()?;
    assert_ne!(
        tx.insert_table("t", 2, 0)?
            .insert_or_skip(1, 222, false)?
            .pointer,
        original
    );
    tx.rollback();
    drop(held);
    assert_eq!(
        tx.insert_table("t", 2, 0)?
            .insert_or_skip(1, 222, false)?
            .pointer,
        original
    );
    let stale = tx.insert_table("t", 2, 0)?.into_handle();
    tx.remove_key("t", 2)?;
    let mut new = tx.insert_table("t", 2, 0)?;
    let next = new.insert_or_skip(1, 333, false)?.pointer;
    new.technical_set_table_overwrite_is_not_allowed();
    let live = new.into_handle();
    tx.commit()?;
    drop(stale);
    assert_ne!(
        tx.insert_table("t", 2, 0)?
            .insert_or_skip(1, 444, false)?
            .pointer,
        next
    );
    tx.rollback();
    drop(live);
    assert_eq!(
        tx.insert_table("t", 2, 0)?
            .insert_or_skip(1, 444, false)?
            .pointer,
        next
    );
    Ok(())
}

#[test]
fn min_max_and_eager_nested_direct_retain_the_selected_value() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("t", 1, 11)?;
        tx.insert("t", 9, 99)?;
        tx.insert_table("t", 5, 0)?.insert(1, 11)?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let lo = tx.min::<i32, i32>("t")?.unwrap();
    let hi = tx.max::<i32, i32>("t")?.unwrap();
    let mut t = tx.select_table("t", 5, 0)?;
    t.values_lazy_loading_is_on = false;
    let point = t.select_row::<_, i32>(1)?;
    let direct = t.select_direct::<i32, i32>(point.link_to_value().unwrap())?;
    assert!(point.is_value_loaded());
    let historical = t
        .select_direct_replay_net8::<i32, i32>(
            point.link_to_value().as_ref().map(|p| p.as_slice()),
        )?
        .unwrap()
        .row;
    assert!(direct.is_value_loaded());
    assert!(!historical.is_value_loaded());
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut w = db.get_transaction()?;
            w.insert("t", 1, 12)?;
            w.insert("t", 9, 98)?;
            w.insert_table("t", 5, 0)?.insert(1, 12)?;
            w.commit()
        })
        .join()
        .unwrap()
    })?;
    assert_eq!(lo.value()?, Some(11));
    assert_eq!(hi.value()?, Some(99));
    assert_eq!(point.value()?, Some(11));
    assert_eq!(direct.value()?, Some(11));
    assert_eq!(historical.value()?, Some(12));
    Ok(())
}

#[test]
fn clr_links_keep_reported_bytes_separate_from_the_effective_address() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let link = tx.insert("t", "key", 123_i32)?.pointer;
    let child = tx
        .insert_table("t", "owner", 1)?
        .insert_or_skip("key", 456_i32, false)?
        .pointer;
    tx.commit()?;
    for (nested, addr, expected) in [(false, link, 123), (true, child, 456)] {
        let mut folded = vec![1];
        folded.extend_from_slice(&(u64::from_be_bytes(addr) - 1).to_be_bytes());
        let trimmed = &addr[addr.iter().position(|&b| b != 0).unwrap()..];
        let padded = [&[0; 15][..], trimmed].concat();
        for input in [trimmed, addr.as_slice(), &padded, &folded] {
            let hit = if nested {
                tx.select_table("t", "owner", 1)?
                    .select_direct_replay_net8::<String, i32>(Some(input))?
            } else {
                tx.select_direct_replay_net8::<String, i32>("t", Some(input))?
            }
            .unwrap();
            assert_eq!(hit.row.key, "key");
            assert_eq!(hit.row.value()?, Some(expected));
            assert_eq!(hit.row.link_to_value(), Some(addr));
            assert_eq!(
                hit.link_to_value.as_ref(),
                if input == folded { input } else { &addr }
            );
        }
    }
    assert!(
        tx.select_direct_replay_net8::<String, i32>("t", None)?
            .is_none()
    );
    assert!(
        tx.select_direct_replay_net8::<String, i32>("missing", Some(&link))?
            .is_none()
    );
    assert!(
        tx.select_table("t", "owner", 2)?
            .select_direct_replay_net8::<String, i32>(Some(&child))?
            .is_none()
    );
    let e = tx
        .select_direct_replay_net8::<String, i32>("t", Some(&[0; 8]))
        .err()
        .unwrap();
    assert_eq!(
        FieldError::from_io(&e),
        Some(FieldError::ArgumentOutOfRange)
    );
    let e = tx
        .select_direct_replay_net8::<String, i32>("t", Some(&[255; 8]))
        .err()
        .unwrap();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::Overflow));
    Ok(())
}
#[test]
fn clr_end_of_table_distinguishes_key_only_and_full_reads() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert_table("t", 0, 0)?.insert(1, 111)?;
    for pass in 0..2 {
        if pass == 1 {
            tx.commit()?;
        }
        let child = tx.select_table("t", 0, 0)?;
        for offset in [1u64 << 28, i64::MAX as u64, 1 << 63, u64::MAX] {
            let bytes = offset.to_be_bytes();
            let top = tx
                .select_direct_replay_net8::<i32, i32>("t", Some(&bytes))
                .err()
                .unwrap();
            let sub = child
                .select_direct_replay_net8::<i32, i32>(Some(&bytes))
                .err()
                .unwrap();
            if offset > i64::MAX as u64 {
                assert_eq!(FieldError::from_io(&top), Some(FieldError::Overflow));
                assert_eq!(FieldError::from_io(&sub), Some(FieldError::Overflow));
            } else {
                assert_eq!(
                    FieldError::from_io(&top),
                    Some(FieldError::InvalidOperation)
                );
                assert_eq!(FieldError::from_io(&sub), Some(FieldError::IndexOutOfRange));
            }
        }
        assert!(
            child
                .select_direct_replay_net8::<i32, i32>(Some(&[]))?
                .is_none()
        );
    }
    Ok(())
}

#[test]
fn memory_zero_pointer_checks_the_size_of_the_first_level() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for (name, count, distinct) in [
        ("wide", 33, true),
        ("narrow", 32, true),
        ("prefix", 250, false),
    ] {
        let mut tx = db.get_transaction()?;
        for i in 1..=count {
            tx.insert(name, vec![if distinct { i } else { 255 }, i], 2i32)?;
        }
        let read = |tx: &dbreeze::Transaction<'_>| {
            tx.select_direct_replay_net8::<Vec<u8>, i32>(name, Some(&[0]))
                .map(|hit| hit.is_none())
        };
        assert!(read(&tx)?);
        tx.commit()?;
        if distinct && count == 33 {
            assert!(read(&tx)?);
        } else {
            assert_eq!(
                FieldError::from_io(&read(&tx).unwrap_err()),
                Some(FieldError::ArgumentOutOfRange)
            );
        }
    }
    Ok(())
}

fn block_pointer(block: dbreeze::BlockAddress) -> dbreeze::Pointer {
    block[..8].try_into().unwrap()
}

#[test]
fn clr_record_probes_ignore_capacity_but_native_reads_validate_it() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let raw = [1u8, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0x55, 0xab, 0xcd];
    let ptr = block_pointer(tx.insert_data_block("t", &raw[..])?);
    assert!(tx.select_direct::<Vec<u8>, Vec<u8>>("t", ptr).is_err());
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&ptr))?
        .unwrap()
        .row;
    assert_eq!(row.key_net8()?, Some(vec![0x55]));
    assert_eq!(row.value_bytes()?, Some([0xab, 0xcd].as_slice()));
    assert_eq!(row.get_value_part(1, 8)?, Some(vec![0xcd]));
    Ok(())
}

#[test]
fn clr_short_records_are_checked_before_allocating_the_declared_length() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for (record, error) in [
        (&[0u8, 0, 0, 0][..], FieldError::InvalidOperation),
        (&[2, 0, 0, 0, 0, 0, 0], FieldError::InvalidOperation),
        (&[0, 0, 1, 0x7f, 0xff, 0xff, 0xff], FieldError::Overflow),
        (&[0, 0xff, 0xff, 0, 0, 0, 0], FieldError::ArgumentOutOfRange),
        (
            &[0, 0, 1, 0, 0, 0, 2, 0xaa, 0xbb],
            FieldError::ArgumentOutOfRange,
        ),
    ] {
        let ptr = block_pointer(tx.insert_data_block("t", record)?);
        let e = tx
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&ptr))
            .err()
            .unwrap();
        assert_eq!(FieldError::from_io(&e), Some(error));
    }
    Ok(())
}

#[test]
fn nested_direct_separates_the_key_probe_from_late_value_errors() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let ptr;
    {
        let mut t = tx.insert_table("t", 0, 0)?;
        let raw = [2u8, 0, 1, 0, 0, 0, 2, 0, 0, 0, 2, 0x55, 0xab, 0xcd];
        ptr = block_pointer(t.insert_data_block(None, &raw[..])?);
        let row = t
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&ptr))?
            .unwrap()
            .row;
        assert!(row.exists());
        assert_eq!(row.key_net8()?, None);
        assert_eq!(row.value_bytes()?, None);
        let p = block_pointer(t.insert_data_block(None, &[0u8, 0, 2][..])?);
        let short = t
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&p))?
            .unwrap()
            .row;
        assert_eq!(short.key_net8()?, None);
        assert_eq!(
            FieldError::from_io(&short.value().unwrap_err()),
            Some(FieldError::IndexOutOfRange)
        );
    }
    tx.commit()?;
    let t = tx.select_table("t", 0, 0)?;
    let row = t
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&ptr))?
        .unwrap()
        .row;
    assert_eq!(row.key_net8()?, Some(vec![0x55]));
    assert!(!row.is_value_loaded());
    for _ in 0..2 {
        assert_eq!(
            FieldError::from_io(&row.value().unwrap_err()),
            Some(FieldError::InvalidOperation)
        );
    }
    Ok(())
}

#[test]
fn short_payload_changes_only_for_the_committed_short_key_read() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", 1, 2)?;
    tx.commit()?;
    for key_len in [104u8, 105] {
        let mut bytes = vec![0, 0, key_len, 0, 0, 0, 2];
        bytes.extend(std::iter::repeat_n(0xaa, key_len as usize));
        bytes.push(0xfa);
        let ptr = block_pointer(tx.insert_data_block("t", bytes)?);
        let read = |tx: &dbreeze::Transaction<'_>| {
            tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&ptr))?
                .unwrap()
                .row
                .value()
        };
        assert_eq!(
            FieldError::from_io(&read(&tx).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
        tx.commit()?;
        assert_eq!(
            FieldError::from_io(&read(&tx).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
        drop(tx);
        tx = db.get_transaction()?;
        if key_len == 104 {
            assert_eq!(read(&tx)?, Some(vec![0xfa]));
        } else {
            assert_eq!(
                FieldError::from_io(&read(&tx).unwrap_err()),
                Some(FieldError::ArgumentOutOfRange)
            );
        }
        assert!(tx.select_direct::<Vec<u8>, Vec<u8>>("t", ptr).is_err());
    }
    Ok(())
}

#[test]
fn direct_short_read_uses_the_literal_write_reservation_until_release() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("held", 1, 7)?;
    tx.commit()?;
    let ptr = block_pointer(tx.insert_data_block("held", [0u8, 0, 1, 0, 0, 1, 0, 0xef, 0xac])?);
    tx.commit()?;
    drop(tx);
    let read = |tx: &dbreeze::Transaction<'_>| {
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("held", Some(&ptr))?
            .unwrap()
            .row
            .value()
    };
    let writer = |tx: &dbreeze::Transaction<'_>| {
        assert_eq!(
            FieldError::from_io(&read(tx).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
    };
    for literal in [true, false] {
        let mut tx = db.get_transaction()?;
        assert_eq!(read(&tx)?, Some(vec![0xac]));
        tx.synchronize_tables(&[if literal { "held" } else { "he*" }])?;
        if literal {
            writer(&tx);
        } else {
            assert_eq!(read(&tx)?, Some(vec![0xac]));
            tx.insert("held", 1, 8)?;
            writer(&tx);
        }
        tx.rollback_net8()?;
        writer(&tx);
        tx.commit()?;
        writer(&tx);
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let reader = db.get_transaction()?;
                assert_eq!(read(&reader)?, Some(vec![0xac]));
                assert_eq!(reader.select::<_, i32>("held", 1)?.value()?, Some(7));
                Ok(())
            })
            .join()
            .unwrap()
        })?;
    }
    assert_eq!(read(&db.get_transaction()?)?, Some(vec![0xac]));
    Ok(())
}

fn zero_misses(tx: &dbreeze::Transaction<'_>, name: &str) -> bool {
    match tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(name, Some(&[0])) {
        Ok(None) => true,
        Ok(Some(_)) => panic!("zero link returned an actual row"),
        Err(e) => {
            assert_eq!(
                FieldError::from_io(&e),
                Some(FieldError::ArgumentOutOfRange)
            );
            false
        }
    }
}

#[test]
fn memory_discard_counts_distance_without_making_cancelled_data_readable() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", vec![1u8], vec![88u8])?;
    tx.commit()?;
    assert!(!zero_misses(&tx, "t"));
    let cancelled = tx.insert("t", vec![1u8], vec![42u8; 260])?.pointer;
    assert!(zero_misses(&tx, "t"));
    tx.rollback_net8()?;
    assert!(zero_misses(&tx, "t"));
    assert!(
        tx.select_direct::<Vec<u8>, Vec<u8>>("t", cancelled)
            .is_err()
    );
    assert_eq!(
        tx.select::<_, Vec<u8>>("t", vec![1u8])?.value()?,
        Some(vec![88])
    );
    // A second first-byte label needs a new, larger reservation.
    tx.insert("t", vec![2u8], vec![1u8])?;
    tx.commit()?;
    assert!(!zero_misses(&tx, "t"));
    Ok(())
}

#[test]
fn append_only_clear_moves_memory_root_even_without_recreation() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", vec![1u8], vec![88u8])?;
    tx.commit()?;
    tx.technical_set_table_overwrite_is_not_allowed("t")?;
    tx.insert("t", vec![1u8], vec![0u8])?;
    tx.commit()?;
    tx.insert_data_block("t", vec![0u8; 256])?;
    tx.commit()?;
    assert!(zero_misses(&tx, "t"));
    tx.remove_all_keys("t")?;
    tx.commit()?;
    assert_eq!(tx.count("t")?, 0);
    assert!(!zero_misses(&tx, "t"));
    tx.insert("t", vec![1u8], vec![1u8])?;
    tx.commit()?;
    assert!(!zero_misses(&tx, "t"));
    Ok(())
}

#[test]
fn memory_reservations_survive_removal_but_not_recreation() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for i in 1u8..=33 {
        tx.insert("t", vec![i], 0)?;
    }
    tx.commit()?;
    for i in 2u8..=33 {
        tx.remove_key("t", vec![i])?;
    }
    tx.commit()?;
    assert!(zero_misses(&tx, "t"));
    tx.remove_all_keys_with_recreation("t")?;
    tx.insert("t", vec![1u8], 1)?;
    tx.commit()?;
    assert!(!zero_misses(&tx, "t"));
    Ok(())
}

#[test]
fn memory_directory_keeps_scans_and_old_links_across_splits() -> Result<()> {
    use dbreeze::Scan;
    let db = DBreezeEngine::memory()?;
    {
        let mut writer = db.get_transaction()?;
        for key in 0..20_000_i32 {
            writer.insert("pages", key, key.to_be_bytes().as_slice())?;
        }
        writer.commit()?;
    }
    let reader = db.get_transaction()?;
    let range = Scan::default()
        .start(8191, true)?
        .stop(8196, false)?
        .pin_snapshot();
    let mut pinned = reader.scan::<i32, Vec<u8>>("pages", range)?;
    assert_eq!(pinned.next().unwrap()?.key, 8191);
    let link = reader
        .select::<_, Vec<u8>>("pages", 8192)?
        .link_to_value()
        .unwrap();
    let relocated = std::thread::scope(|s| {
        s.spawn(|| -> Result<_> {
            let mut writer = db.get_transaction()?;
            writer.remove_key("pages", 8193)?;
            writer.insert("pages", 8192, &[4u8; 5000][..])?;
            writer.rollback();
            assert_eq!(writer.count("pages")?, 20_000);
            assert_eq!(
                writer.select::<_, Vec<u8>>("pages", 8192)?.link_to_value(),
                Some(link)
            );
            writer.remove_key("pages", 8193)?;
            let next = writer.insert("pages", 8192, &[9u8; 5000][..])?.pointer;
            writer.insert("pages", 8194, &[8u8; 4][..])?;
            for k in -512_i32..0 {
                writer.insert("pages", k, k.to_be_bytes().as_slice())?;
            }
            writer.commit()?;
            Ok(next)
        })
        .join()
        .unwrap()
    })?;
    assert_ne!(link, relocated);
    for expected in 8192..8196_i32 {
        let row = pinned.next().unwrap()?;
        assert_eq!(row.key, expected);
        assert_eq!(row.value_bytes()?, Some(expected.to_be_bytes().as_slice()));
    }
    assert!(pinned.next().is_none());
    drop(pinned);
    drop(reader);
    let reader = db.get_transaction()?;
    let current = reader.select::<_, Vec<u8>>("pages", 8192)?;
    assert_eq!(current.link_to_value(), Some(relocated));
    assert_eq!(current.value_bytes()?, Some([9u8; 5000].as_slice()));
    assert_eq!(
        reader
            .select_direct::<i32, Vec<u8>>("pages", link)?
            .value_bytes()?,
        Some(8192_i32.to_be_bytes().as_slice())
    );
    let keys = |scan| {
        reader
            .scan::<i32, Vec<u8>>("pages", scan)?
            .map(|r| r.map(|row| row.key))
            .collect::<Result<Vec<_>>>()
    };
    assert_eq!(
        keys(
            Scan::default()
                .start(8192, true)?
                .stop(8195, true)?
                .leading(2)
        )?,
        [8190, 8191, 8192, 8194, 8195]
    );
    assert_eq!(
        keys(
            Scan::default()
                .backward()
                .start(8195, false)?
                .stop(8190, false)?
                .skip(1)
        )?,
        [8192, 8191]
    );
    assert_eq!(
        keys(Scan::default().stop(8194, true)?.skip(8192 + 512))?,
        [8192, 8194]
    );
    Ok(())
}

#[test]
fn explicit_clr_links_inside_persisted_roots_do_not_relax_native_reads() -> Result<()> {
    let dir = std::path::Path::new(".artifacts/test").join(format!(
        "inside-root-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir)?;
    {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["top", "sub"])?;
        tx.insert("top", vec![1u8], 1)?;
        tx.insert_table("sub", 0, 0)?.insert(vec![1u8], 1)?;
        tx.commit()?;
    }
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    let sub = tx.select_table("sub", 0, 0)?;
    for (offset, expected) in [(8u8, b"d".as_slice()), (33, b"".as_slice())] {
        let address = u64::from(offset).to_be_bytes();
        assert!(
            tx.select_direct::<Vec<u8>, Vec<u8>>("top", address)
                .is_err()
        );
        assert!(sub.select_direct::<Vec<u8>, Vec<u8>>(address).is_err());
        for hit in [
            tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("top", Some(&[offset]))?,
            sub.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[offset]))?,
        ] {
            let hit = hit.unwrap();
            assert_eq!(hit.row.link_to_value(), Some(address));
            assert_eq!(hit.row.key_net8()?, Some(Vec::new()));
            assert_eq!(hit.row.value_bytes()?, Some(expected));
        }
    }
    assert_eq!(tx.count("top")?, 1);
    assert_eq!(sub.try_count()?, 1);
    Ok(())
}

// Offset one in these fixtures declares more bytes than the file contains.
// The owner still uses the write root after Commit or Rollback. Only a
// separate reader should see the clipped value checked by the layout tests.
fn committed_header_reader<'a>(
    db: &'a DBreezeEngine,
    writer: dbreeze::Transaction<'a>,
    name: &str,
) -> Result<dbreeze::Transaction<'a>> {
    let error = writer
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(name, Some(&[1]))
        .err()
        .expect("the write root must reject a short payload");
    assert_eq!(
        FieldError::from_io(&error),
        Some(FieldError::ArgumentOutOfRange)
    );
    drop(writer);
    db.get_transaction()
}

#[test]
fn memory_header_addresses_reconstruct_the_first_leaf_in_private() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("main", vec![1u8], 1)?;
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "main")?;
    let before = tx
        .select::<_, i32>("main", vec![1u8])?
        .link_to_value()
        .unwrap();
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("main", Some(&[4]))?
        .unwrap()
        .row;
    let key = row.key_net8()?.unwrap();
    assert_eq!(key.len(), 76);
    assert_eq!(&key[..4], &[0, 0, 0, 1]);
    assert_eq!(&key[4..22], b"dbreeze.tiesky.com");
    assert_eq!(&key[53..65], &[0, 0, 1, 0, 0, 0, 4, 1, 128, 0, 0, 1]);
    assert_eq!(&key[65..], &[0, 12, 0, 0, 0, 0, 0, 1, 1, 0, 0]);
    assert_eq!(row.value_bytes()?, Some(&[][..]));
    assert!(
        tx.select_direct::<Vec<u8>, Vec<u8>>("main", 4u64.to_be_bytes())
            .is_err()
    );
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("main", Some(&[1]))?
        .unwrap()
        .row;
    let bytes = row.value_bytes()?.unwrap();
    assert_eq!(bytes.len(), 78);
    assert_eq!(&bytes[64..], &[0, 12, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 64]);
    assert_eq!(row.get_value_part(64, 14)?.as_deref(), Some(&bytes[64..]));
    assert_eq!(
        tx.select_direct::<Vec<u8>, i32>("main", before)?.value()?,
        Some(1)
    );
    tx.insert("main", vec![2u8], 2)?;
    assert_eq!(
        tx.select::<_, i32>("main", vec![2u8])?.link_to_value(),
        Some(76u64.to_be_bytes())
    );
    Ok(())
}

#[test]
fn parent_and_child_read_the_same_memory_layout_but_handle_zero_differently() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for (name, varied, threshold) in [("fixed", false, 9), ("varied", true, 7)] {
        for i in 0..16_u16 {
            let mut tx = db.get_transaction()?;
            let mut child = tx.insert_table(name, 0, 0)?;
            let value = if varied {
                if i % 5 == 1 {
                    child.technical_set_table_overwrite_is_not_allowed();
                }
                vec![65 + i as u8; usize::from(i % 7) + 1]
            } else {
                vec![1u8, 2, 3, 4]
            };
            child.insert(i.to_be_bytes().to_vec(), value)?;
            child.close_table();
            tx.commit()?;
            tx = committed_header_reader(&db, tx, name)?;
            let t = tx.select_table(name, 0, 0)?;
            let parent =
                |offset| tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(name, Some(&[offset]));
            let child = |offset| t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[offset]));
            assert!(child(0)?.is_none());
            if i + 1 < threshold {
                let error = parent(0).err().expect("short parent span");
                assert_eq!(
                    FieldError::from_io(&error),
                    Some(FieldError::ArgumentOutOfRange)
                );
            } else {
                assert!(parent(0)?.is_none());
            }
            assert_eq!(
                parent(1)?.unwrap().row.value_bytes()?,
                child(1)?.unwrap().row.value_bytes()?
            );
            assert_eq!(
                parent(4)?.unwrap().row.key_net8()?,
                child(4)?.unwrap().row.key_net8()?
            );
            assert_eq!(t.try_count()?, usize::from(i + 1));
        }
    }
    Ok(())
}

#[test]
fn nested_memory_header_preserves_the_zero_padding_of_later_slots() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for slot in [1u32, 2, 3, 7, 31, 63, 64, 255, 16384] {
        let name = format!("slot-{slot}");
        let mut tx = db.get_transaction()?;
        let padding = slot as usize * 64;
        let key = vec![0u8, 0];
        let value = vec![1u8, 2, 3, 4];
        let mut t = tx.insert_table(&name, 0, slot)?;
        t.insert(key.clone(), value.clone())?;
        t.close_table();
        tx.commit()?;
        let sub = tx.select_table(&name, 0, slot)?;
        let link = sub.select_row::<_, Vec<u8>>(key)?.link_to_value().unwrap();
        let original = tx.select::<_, Vec<u8>>(&name, 0)?.value()?.unwrap();
        let row = sub
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
            .unwrap()
            .row;
        let bytes = row.value_bytes()?.unwrap();
        // The value starts at file offset 12. Parent key and header take
        // 11 bytes, followed by empty slots and the single nested root.
        let header = 64 + 11 - 12 + padding;
        assert_eq!(bytes.len(), 168 + padding);
        assert!(bytes[63..header].iter().all(|b| *b == 0));
        let node = (152 + padding) as u64;
        assert_eq!(&bytes[header + 2..header + 7], &node.to_be_bytes()[3..]);
        assert_eq!(&bytes[header + 7..header + 15], &1u64.to_be_bytes());
        assert_eq!(&bytes[header + 73..header + 77], value.as_slice());
        assert_eq!(
            sub.select_direct::<Vec<u8>, Vec<u8>>(link)?.value()?,
            Some(value)
        );
        assert_eq!(
            tx.select::<_, Vec<u8>>(&name, 0)?.value()?.unwrap(),
            original
        );
    }
    Ok(())
}

#[test]
fn nested_memory_header_moves_parent_and_preserves_committed_slots() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for (name, grow, split, outer, parent, low, high) in [
        ("pair", false, false, 216, 64, 257, 243),
        ("split", false, true, 230, 64, 257, 216),
        ("grow-once", true, false, 152, 166, 322, 336),
        ("grow", true, true, 166, 180, 152, 336),
    ] {
        let mut tx = db.get_transaction()?;
        let mut links = [[0; 8]; 2];
        for (i, slot) in (if grow { [0u32, 1] } else { [1, 0] })
            .into_iter()
            .enumerate()
        {
            let mut child = tx.insert_table(name, 0, slot)?;
            links[slot as usize] = child
                .insert_or_skip(vec![1u8, 0], 6600 - slot as i32 * 100, false)?
                .pointer;
            child.close_table();
            if split && i == 0 {
                tx.commit()?;
                drop(tx);
                tx = db.get_transaction()?;
            }
        }
        tx.commit()?;
        drop(tx);
        let tx = db.get_transaction()?;
        let original = tx.select::<_, Vec<u8>>(name, 0)?.value()?.unwrap();
        let parent_row = tx
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(name, Some(&[1]))?
            .unwrap()
            .row;
        let bytes = parent_row.value_bytes()?.unwrap();
        assert_eq!(bytes.len() + 12, if grow { 350 } else { 271 });
        let link = |at: usize, ptr: u64| {
            assert_eq!(
                &bytes[at - 12..at - 7],
                &ptr.to_be_bytes()[3..],
                "{name} at {at}"
            );
        };
        link(outer + 9, parent);
        assert_eq!(bytes[parent as usize - 12], u8::from(grow));
        if grow {
            // The first allocation keeps the previous committed header.
            if split {
                link(75 + 2, 152);
            } else {
                assert!(bytes[75 - 12..139 - 12].iter().all(|&b| b == 0));
            }
        }
        let value = parent as usize + if grow { 15 } else { 11 };
        for (slot, ptr) in [low, high].into_iter().enumerate() {
            link(value + 64 * slot + 2, ptr);
            let table = tx.select_table(name, 0, slot as u32)?;
            assert_eq!(
                table
                    .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
                    .unwrap()
                    .row
                    .value_bytes()?,
                Some(bytes)
            );
            let row = table.select_row::<_, i32>(vec![1u8, 0])?;
            assert_eq!(row.link_to_value(), Some(links[slot]));
            assert_eq!(
                table.select_direct::<Vec<u8>, i32>(links[slot])?.value()?,
                Some(6600 - slot as i32 * 100)
            );
        }
        assert_eq!(
            tx.select::<_, Vec<u8>>(name, 0)?.value()?.unwrap(),
            original
        );
    }
    Ok(())
}

#[test]
fn nested_memory_header_shares_sparse_siblings_without_changing_their_links() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for high in [3u32, 255, 603, 604, 16384] {
        let name = format!("sparse-{high}");
        let mut tx = db.get_transaction()?;
        for slot in [0, high] {
            tx.insert_table(&name, 0, slot)?
                .insert(vec![1u8, 0], slot)?;
        }
        tx.commit()?;
        drop(tx);
        let tx = db.get_transaction()?;
        assert!(zero_misses(&tx, &name));
        let a = tx.select_table(&name, 0, high)?;
        let b = tx.select_table(&name, 0, 0)?;
        let row = a
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
            .unwrap()
            .row;
        let bytes = row.value_bytes()?.unwrap();
        // Offset 1 interprets the parent node's three low bytes and
        // the first byte of Count as the value length, here 152 << 8.
        let end = 350 + 64 * (high as usize - 1);
        assert_eq!(bytes.len(), (end - 12).min(152 << 8));
        let gap_end = (181 + 64 * high as usize - 12).min(bytes.len());
        assert!(bytes[181 + 64 - 12..gap_end].iter().all(|&b| b == 0));
        assert_eq!(
            b.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
                .unwrap()
                .row
                .value_bytes()?,
            Some(bytes)
        );
        assert_eq!(a.select::<u32>(vec![1u8, 0])?, Some(high));
        assert_eq!(b.select::<u32>(vec![1u8, 0])?, Some(0));
    }
    Ok(())
}

#[test]
fn nested_memory_header_assigns_removed_rows_to_their_original_sibling() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for slot in [255u32, 63] {
        tx.insert_table("siblings", 0, slot)?.insert(1, slot)?;
        tx.commit()?;
    }
    assert!(
        tx.select_table("siblings", 0, 63)?
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))
            .is_ok()
    );
    let removed = {
        let mut child = tx.insert_table("siblings", 0, 63)?;
        let link = child.insert_or_skip(2, 42, false)?.pointer;
        assert!(child.remove_key(2)?);
        link
    };
    tx.commit()?;
    let mut image = None;
    for slot in [63u32, 255] {
        let table = tx.select_table("siblings", 0, slot)?;
        let row = table
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
            .unwrap()
            .row;
        let bytes = row.value_bytes()?.unwrap();
        assert_eq!(
            image.get_or_insert_with(|| bytes.to_vec()).as_slice(),
            bytes
        );
        assert_eq!(table.count(), 1);
        assert_eq!(table.select::<u32>(1)?, Some(slot));
        assert_eq!(table.select::<i32>(2)?, None);
        if slot == 63 {
            assert_eq!(table.select_direct::<i32, i32>(removed)?.value()?, Some(42));
        }
    }
    Ok(())
}

#[test]
fn nested_memory_sibling_clear_retains_empty_roots_and_old_links() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut links = [[0; 8]; 2];
    for (slot, n) in [(1u32, 0u8), (0, 0), (1, 1), (0, 1), (0, 2), (1, 2)] {
        let mut t = tx.insert_table("t", 0, slot)?;
        let ptr = t
            .insert_or_skip(vec![1 + n / 2, n], vec![slot as u8 + n; 4], false)?
            .pointer;
        if n == 0 {
            links[slot as usize] = ptr;
        }
        t.close_table();
    }
    tx.commit()?;
    for step in 0..=3 {
        if step == 1 || step == 2 {
            tx.insert_table("t", 0, 2 - step)?.remove_all_keys()?;
            tx.commit()?;
        } else if step == 3 {
            for slot in [0u32, 1] {
                tx.insert_table("t", 0, slot)?
                    .insert(vec![2u8, 3], vec![7u8; 4])?;
            }
            tx.commit()?;
        }
        let a = tx.select_table("t", 0, 1)?;
        let row = a
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
            .unwrap()
            .row;
        let bytes = row.value_bytes()?.unwrap();
        assert_eq!(bytes.len() + 12, if step == 3 { 405 } else { 379 });
        for (slot, ptr) in [(0u32, 358usize), (1, 316)] {
            let t = tx.select_table("t", 0, slot)?;
            let header = 75 + slot as usize * 64 - 12;
            let count = if step == 3 {
                1u64
            } else if step + slot >= 2 {
                0
            } else {
                3
            };
            assert_eq!(
                &bytes[header + 2..header + 7],
                &(ptr as u64).to_be_bytes()[3..]
            );
            assert_eq!(&bytes[header + 7..header + 15], &count.to_be_bytes());
            assert_eq!(t.count() as u64, count);
            if count == 0 {
                assert!(bytes[ptr + 2 - 12..ptr + 21 - 12].iter().all(|&b| b == 0));
            }
            let old = t.select_direct::<Vec<u8>, Vec<u8>>(links[slot as usize])?;
            assert_eq!(old.value()?, Some(vec![slot as u8; 4]));
        }
    }
    Ok(())
}

#[test]
fn nested_memory_sibling_policy_keeps_the_branch_visited_before_disabling_overwrites() -> Result<()>
{
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for batch in [
        &[(1u32, 0u8, false), (0, 0, false)][..],
        &[(1, 1, false), (1, 0, true), (0, 1, false), (0, 0, true)],
        &[(0, 0, true), (0, 2, false), (1, 0, false), (1, 2, true)],
    ] {
        for &(slot, n, append) in batch {
            let mut t = tx.insert_table("t", 0, slot)?;
            if append {
                t.technical_set_table_overwrite_is_not_allowed();
            }
            t.insert(vec![1 + n / 2, n], vec![slot as u8 + n; 4])?;
            t.close_table();
        }
        tx.commit()?;
        drop(tx);
        tx = db.get_transaction()?;
    }
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
        .unwrap()
        .row;
    let bytes = row.value_bytes()?.unwrap();
    assert_eq!(bytes.len() + 12, 516);
    // Both visited branches relocate. The second branch still points
    // at the two rows from the previous batch.
    for (slot, root, child) in [(0usize, 453usize, 432u64), (1, 495, 474)] {
        let header = 75 + slot * 64 - 12;
        assert_eq!(
            &bytes[header + 2..header + 7],
            &(root as u64).to_be_bytes()[3..]
        );
        assert_eq!(
            &bytes[root + 9 - 12..root + 14 - 12],
            &child.to_be_bytes()[3..]
        );
    }
    assert_eq!(&bytes[474 - 12..495 - 12], &bytes[323 - 12..344 - 12]);
    Ok(())
}

#[test]
fn nested_memory_sibling_policies_survive_history_page_boundaries() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    // The first allocation places slot 1 at 243 and slot 0 at 257.
    // Each subsequent batch moves one 13-byte row and one 14-byte node.
    let mut roots = [257u64, 243];
    let mut end = 271usize;
    for batch in 0..=513u32 {
        let mut tx = db.get_transaction()?;
        for slot in [1u32, 0] {
            let mut t = tx.insert_table("pages", 0, slot)?;
            if batch != 0 && slot == batch % 2 {
                t.technical_set_table_overwrite_is_not_allowed();
                roots[slot as usize] = end as u64 + 13;
                end += 27;
            }
            t.insert(vec![1u8, 0], batch * 2 + slot)?;
            t.close_table();
        }
        tx.commit()?;
        drop(tx);
        if matches!(batch, 0 | 127..=129 | 255..=257 | 511..=513) {
            let read = db.get_transaction()?;
            let row = read
                .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("pages", Some(&[1]))?
                .unwrap()
                .row;
            let bytes = row.value_bytes()?.unwrap();
            assert_eq!(bytes.len() + 12, end, "batch {batch}");
            for (slot, ptr) in roots.iter().enumerate() {
                let at = 75 + slot * 64 + 2 - 12;
                assert_eq!(&bytes[at..at + 5], &ptr.to_be_bytes()[3..]);
                let t = read.select_table("pages", 0, slot as u32)?;
                assert_eq!(
                    t.select::<u32>(vec![1u8, 0])?,
                    Some(batch * 2 + slot as u32)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn nested_memory_header_skips_intermediate_nodes_without_changing_links() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    {
        let mut sub = tx.insert_table("sub", 0, 0)?;
        for n in 1..=8 {
            sub.insert(vec![n as u8], n)?;
        }
    }
    tx.commit()?;
    let sub = tx.select_table("sub", 0, 0)?;
    let link = sub
        .select_row::<_, i32>(vec![8u8])?
        .link_to_value()
        .unwrap();
    let row = sub
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[4]))?
        .unwrap()
        .row;
    let key = row.key_net8()?.unwrap();
    assert_eq!(key.len(), 298);
    assert_eq!(&key[66..71], &[0, 0, 0, 0, 235]);
    assert_eq!(&key[128..140], &[0, 0, 1, 0, 0, 0, 4, 1, 128, 0, 0, 1]);
    assert_eq!(&key[224..226], &[0, 61]);
    assert_eq!(&key[287..], &[0, 12, 0, 0, 0, 0, 0, 128, 1, 0, 0]);
    assert!(
        sub.select_direct::<Vec<u8>, Vec<u8>>(4u64.to_be_bytes())
            .is_err()
    );
    assert_eq!(sub.select_direct::<Vec<u8>, i32>(link)?.value()?, Some(8));
    assert_eq!(sub.try_count()?, 8);
    Ok(())
}

#[test]
fn memory_header_reopens_a_branch_and_retains_the_original_nodes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let keys: &[&[u8]] = &[&[1], &[1, 2], &[1, 3], &[2, 1], &[2, 2], &[1, 4]];
    let mut links = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        links.push(tx.insert("t", key.to_vec(), i as i32 + 1)?.pointer);
    }
    tx.commit()?;
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[4]))?
        .unwrap()
        .row;
    let key = row.key_net8()?.unwrap();
    // CLR offset 4 exposes file bytes 11..229. The first allocation
    // remains at 115 after the terminal's third child moves it to 183.
    assert_eq!(key.len(), 218);
    assert_eq!(&key[104..111], &[0, 19, 0, 0, 0, 0, 64]);
    assert_eq!(&key[138..145], &[0, 19, 0, 0, 0, 0, 0]);
    assert_eq!(&key[172..179], &[0, 33, 0, 0, 0, 0, 64]);
    assert_eq!(&key[193..200], &[4, 1, 0, 0, 0, 0, 170]);
    assert_eq!(&key[207..], &[0, 19, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    for (i, link) in links.into_iter().enumerate() {
        assert_eq!(
            tx.select_direct::<Vec<u8>, i32>("t", link)?.value()?,
            Some(i as i32 + 1)
        );
    }
    Ok(())
}

#[test]
fn nested_memory_header_rebuilds_both_branches_in_insertion_order() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    {
        let mut t = tx.insert_table("t", 0, 0)?;
        for i in 0..6 {
            t.insert(vec![1 + (i % 2) as u8, 1 + (i / 2) as u8], i + 1)?;
        }
    }
    tx.commit()?;
    let t = tx.select_table("t", 0, 0)?;
    let link = t
        .select_row::<_, i32>(vec![2u8, 3])?
        .link_to_value()
        .unwrap();
    let row = t
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[4]))?
        .unwrap()
        .row;
    let key = row.key_net8()?.unwrap();
    assert_eq!(key.len(), 350);
    assert_eq!(&key[66..71], &[0, 0, 0, 1, 73]);
    assert_eq!(
        &key[325..339],
        &[1, 0, 0, 0, 0, 0, 246, 2, 0, 0, 0, 0, 1, 38]
    );
    assert_eq!(t.select_direct::<Vec<u8>, i32>(link)?.value()?, Some(6));
    assert_eq!(t.try_count()?, 6);
    Ok(())
}

#[test]
fn memory_header_replays_a_long_terminal_prefix_and_preserves_direct_links() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let key = vec![1u8; 4096];
    let mut second = key.clone();
    second.push(2);
    let a = tx.insert("t", key.clone(), 1)?.pointer;
    let b = tx.insert("t", second.clone(), 2)?.pointer;
    tx.commit()?;
    // Two protocol-0 records and 4096 single-edge nodes precede the root.
    // Its address 65536 + 87 makes offset 4 a protocol-1 key of length 87.
    let read = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[4]))?
        .unwrap()
        .row;
    assert_eq!(read.key.len(), 87);
    assert_eq!(&read.key[..18], b"dbreeze.tiesky.com");
    assert_eq!(tx.select_direct::<Vec<u8>, i32>("t", a)?.value()?, Some(1));
    assert_eq!(tx.select_direct::<Vec<u8>, i32>("t", b)?.value()?, Some(2));
    assert_eq!(tx.select::<_, i32>("t", key)?.value()?, Some(1));
    assert_eq!(tx.select::<_, i32>("t", second)?.value()?, Some(2));
    Ok(())
}

#[test]
fn memory_replay_reaches_the_last_byte_of_a_maximum_width_key() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let depth = u16::MAX as usize - 1;
    let mut k = vec![42u8; depth];
    let target = 17 * 65537;
    let padding = target - (16 * depth + 90);
    k.push(1);
    let first = tx.insert("t", &k, vec![0xabu8; padding])?.pointer;
    k[depth] = 2;
    let second = tx.insert("t", &k, [3u8, 4, 5])?.pointer;
    tx.commit()?;
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[2]))?
        .unwrap()
        .row;
    assert_eq!(row.key.len(), 17);
    let value = row.value_bytes()?.unwrap();
    assert_eq!(value.len(), 17 * 65536);
    let mut pos = target - 14 * depth - 7;
    let start = 9 + 17;
    let leaf = &value[pos - start..pos - start + 21];
    assert_eq!(&leaf[..9], &[0, 19, 0, 0, 0, 0, 0, 1, 1]);
    assert_eq!(&leaf[9..14], &first[3..]);
    assert_eq!(&leaf[14..16], &[2, 1]);
    assert_eq!(&leaf[16..], &second[3..]);
    for i in 1..depth {
        let next = pos + if i == 1 { 21 } else { 14 };
        let node = &value[next - start..next - start + 14];
        assert_eq!(&node[..9], &[0, 12, 0, 0, 0, 0, 0, 42, 0]);
        assert_eq!(&node[9..], &(pos as u64).to_be_bytes()[3..]);
        pos = next;
    }
    assert_eq!(pos + 14, target);
    assert_eq!(
        tx.select_direct::<Vec<u8>, Vec<u8>>("t", second)?
            .value_bytes()?,
        Some(&[3u8, 4, 5][..])
    );
    assert_eq!(tx.verify_table("t")?, 2);
    Ok(())
}

#[test]
fn memory_header_reuses_a_parent_across_commits_without_relocating_native_rows() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let a = tx.insert("t", vec![1u8, 2], 1)?.pointer;
    tx.commit()?;
    let b = tx.insert("t", vec![1u8, 3], 2)?.pointer;
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "t")?;
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
        .unwrap()
        .row;
    // The value starts at byte 12. The CLR first saved the parent at
    // 77, then put the second record at 91 and a new branch at 104.
    let bytes = row.value_bytes()?.unwrap();
    assert_eq!(bytes.len(), 113);
    assert_eq!(
        &bytes[65..79],
        &[0, 12, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 104]
    );
    assert_eq!(&bytes[99..], &[2, 1, 0, 0, 0, 0, 64, 3, 1, 0, 0, 0, 0, 91]);
    assert_eq!(tx.select_direct::<Vec<u8>, i32>("t", a)?.value()?, Some(1));
    assert_eq!(tx.select_direct::<Vec<u8>, i32>("t", b)?.value()?, Some(2));
    Ok(())
}

#[test]
fn nested_append_policy_belongs_to_the_batch_that_closed_the_handle() -> Result<()> {
    let keys = [[1u8, 1], [2, 1], [1, 2], [2, 2], [1, 3], [2, 3]];
    let db = DBreezeEngine::memory()?;
    // Header slices from the CLR child-memory cases 4005, 5005 and 6005.
    for (name, step, disable, bytes, root) in [
        ("first", 5, 0, 345, 274u64),
        ("second", 5, 1, 366, 357),
        ("only", 6, 0, 338, 315),
    ] {
        let mut links = Vec::new();
        for (batch, part) in keys.chunks(step).enumerate() {
            let mut tx = db.get_transaction()?;
            let mut sub = tx.insert_table(name, 0, 0)?;
            if batch == disable {
                sub.technical_set_table_overwrite_is_not_allowed();
            }
            for key in part {
                let value = links.len() as i32 + 1;
                links.push(sub.insert_or_skip(key.to_vec(), value, false)?.pointer);
            }
            sub.close_table();
            tx.commit()?;
        }
        let tx = db.get_transaction()?;
        let sub = tx.select_table(name, 0, 0)?;
        for _ in 0..2 {
            let row = sub
                .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
                .unwrap()
                .row;
            let image = row.value_bytes()?.unwrap();
            assert_eq!(image.len(), bytes);
            assert_eq!(&image[65..70], &root.to_be_bytes()[3..]);
            for (i, &link) in links.iter().enumerate() {
                assert_eq!(
                    sub.select_direct::<Vec<u8>, i32>(link)?.value()?,
                    Some(i as i32 + 1)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn nested_in_place_child_update_leaves_an_exact_parent_reservation_untouched() -> Result<()> {
    // The first batch reserves three labels. When the child is overwritten
    // in place, moving the unchanged parent would shift the next record.
    let keys: &[&[u8]] = &[
        &[2],
        &[2, 2, 0, 0, 1, 1, 1, 0],
        &[2, 1, 0, 2],
        &[2, 0, 1, 2, 2, 0, 0],
        &[2, 0],
        &[2, 2, 0, 1, 1, 0, 1, 1, 2],
        &[1, 1, 0, 0, 0, 1],
        &[2, 2, 0, 1],
        &[1, 1, 2, 2, 0, 1],
        &[0, 2, 1, 1, 1],
        &[2, 1, 0],
    ];
    let db = DBreezeEngine::memory()?;
    for (batch, part) in keys.chunks(6).enumerate() {
        let mut tx = db.get_transaction()?;
        let mut sub = tx.insert_table("n", 0, 0)?;
        if batch == 0 {
            sub.technical_set_table_overwrite_is_not_allowed();
        }
        for (i, key) in part.iter().enumerate() {
            sub.insert(key.to_vec(), (batch * 6 + i + 1) as i32)?;
        }
        sub.close_table();
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let sub = tx.select_table("n", 0, 0)?;
    let row = sub
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
        .unwrap()
        .row;
    let image = row.value_bytes()?.unwrap();
    assert_eq!(image.len(), 555);
    assert_eq!(&image[65..70], &[0, 0, 0, 2, 20]);
    assert_eq!(&image[376..389], &[0, 6, 0, 0, 0, 4, 1, 1, 2, 2, 0, 1, 128]);
    assert_eq!(sub.count(), keys.len());
    Ok(())
}

#[test]
fn nested_memory_header_keeps_the_first_parent_between_batches() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for i in 1..=2 {
        let mut tx = db.get_transaction()?;
        tx.insert_table("t", 0, 0)?
            .insert(vec![1u8, 1 + i as u8], i)?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let t = tx.select_table("t", 0, 0)?;
    let link = t
        .select_row::<_, i32>(vec![1u8, 3])?
        .link_to_value()
        .unwrap();
    let row = t
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
        .unwrap()
        .row;
    let bytes = row.value_bytes()?.unwrap();
    assert_eq!(bytes.len(), 202);
    assert_eq!(&bytes[65..70], &[0, 0, 0, 0, 152]);
    assert_eq!(
        &bytes[140..154],
        &[0, 12, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 193]
    );
    assert_eq!(
        &bytes[154..168],
        &[0, 12, 0, 0, 0, 0, 0, 128, 1, 0, 0, 0, 0, 64]
    );
    assert_eq!(
        &bytes[188..],
        &[2, 1, 0, 0, 0, 0, 139, 3, 1, 0, 0, 0, 0, 180]
    );
    assert_eq!(t.select_direct::<Vec<u8>, i32>(link)?.value()?, Some(2));
    Ok(())
}

#[test]
fn memory_zero_link_counts_allocations_below_a_reused_root() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for (name, count) in [("short", 11), ("long", 12)] {
        let mut tx = db.get_transaction()?;
        tx.insert(name, vec![1u8, 1], 1)?;
        tx.commit()?;
        for i in 2..=count {
            tx.insert(name, vec![1u8, i as u8], i)?;
        }
        tx.commit()?;
        // 14 bytes for the parent, 13 per new record, 119 for its child.
        // 263 bytes are shorter than the 267-byte probe. 276 bytes fit.
        for link in [&[][..], &[0][..], &[0; 8][..]] {
            let got = tx
                .select_direct_replay_net8::<Vec<u8>, i32>(name, Some(link))
                .map(|row| row.is_none());
            if count == 11 {
                assert_eq!(
                    FieldError::from_io(&got.unwrap_err()),
                    Some(FieldError::ArgumentOutOfRange)
                );
            } else {
                assert!(got?);
            }
        }
        assert_eq!(tx.count(name)?, count as u64);
    }
    Ok(())
}

fn shrink_and_refill_memory_reservations(child: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for (a, b) in [
        (vec![1u8; 20], Some(vec![2u8; 20])),
        (vec![], Some(vec![3])),
        (vec![3; 16], None),
    ] {
        if child {
            let mut t = tx.insert_table("t", 0, 0)?;
            t.insert(vec![1u8, 2], a)?;
            if let Some(b) = b {
                t.insert(vec![1u8, 3], b)?;
            }
        } else {
            tx.insert("t", vec![1u8, 2], a)?;
            if let Some(b) = b {
                tx.insert("t", vec![1u8, 3], b)?;
            }
        }
        tx.commit()?;
    }
    let sub = child.then(|| tx.select_table("t", 0, 0)).transpose()?;
    let fetch = |key| match &sub {
        Some(t) => t.select_row::<_, Vec<u8>>(key),
        None => tx.select::<_, Vec<u8>>("t", key),
    };
    let link = fetch(vec![1u8, 3])?.link_to_value().unwrap();
    let result = match &sub {
        Some(t) => t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[4])),
        None => tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[4])),
    }?
    .unwrap();
    let data = result.row.key_net8()?.unwrap();
    let start = if child { 139 } else { 64 };
    let pos = start - 11;
    // The address is the key length at offset 4. Both physical records
    // retain 29 bytes even though the second value is only one byte.
    assert_eq!(data.len(), if child { 232 } else { 143 });
    assert_eq!(
        &data[pos..pos + 13],
        &[1, 0, 2, 0, 0, 0, 16, 0, 0, 0, 16, 1, 2]
    );
    assert_eq!(&data[pos + 13..pos + 29], &[3; 16]);
    assert_eq!(
        &data[pos + 29..pos + 43],
        &[1, 0, 2, 0, 0, 0, 1, 0, 0, 0, 16, 1, 3, 3]
    );
    assert_eq!(&data[pos + 43..pos + 58], &[2; 15]);
    assert_eq!(&data[pos + 58..pos + 60], &[0, 19]);
    assert_eq!(fetch(vec![1u8, 2])?.value()?, Some(vec![3; 16]));
    let row = fetch(vec![1u8, 3])?;
    assert_eq!(row.link_to_value(), Some(link));
    assert_eq!(row.value()?, Some(vec![3]));
    Ok(())
}

#[test]
fn memory_header_preserves_the_extent_of_reserved_records() -> Result<()> {
    shrink_and_refill_memory_reservations(false)
}

#[test]
fn nested_memory_header_preserves_the_extent_of_reserved_records() -> Result<()> {
    shrink_and_refill_memory_reservations(true)
}

#[test]
fn memory_header_replays_multiple_blocks_of_commits() -> Result<()> {
    // Lengths from the .NET MEMORY probe with one two-byte key per commit.
    for child in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut first_link = None;
        for i in 0..1026_u16 {
            let key = i.to_be_bytes().to_vec();
            let mut tx = db.get_transaction()?;
            if child {
                let mut t = tx.insert_table("batches", 0, 0)?;
                t.insert(key, vec![1u8, 2, 3, 4])?;
                t.close_table();
            } else {
                tx.insert("batches", key, vec![1u8, 2, 3, 4])?;
            }
            tx.commit()?;
            let (value_len, key_len) = match i + 1 {
                1 => (0, 0),
                257 => (7054, 7045),
                258 => (7088, 7045),
                513 => (14043, 14020),
                514 => (14077, 14020),
                1025 => (28014, 27963),
                1026 => (28048, 27963),
                _ => continue,
            };
            if !child {
                tx = committed_header_reader(&db, tx, "batches")?;
            }
            let table = child
                .then(|| tx.select_table("batches", 0, 0))
                .transpose()?;
            let first = vec![0u8, 0];
            let row = match &table {
                Some(t) => t.select_row::<_, Vec<u8>>(first)?,
                None => tx.select::<_, Vec<u8>>("batches", first)?,
            };
            if i == 0 {
                first_link = row.link_to_value();
                continue;
            }
            assert_eq!(row.link_to_value(), first_link);
            let header = |addr: u8| match &table {
                Some(t) => t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[addr])),
                None => tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("batches", Some(&[addr])),
            };
            let value = header(1)?.unwrap().row;
            let bytes = value.value_bytes()?.unwrap();
            assert_eq!(bytes.len(), value_len + if child { 89 } else { 0 });
            let count = if child { 1 } else { i + 1 };
            assert_eq!(&bytes[..3], &[0, (count >> 8) as u8, count as u8]);
            let key = header(4)?.unwrap().row.key_net8()?.unwrap();
            assert_eq!(key.len(), if child { 166 } else { key_len });
            let ptr = first_link.unwrap();
            let direct = match &table {
                Some(t) => t.select_direct::<Vec<u8>, Vec<u8>>(ptr)?,
                None => tx.select_direct::<Vec<u8>, Vec<u8>>("batches", ptr)?,
            };
            assert_eq!(direct.value_bytes()?, Some(&[1, 2, 3, 4][..]));
        }
    }
    Ok(())
}

fn check_branched_memory_header(child: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let keys = (0..258u16).map(|key| key.to_be_bytes().to_vec());
    if child {
        let mut table = tx.insert_table("branches", 0, 0)?;
        for (i, key) in keys.enumerate() {
            table.insert(key, (i + 1) as i32)?;
        }
    } else {
        for (i, key) in keys.enumerate() {
            tx.insert("branches", key, (i + 1) as i32)?;
        }
    }
    tx.commit()?;
    let sub = child
        .then(|| tx.select_table("branches", 0, 0))
        .transpose()?;
    let lookup = |key| match &sub {
        Some(table) => table.select_row::<_, i32>(key),
        None => tx.select::<_, i32>("branches", key),
    };
    let key = 257u16.to_be_bytes().to_vec();
    let before = lookup(key.clone())?.link_to_value();
    let header = match &sub {
        Some(table) => table.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[4])),
        None => tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("branches", Some(&[4])),
    }?
    .unwrap()
    .row
    .key_net8()?
    .unwrap();
    // Offset four interprets the last two address bytes as a key length.
    // Two branches contain 256 and 2 slots, respectively. The child
    // case has an outer row at 64 and a two-slot nested root.
    let first = if child { 139 } else { 64 };
    let nested_root = if child { 21 } else { 0 };
    assert_eq!(
        header.len(),
        first + 258 * 13 + (7 + 7 * 256) + (7 + 7 * 2) + nested_root
    );
    assert_eq!(
        &header[first - 11..first - 11 + 9],
        &[0, 0, 2, 0, 0, 0, 4, 0, 0]
    );
    let row = lookup(key)?;
    assert_eq!(row.link_to_value(), before);
    assert_eq!(row.value()?, Some(258));
    Ok(())
}

#[test]
fn memory_header_supports_more_rows_than_root_labels() -> Result<()> {
    check_branched_memory_header(false)
}

#[test]
fn nested_memory_header_supports_more_rows_than_root_labels() -> Result<()> {
    check_branched_memory_header(true)
}

fn check_large_memory_leaf_addresses(child: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    if child {
        let mut table = tx.insert_table("large", 0, 0)?;
        for i in 0..=4096u16 {
            table.insert(i, i32::from(i) + 1)?;
        }
        table.close_table();
    } else {
        for i in 0..=4096u16 {
            tx.insert("large", i, i32::from(i) + 1)?;
        }
    }
    tx.commit()?;
    let sub = child.then(|| tx.select_table("large", 0, 0)).transpose()?;
    let lookup = || match &sub {
        Some(t) => t.select_row::<_, i32>(4096u16),
        None => tx.select::<_, i32>("large", 4096u16),
    };
    let link = lookup()?.link_to_value().unwrap();
    let found = match &sub {
        Some(t) => t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[4])),
        None => tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("large", Some(&[4])),
    }?
    .unwrap();
    let bytes = found.row.key_net8()?.unwrap();
    // The DLL places sixteen full branches before the root. The final
    // record takes a direct slot. At offset 4 protocol 1 skips 11 bytes.
    let first = if child { 139 } else { 64 };
    let root = first + 4097 * 13 + 16 * (7 + 7 * 256) + if child { 7 + 7 * 32 } else { 0 };
    assert_eq!(root, if child { 82415 } else { 82109 });
    assert_eq!(bytes.len(), root & 0xffff);
    // The first free label does not flush the old path. Its second
    // record causes the split and saves the previous generation.
    let branch = first + 257 * 13 - 15;
    assert_eq!(&bytes[branch..branch + 9], &[7, 5, 0, 0, 0, 0, 0, 0, 1]);
    let hit = match &sub {
        Some(t) => t.select_direct_replay_net8::<u16, i32>(Some(&link)),
        None => tx.select_direct_replay_net8::<u16, i32>("large", Some(&link)),
    }?
    .unwrap();
    assert_eq!(hit.row.value()?, Some(4097));
    assert_eq!(lookup()?.link_to_value(), Some(link));
    Ok(())
}

#[test]
fn memory_header_replays_large_directories_without_moving_records() -> Result<()> {
    check_large_memory_leaf_addresses(false)
}

#[test]
fn nested_memory_header_replays_large_directories_without_moving_records() -> Result<()> {
    check_large_memory_leaf_addresses(true)
}

#[test]
fn memory_direct_reads_a_partial_value_across_borrowed_pages_and_the_split_node() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let units = 17usize;
    let length = units * 65537 - 106;
    let bytes = (0..length + 3)
        .map(|i| (i * 13 + (i >> 10)) as u8)
        .collect::<Vec<_>>();
    // Oracle main-memory 18001. A two-byte key, two single links and
    // the split leave the root at 0x00110011.
    let link = tx.insert("large", 257u16, &bytes[..length])?.pointer;
    tx.insert("large", 258u16, &bytes[length..])?;
    tx.commit()?;
    let row = tx
        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("large", Some(&[2]))?
        .unwrap()
        .row;
    assert_eq!(row.key_net8()?.unwrap().len(), units);
    let first = 64 + 9 - (2 + 7 + units);
    assert_eq!(
        row.get_value_part(first + 4084, 17)?,
        Some(bytes[4084..4101].to_vec())
    );
    let mut last = bytes[length - 2..length].to_vec();
    last.extend([0, 0, 2, 0, 0, 0, 3, 1, 2]);
    last.extend_from_slice(&bytes[length..]);
    last.extend([0, 19, 0, 0, 0, 0, 0, 1, 1]);
    assert_eq!(
        row.get_value_part(first + length - 2, last.len())?,
        Some(last)
    );
    assert!(!row.is_value_loaded());
    assert_eq!(row.value_bytes()?.unwrap().len(), units << 16);
    assert_eq!(
        tx.select::<_, Vec<u8>>("large", 257u16)?.link_to_value(),
        Some(link)
    );
    assert_eq!(tx.count("large")?, 2);
    Ok(())
}

#[test]
fn memory_replay_byte_limit_does_not_limit_real_direct_links() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for i in 0..4096u16 {
        tx.insert("large", i, i)?;
    }
    let link = tx.insert("large", 4096u16, 4096u16)?.pointer;
    tx.insert("large", 4097u16, vec![0u8; 8 << 20])?;
    tx.commit()?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("large", Some(&[4]))
            .is_err()
    );
    assert_eq!(tx.count("large")?, 4098);
    let row = tx
        .select_direct_replay_net8::<u16, u16>("large", Some(&link))?
        .unwrap();
    assert_eq!(row.row.value()?, Some(4096));
    Ok(())
}

fn check_two_relocations(child: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let key = vec![1u8, 2];
    let other = vec![1u8, 3];
    let mut tx = db.get_transaction()?;
    let original = if child {
        let mut table = tx.insert_table("t", 0, 0)?;
        table.insert(key.clone(), vec![1u8])?;
        table.insert(other.clone(), vec![2u8])?;
        table
            .select_row::<_, Vec<u8>>(key.clone())?
            .link_to_value()
            .unwrap()
    } else {
        let original = tx.insert("t", key.clone(), vec![1u8])?.pointer;
        tx.insert("t", other.clone(), vec![2u8])?;
        original
    };
    tx.commit()?;
    let values = [
        (key.clone(), vec![2u8; 16]),
        (key.clone(), vec![0u8; 31]),
        (other, vec![3u8; 16]),
    ];
    if child {
        let mut table = tx.insert_table("t", 0, 0)?;
        for (k, v) in values {
            table.insert(k, v)?;
        }
    } else {
        for (k, v) in values {
            tx.insert("t", k, v)?;
        }
    }
    tx.commit()?;
    if !child {
        tx = committed_header_reader(&db, tx, "t")?;
    }
    let sub = child.then(|| tx.select_table("t", 0, 0)).transpose()?;
    let selection = match &sub {
        Some(table) => table.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?,
        None => tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?,
    }
    .unwrap();
    // CLR case 10000. Both initial records and the intermediate 16-byte
    // value precede the final value. Only the final pointer is indexed.
    let bytes = selection.row.value_bytes()?.unwrap();
    let (len, entry, address) = if child {
        (298, 154, 237)
    } else {
        (209, 79, 148)
    };
    assert_eq!(bytes.len(), len);
    assert_eq!(&bytes[entry..entry + 7], &[2, 1, 0, 0, 0, 0, address]);
    let (old, current) = match &sub {
        Some(table) => (
            table.select_direct::<Vec<u8>, Vec<u8>>(original)?,
            table.select_row::<_, Vec<u8>>(key)?,
        ),
        None => (
            tx.select_direct::<Vec<u8>, Vec<u8>>("t", original)?,
            tx.select::<_, Vec<u8>>("t", key)?,
        ),
    };
    assert_eq!(old.value()?, Some(vec![1]));
    assert_eq!(current.value()?, Some(vec![0; 31]));
    Ok(())
}

#[test]
fn memory_header_replays_multiple_relocations_in_the_same_batch() -> Result<()> {
    check_two_relocations(false)
}

#[test]
fn nested_memory_header_replays_multiple_relocations_in_the_same_batch() -> Result<()> {
    check_two_relocations(true)
}

fn check_deleted_links(child: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let key = vec![1u8, 2];
    let other = vec![1u8, 3];
    let old = if child {
        let mut table = tx.insert_table("t", 0, 0)?;
        table.insert(key.clone(), 1)?;
        table.insert(other, 2)?;
        table
            .select_row::<_, i32>(key.clone())?
            .link_to_value()
            .unwrap()
    } else {
        let old = tx.insert("t", key.clone(), 1)?.pointer;
        tx.insert("t", other, 2)?;
        old
    };
    tx.commit()?;
    // CLR cases 11000 and 12000. The two-slot branch keeps its size
    // after deletion. Its remaining label moves to the first slot.
    let (entry, surviving, new, length) = if child {
        (160, 152, 214, 202)
    } else {
        (85, 77, 125, 113)
    };
    for refill in [false, true] {
        if child {
            let mut table = tx.insert_table("t", 0, 0)?;
            if refill {
                table.insert(key.clone(), -1)?;
            } else {
                assert!(table.remove_key(key.clone())?);
            }
            table.close_table();
        } else if refill {
            tx.insert("t", key.clone(), -1)?;
        } else {
            assert!(tx.remove_key("t", key.clone())?);
        }
        tx.commit()?;
        if !child {
            tx = committed_header_reader(&db, tx, "t")?;
        }
        let sub = child.then(|| tx.select_table("t", 0, 0)).transpose()?;
        let image = match &sub {
            Some(t) => t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?,
            None => tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?,
        }
        .unwrap();
        let bytes = image.row.value_bytes()?.unwrap();
        let remaining = [3, 1, 0, 0, 0, 0, surviving];
        if refill {
            assert_eq!(bytes.len(), length + 13);
            assert_eq!(&bytes[entry..entry + 7], &[2, 1, 0, 0, 0, 0, new]);
            assert_eq!(&bytes[entry + 7..entry + 14], &remaining);
        } else {
            assert_eq!(bytes.len(), length);
            assert_eq!(&bytes[entry..entry + 7], &remaining);
            assert_eq!(&bytes[entry + 7..entry + 14], &[0; 7]);
        }
        let (original, current) = match &sub {
            Some(t) => (
                t.select_direct::<Vec<u8>, i32>(old)?,
                t.select_row::<_, i32>(key.clone())?,
            ),
            None => (
                tx.select_direct::<Vec<u8>, i32>("t", old)?,
                tx.select::<_, i32>("t", key.clone())?,
            ),
        };
        assert_eq!(original.value()?, Some(1));
        assert_eq!(current.exists(), refill);
        if refill {
            assert_eq!(current.value()?, Some(-1));
            assert_ne!(current.link_to_value(), Some(old));
        }
    }
    Ok(())
}

#[test]
fn memory_header_replays_deletion_before_reinsertion() -> Result<()> {
    check_deleted_links(false)
}

#[test]
fn nested_memory_header_replays_deletion_before_reinsertion() -> Result<()> {
    check_deleted_links(true)
}

fn check_last_memory_key(child: bool, clear: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let key = vec![1u8];
    let link = if child {
        let mut t = tx.insert_table("last", 0, 0)?;
        t.insert(key.clone(), 1)?;
        let link = t
            .select_row::<_, i32>(key.clone())?
            .link_to_value()
            .unwrap();
        t.close_table();
        link
    } else {
        tx.insert("last", key.clone(), 1)?.pointer
    };
    tx.commit()?;
    // Oracle 14999/15999 and 16999/17999. Offset 1 exposes bytes from 12.
    // The empty generation keeps a 7-byte slot, reused on insertion.
    let (slot, end) = if child { (146, 179) } else { (71, 90) };
    for refill in [false, true] {
        if child {
            let mut t = tx.insert_table("last", 0, 0)?;
            if refill {
                t.insert(key.clone(), -1)?;
            } else if clear {
                t.remove_all_keys()?;
            } else {
                assert!(t.remove_key(key.clone())?);
            }
            t.close_table();
        } else if refill {
            tx.insert("last", key.clone(), -1)?;
        } else if clear {
            tx.remove_all_keys("last")?;
        } else {
            assert!(tx.remove_key("last", key.clone())?);
        }
        tx.commit()?;
        if !child {
            tx = committed_header_reader(&db, tx, "last")?;
        }
        let sub = child.then(|| tx.select_table("last", 0, 0)).transpose()?;
        let (image, previous, current) = match &sub {
            Some(t) => {
                assert_eq!(t.count(), usize::from(refill));
                (
                    t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?,
                    t.select_direct::<Vec<u8>, i32>(link)?,
                    t.select_row::<_, i32>(key.clone())?,
                )
            }
            None => {
                assert_eq!(tx.count("last")?, u64::from(refill));
                (
                    tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("last", Some(&[1]))?,
                    tx.select_direct::<Vec<u8>, i32>("last", link)?,
                    tx.select::<_, i32>("last", key.clone())?,
                )
            }
        };
        let image = image.unwrap();
        let bytes = image.row.value_bytes()?.unwrap();
        assert_eq!(bytes.len(), end - 12 + 12 * usize::from(refill));
        assert_eq!(&bytes[slot - 7..slot], &[0, 12, 0, 0, 0, 0, 0]);
        let expected = if refill {
            [1, 1, 0, 0, 0, 0, end as u8]
        } else {
            [0; 7]
        };
        assert_eq!(&bytes[slot..slot + 7], &expected);
        assert_eq!(previous.value()?, Some(1));
        assert_eq!(current.exists(), refill);
        if refill {
            assert_eq!(current.value()?, Some(-1));
            assert_ne!(current.link_to_value(), Some(link));
        }
    }
    Ok(())
}

#[test]
fn memory_header_reuses_empty_leaf_after_last_key() -> Result<()> {
    check_last_memory_key(false, false)
}

#[test]
fn nested_memory_header_reuses_empty_leaf_after_last_key() -> Result<()> {
    check_last_memory_key(true, false)
}

#[test]
fn memory_clear_reuses_a_single_slot_and_preserves_old_links() -> Result<()> {
    check_last_memory_key(false, true)?;
    check_last_memory_key(true, true)
}

fn check_branch_clear(child: bool) -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let keys = [vec![1u8, 2], vec![1u8, 3]];
    let mut old = None;
    for (pass, sign) in [1, 0, 0, -1].into_iter().enumerate() {
        if child {
            let mut t = tx.insert_table("v", 0, 0)?;
            if sign == 0 {
                t.remove_all_keys()?;
            } else {
                for (i, key) in keys.iter().enumerate() {
                    t.insert(key.clone(), sign * (i as i32 + 1))?;
                }
            }
            t.close_table();
        } else if sign == 0 {
            tx.remove_all_keys("v")?;
        } else {
            for (i, key) in keys.iter().enumerate() {
                tx.insert("v", key.clone(), sign * (i as i32 + 1))?;
            }
        }
        if pass == 1 {
            tx.rollback()
        } else {
            tx.commit()?
        }
        if !child {
            tx = committed_header_reader(&db, tx, "v")?;
        }
        let sub = child.then(|| tx.select_table("v", 0, 0)).transpose()?;
        let (row, first) = match &sub {
            Some(t) => (
                t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?,
                t.select_row::<_, i32>(keys[0].clone())?,
            ),
            None => (
                tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))?,
                tx.select::<_, i32>("v", keys[0].clone())?,
            ),
        };
        let row = row.unwrap();
        let bytes = row.row.value_bytes()?.unwrap();
        // Oracle 16000 and 17000. The former child stays at its old
        // location after RemoveAll. The next collision creates a new one.
        let (branch, root, end) = if child {
            (165, 186, 214)
        } else {
            (90, 111, 125)
        };
        let offset = branch - 12;
        if pass == 0 {
            old = Some((first.link_to_value().unwrap(), bytes.to_vec()));
        }
        let (link, initial) = old.as_ref().unwrap();
        assert_eq!(&bytes[offset..offset + 21], &initial[offset..offset + 21]);
        let previous = match &sub {
            Some(t) => t.select_direct::<Vec<u8>, i32>(*link)?,
            None => tx.select_direct::<Vec<u8>, i32>("v", *link)?,
        };
        assert_eq!(previous.value()?, Some(1));
        if pass < 2 {
            assert_eq!(bytes, initial);
            assert_eq!(first.value()?, Some(1));
        } else if pass == 2 {
            assert_eq!(bytes.len(), end - 12);
            assert_eq!(&bytes[root - 5..root + 2], &[0; 7]);
            assert!(!first.exists());
        } else {
            assert_eq!(bytes.len(), end - 12 + 47);
            assert_eq!(
                &bytes[root - 5..root + 2],
                &[1, 0, 0, 0, 0, 0, (end + 26) as u8]
            );
            assert_eq!(first.value()?, Some(-1));
            assert_ne!(first.link_to_value(), Some(*link));
        }
    }
    Ok(())
}

#[test]
fn memory_clear_detaches_branches_without_rewriting_old_bytes() -> Result<()> {
    check_branch_clear(false)
}

#[test]
fn nested_memory_clear_detaches_branches_without_rewriting_old_bytes() -> Result<()> {
    check_branch_clear(true)
}

#[test]
fn memory_clear_over_256_rows_keeps_clr_layout_and_regular_links() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for i in 0..256u16 {
        tx.insert("v", i, i)?;
    }
    let link = tx.insert("v", 256u16, 256u16)?.pointer;
    tx.commit()?;
    tx.remove_all_keys("v")?;
    tx.rollback();
    tx = committed_header_reader(&db, tx, "v")?;
    assert_eq!(tx.count("v")?, 257);
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))?
            .is_some()
    );
    tx.remove_all_keys("v")?;
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "v")?;
    assert_eq!(tx.count("v")?, 0);
    for pass in 0..2 {
        assert!(
            tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))?
                .is_some()
        );
        tx.insert("v", 256u16, pass)?;
        tx.commit()?;
        assert_eq!(tx.select::<_, i32>("v", 256u16)?.value()?, Some(pass));
        tx.remove_all_keys("v")?;
        tx.commit()?;
        tx = committed_header_reader(&db, tx, "v")?;
    }
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))?
            .is_some()
    );
    assert_eq!(tx.select_direct::<u16, u16>("v", link)?.value()?, Some(256));
    Ok(())
}

#[test]
fn memory_clear_replays_moved_removed_and_reserved_rows() -> Result<()> {
    for child in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        for pass in 0..4 {
            if child {
                let mut t = tx.insert_table("v", 0, 0)?;
                if pass % 2 == 0 {
                    for i in 0..300u16 {
                        t.insert(i, vec![1u8])?;
                    }
                    t.insert(2u16, vec![9u8; 100])?;
                    t.insert(2u16, vec![8u8; 3])?;
                    assert!(t.remove_key(1u16)?);
                } else {
                    t.remove_all_keys()?;
                }
                t.close_table();
            } else if pass % 2 == 0 {
                for i in 0..300u16 {
                    tx.insert("v", i, vec![1u8])?;
                }
                tx.insert("v", 2u16, vec![9u8; 100])?;
                tx.insert("v", 2u16, vec![8u8; 3])?;
                assert!(tx.remove_key("v", 1u16)?);
            } else {
                tx.remove_all_keys("v")?;
            }
            tx.commit()?;
            if !child {
                tx = committed_header_reader(&db, tx, "v")?;
            }
            let row = if child {
                let t = tx.select_table("v", 0, 0)?;
                t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
            } else {
                tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))?
            };
            assert!(row.unwrap().row.value_bytes()?.is_some());
        }
    }
    Ok(())
}

#[test]
fn memory_clear_counts_once_alongside_individual_removals() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for i in 0..600u16 {
        tx.insert("t", i, i)?;
    }
    tx.commit()?;
    // Alternate direction to force 255 two-element runs.
    for i in (0..255u16).flat_map(|i| [i, 599 - i]) {
        assert!(tx.remove_key("t", i)?);
    }
    tx.remove_all_keys("t")?;
    tx.insert("t", 1, 123)?;
    tx.commit()?;
    assert!(tx.remove_key("t", 1)?);
    tx.rollback();
    tx = committed_header_reader(&db, tx, "t")?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
            .is_some()
    );
    assert!(tx.remove_key("t", 1)?);
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "t")?;
    assert_eq!(tx.count("t")?, 0);
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
            .is_some()
    );
    Ok(())
}

#[test]
fn memory_clear_never_classifies_an_opaque_block_as_a_row() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let bytes = [0u8, 0, 1, 0, 0, 0, 1, 17, 18];
    let ptr = block_pointer(tx.insert_data_block("v", &bytes[..])?);
    tx.insert("v", 2u8, 3u8)?;
    tx.commit()?;
    tx.remove_all_keys("v")?;
    tx.commit()?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))
            .is_err()
    );
    assert_eq!(tx.select_direct::<u8, u8>("v", ptr)?.value()?, Some(18));
    Ok(())
}

#[test]
fn removal_history_crosses_a_sealed_block_and_preserves_links_after_rollback() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for i in 0..513u16 {
        tx.insert("t", i, i)?;
    }
    let last = tx.insert("t", 513u16, 513u16)?.pointer;
    tx.commit()?;
    for i in (0..256u16).flat_map(|i| [i, 512 - i]) {
        assert!(tx.remove_key("t", i)?);
    }
    tx.commit()?;
    assert!(tx.remove_key("t", 256u16)?);
    tx.rollback();
    tx = committed_header_reader(&db, tx, "t")?;
    assert_eq!(tx.count("t")?, 2);
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
            .is_some()
    );
    assert!(tx.remove_key("t", 256u16)?);
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "t")?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
            .is_some()
    );
    assert_eq!(tx.count("t")?, 1);
    assert_eq!(tx.select_direct::<u16, u16>("t", last)?.value()?, Some(513));
    Ok(())
}

#[test]
fn reverse_deletes_retain_old_links_through_partial_reinsertion() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let old = tx.insert("v", 0u16, 42)?.pointer;
    for i in 1..5000u16 {
        tx.insert("v", i, 42)?;
    }
    tx.commit()?;
    for i in (0..5000u16).rev() {
        assert!(tx.remove_key("v", i)?);
        if i >= 2500 {
            tx.insert("v", i, i32::from(i))?;
        }
    }
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "v")?;
    assert_eq!(tx.count("v")?, 2500);
    assert_eq!(tx.select_direct::<u16, i32>("v", old)?.value()?, Some(42));
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("v", Some(&[1]))?
            .is_some()
    );
    assert_eq!(tx.select::<_, i32>("v", 2500u16)?.value()?, Some(2500));
    Ok(())
}

#[test]
fn nested_append_replays_gaps_and_borrows_a_large_record() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for pass in 0..3 {
        let mut t = tx.insert_table("rows", 0, 0)?;
        if pass > 0 {
            t.technical_set_table_overwrite_is_not_allowed();
        }
        if pass == 2 {
            t.insert(0u16, vec![7u8; 1 << 20])?;
        } else {
            for i in 0..1024u16 {
                if pass == 0 || i % 3 != 2 {
                    t.insert(i, vec![i as u8; if pass == 0 { 20 } else { 3 }])?;
                }
            }
        }
        t.close_table();
        tx.commit()?;
        let t = tx.select_table("rows", 0, 0)?;
        let probe = t.select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]));
        if pass == 2 {
            let row = probe?.unwrap().row;
            assert!(row.get_value_part(0, 3)?.is_some());
            assert!(!row.is_value_loaded());
            assert_eq!(
                t.select_row::<_, Vec<u8>>(0u16)?.get_value_part(10, 2)?,
                Some(vec![7, 7])
            );
        } else {
            assert!(probe?.unwrap().row.value_bytes()?.is_some());
        }
    }
    Ok(())
}

#[test]
fn logical_clear_replays_a_large_batch_of_relocated_values() -> Result<()> {
    for child in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        let mut original = None;
        for length in [1, 16, 31, 0] {
            if child {
                let mut t = tx.insert_table("rows", 0, 0)?;
                if length == 0 {
                    t.remove_all_keys()?;
                } else {
                    for i in 0..600u16 {
                        t.insert(i, vec![i as u8; length])?;
                    }
                    if length == 1 {
                        original = t.select_row::<_, Vec<u8>>(44u16)?.link_to_value();
                    }
                }
                t.close_table();
            } else if length == 0 {
                tx.remove_all_keys("rows")?;
            } else {
                for i in 0..600u16 {
                    let link = tx.insert("rows", i, vec![i as u8; length])?.pointer;
                    if i == 44 && length == 1 {
                        original = Some(link);
                    }
                }
            }
            tx.commit()?;
            if !child {
                tx = committed_header_reader(&db, tx, "rows")?;
            }
            let decoded = if child {
                tx.select_table("rows", 0, 0)?
                    .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(Some(&[1]))?
            } else {
                tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("rows", Some(&[1]))?
            };
            assert!(decoded.unwrap().row.value_bytes()?.is_some());
            assert_eq!(
                tx.select_direct::<u16, Vec<u8>>("rows", original.unwrap())?
                    .value()?,
                Some(vec![44])
            );
        }
    }
    Ok(())
}

#[test]
fn memory_relocation_limit_and_rollback_preserve_the_live_index() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.technical_set_table_overwrite_is_not_allowed("t")?;
    for i in 0..=8192 {
        tx.insert("t", 0i32, i)?;
    }
    tx.commit()?;
    tx = committed_header_reader(&db, tx, "t")?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
            .is_some()
    );
    let last = tx.insert("t", 0i32, 8193)?.pointer;
    tx.commit()?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))
            .is_err()
    );
    tx.insert("t", 0i32, 8194)?;
    tx.rollback();
    assert_eq!(tx.select::<_, i32>("t", 0i32)?.value()?, Some(8193));
    assert_eq!(
        tx.select_direct::<i32, i32>("t", last)?.value()?,
        Some(8193)
    );
    Ok(())
}

#[test]
fn append_only_memory_replays_saved_nodes_without_moving_native_records() -> Result<()> {
    // The branch under label 1 is opened twice. The CLR writes three
    // slots instead of four when overwrites are already disabled.
    let keys = [[1u8, 1], [2, 1], [1, 2], [2, 2], [1, 3], [2, 3]];
    let db = DBreezeEngine::memory()?;
    for (name, step, disable, expected) in [
        ("single", 6, 0, 240),
        ("both", 5, 0, 261),
        ("later", 5, 1, 268),
    ] {
        let mut links = Vec::new();
        for (batch, part) in keys.chunks(step).enumerate() {
            let mut tx = db.get_transaction()?;
            if batch == disable {
                tx.technical_set_table_overwrite_is_not_allowed(name)?;
            }
            for key in part {
                let value = links.len() as i32 + 1;
                links.push(tx.insert(name, key.to_vec(), value)?.pointer);
            }
            tx.commit()?;
        }
        let tx = db.get_transaction()?;
        for _ in 0..2 {
            let image = tx
                .select_direct_replay_net8::<Vec<u8>, Vec<u8>>(name, Some(&[4]))?
                .unwrap()
                .row;
            assert_eq!(image.key_net8()?.unwrap().len(), expected, "{name}");
        }
        for (i, link) in links.into_iter().enumerate() {
            let row = tx.select_direct::<Vec<u8>, i32>(name, link)?;
            assert_eq!(row.value()?, Some(i as i32 + 1));
            assert_eq!(row.key_net8()?.unwrap(), keys[i]);
        }
    }
    Ok(())
}

#[test]
fn append_only_memory_zero_link_uses_the_exact_number_of_labels() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for count in [31u8, 32, 33, 37, 38, 39, 63, 64, 65, 128, 255] {
        let name = format!("n{count}");
        let mut tx = db.get_transaction()?;
        tx.technical_set_table_overwrite_is_not_allowed(&name)?;
        for i in 1..=count {
            tx.insert(&name, vec![i], i32::from(i))?;
        }
        tx.commit()?;
        let read = tx.select_direct_replay_net8::<Vec<u8>, i32>(&name, Some(&[0]));
        // A 267-byte range fits in 7 + 7*n bytes starting at n=38.
        if count >= 38 {
            assert!(read?.is_none());
        } else {
            assert_eq!(
                FieldError::from_io(&read.err().unwrap()),
                Some(FieldError::ArgumentOutOfRange)
            );
        }
    }
    Ok(())
}

#[test]
fn memory_header_does_not_guess_unknown_node_positions() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", vec![1u8, 2], 2)?;
    tx.insert("t", vec![1u8, 3], 3)?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[4]))
            .is_err()
    );
    tx.commit()?;
    tx.insert("t", vec![2u8], 4)?;
    tx.commit()?;
    tx.remove_key("t", vec![1u8, 2])?;
    tx.commit()?;
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[4]))?
            .is_some()
    );
    // An abandoned append leaves an unknown gap in the CLR image.
    tx.insert("t", vec![9u8], 9)?;
    tx.rollback();
    assert!(
        tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[4]))
            .is_err()
    );
    assert_eq!(tx.count("t")?, 2);
    Ok(())
}

#[test]
fn memory_header_uses_committed_count_and_can_cross_into_the_first_record() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let check = |tx: &dbreeze::Transaction<'_>, expected: &[u8]| -> Result<()> {
        assert!(
            tx.select_direct::<Vec<u8>, Vec<u8>>("main", 8u64.to_be_bytes())
                .is_err()
        );
        let row = tx
            .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("main", Some(&[8]))?
            .unwrap()
            .row;
        assert_eq!(row.key_net8()?, Some(Vec::new()));
        assert_eq!(
            row.get_value_part(0, expected.len() + 1)?.as_deref(),
            Some(expected)
        );
        assert_eq!(row.value_bytes()?, Some(expected));
        Ok(())
    };
    tx.insert("main", vec![1u8], 1)?;
    check(&tx, b"")?;
    tx.commit()?;
    check(&tx, b"d")?;
    tx.insert("main", vec![2u8], 2)?;
    check(&tx, b"d")?;
    tx.rollback();
    check(&tx, b"d")?;
    for i in 2..=64 {
        tx.insert("main", vec![i as u8], i)?;
    }
    tx.commit()?;
    let mut expected = b"dbreeze.tiesky.com".to_vec();
    expected.resize(49, 0);
    expected.extend_from_slice(&[0, 0, 1, 0, 0, 0, 4, 1, 128, 0, 0, 1, 0, 0, 1]);
    check(&tx, &expected)?;
    tx.remove_key("main", vec![2u8])?;
    check(&tx, &expected)?;
    tx.commit()?;
    check(&tx, &expected[..63])?;
    Ok(())
}
