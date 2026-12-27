use dbreeze::{DBreezeEngine, Result};
use std::path::PathBuf;
fn folder(tag: &str) -> PathBuf {
    PathBuf::from(".artifacts/test").join(format!(
        "part-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
#[test]
fn overlapping_partials_survive_reopen_and_rollback() -> Result<()> {
    for disk in [false, true] {
        let path = folder("overlap");
        let engine = if disk {
            DBreezeEngine::open(&path)?
        } else {
            DBreezeEngine::memory()?
        };
        let seed = vec![7u8; 131_072];
        let mut tx = engine.get_transaction()?;
        let top = tx.insert("items", 1, &seed[..])?.pointer;
        let sub = tx
            .insert_table("items", 2, 0)?
            .insert_or_skip(3, &seed[..], false)?
            .pointer;
        tx.commit()?;
        let mut expected = seed.clone();
        let mut state = 12345u32;
        for (i, (start, n)) in [
            (4090usize, 12),
            (4108, 9),
            (4080, 60),
            (4094, 4),
            (4103, 20),
            (4096, 0),
            (0, 1),
            (131071, 1),
        ]
        .into_iter()
        .chain((0..256).map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (4000 + state as usize % 1024, (state >> 16) as usize % 113)
        }))
        .enumerate()
        {
            let bytes = vec![i as u8; n];
            expected[start..start + n].copy_from_slice(&bytes);
            let one = tx.insert_part("items", 1, bytes.as_slice(), start as u32)?;
            assert!(one.was_updated);
            assert_eq!(one.pointer, top);
            let mut child = tx.insert_table("items", 2, 0)?;
            let two = child.insert_part_with_status(3, bytes.as_slice(), start as u32)?;
            assert!(two.was_updated);
            assert_eq!(two.pointer, sub);
            if i % 17 == 0 {
                assert_eq!(
                    child.select::<Vec<u8>>(3)?.as_deref(),
                    Some(expected.as_slice())
                );
                assert_eq!(
                    tx.select_direct::<i32, Vec<u8>>("items", top)?
                        .value_bytes()?,
                    Some(expected.as_slice())
                );
            }
        }
        tx.commit()?;
        tx.insert_part("items", 1, "discard", 4)?;
        tx.insert_table("items", 2, 0)?
            .insert_part(3, "discard", 3)?;
        tx.rollback();
        drop(tx);
        let reopened = if disk {
            drop(engine);
            DBreezeEngine::open(&path)?
        } else {
            engine
        };
        let tx = reopened.get_transaction()?;
        assert_eq!(
            tx.select::<_, Vec<u8>>("items", 1)?.value_bytes()?,
            Some(expected.as_slice())
        );
        assert_eq!(
            tx.select_table("items", 2, 0)?.select::<Vec<u8>>(3)?,
            Some(expected)
        );
    }
    Ok(())
}
#[test]
fn full_replacements_and_slot_headers_consume_prior_fragments() -> Result<()> {
    let db = DBreezeEngine::open(folder("headers"))?;
    let mut tx = db.get_transaction()?;
    tx.insert("t", 1, vec![0u8; 192])?;
    tx.insert("t", 2, vec![9u8; 5000])?;
    tx.insert_null("t", 3)?;
    tx.commit()?;
    // The slot first contains several partial edits, then a root patch.
    for i in [3, 20, 45] {
        tx.insert_part("t", 1, vec![0u8; 6], i)?;
    }
    tx.insert_part("t", 1, "suffix", 130)?;
    tx.insert_table("t", 1, 0)?.insert(1, 7_i32)?;
    tx.insert_part("t", 2, "small", 427)?;
    tx.insert("t", 2, vec![1u8; 4300])?;
    tx.insert_part("t", 2, "second", 100)?;
    tx.insert_part("t", 2, "end", 4390)?;
    tx.insert_part("t", 3, Vec::<u8>::new(), 0)?;
    tx.commit()?;
    assert_eq!(tx.select_table("t", 1, 0)?.select::<i32>(1)?, Some(7));
    assert_eq!(
        tx.select::<_, Vec<u8>>("t", 1)?
            .get_value_part(130, 6)?
            .unwrap(),
        b"suffix"
    );
    let mut expected = vec![1u8; 4300];
    expected[100..106].copy_from_slice(b"second");
    expected.resize(4390, 0);
    expected.extend_from_slice(b"end");
    assert_eq!(tx.select::<_, Vec<u8>>("t", 2)?.value()?, Some(expected));
    assert_eq!(tx.select::<_, Vec<u8>>("t", 3)?.value()?, Some(vec![]));
    tx.insert_table("t", 1, 0)?.insert(2, 8_i32)?;
    tx.insert_part("t", 1, "abc", 129)?;
    tx.insert("t", 1, "new")?;
    tx.commit()?;
    assert_eq!(tx.select::<_, String>("t", 1)?.value()?.unwrap(), "new");
    Ok(())
}
#[test]
fn pinned_reader_retains_the_original_pages_across_partial_commit() -> Result<()> {
    let db = DBreezeEngine::open(folder("pin"))?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("t", 1, vec![1u8; 64 * 1024])?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let old = tx.select::<_, Vec<u8>>("t", 1)?.pin_snapshot();
    let live = tx.select::<_, Vec<u8>>("t", 1)?;
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut w = db.get_transaction()?;
            for start in [4077, 4088, 4100, 8190, 36012] {
                w.insert_part("t", 1, vec![2u8; 41], start)?;
            }
            w.commit()
        })
        .join()
        .unwrap()
    })?;
    assert_eq!(old.value()?.unwrap(), vec![1u8; 64 * 1024]);
    assert_eq!(live.get_value_part(4077, 64)?.unwrap(), vec![2u8; 64]);
    assert_eq!(live.get_value_part(8190, 41)?.unwrap(), vec![2u8; 41]);
    Ok(())
}

#[test]
fn disabled_overwrites_relocate_full_and_partial_updates() -> Result<()> {
    for db in [
        DBreezeEngine::memory()?,
        DBreezeEngine::open(folder("append"))?,
    ] {
        let mut tx = db.get_transaction()?;
        let mut prior = [[0u8; 8]; 6];
        for key in 0..3 {
            if key == 2 {
                tx.insert("t", key, vec![4u8; 24])?;
            }
            prior[key as usize] = tx.insert("t", key, "abcd")?.pointer;
            let mut child = tx.insert_table("t", 9, 0)?;
            if key == 2 {
                child.insert(key, vec![4u8; 24])?;
            }
            prior[key as usize + 3] = child.insert_or_skip(key, "abcd", false)?.pointer;
        }
        tx.commit()?;
        tx.technical_set_table_overwrite_is_not_allowed("t")?;
        let changed = tx.insert_part("t", 0, "B", 1)?;
        assert!(changed.was_updated);
        assert_ne!(changed.pointer, prior[0]);
        assert_ne!(tx.insert("t", 1, "aBcd")?.pointer, prior[1]);
        assert_ne!(tx.insert_part("t", 2, "x", 9)?.pointer, prior[2]);
        {
            let mut t = tx.insert_table("t", 9, 0)?;
            t.technical_set_table_overwrite_is_not_allowed();
            let changed = t.insert_part(0, "B", 1)?;
            assert!(changed.was_updated);
            assert_ne!(changed.pointer, prior[3]);
            assert_ne!(t.insert_or_skip(1, "aBcd", false)?.pointer, prior[4]);
            assert_ne!(t.insert_part(2, "x", 9)?.pointer, prior[5]);
        }
        tx.commit()?;
        let t = tx.select_table("t", 9, 0)?;
        for (i, expected) in [b"aBcd".as_slice(), b"aBcd", b"abcd\0\0\0\0\0x"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                tx.select::<_, Vec<u8>>("t", i as i32)?.value_bytes()?,
                Some(expected)
            );
            assert_eq!(t.select::<Vec<u8>>(i as i32)?.as_deref(), Some(expected));
            assert_eq!(
                tx.select_direct::<i32, Vec<u8>>("t", prior[i])?
                    .value_bytes()?,
                Some(b"abcd".as_slice())
            );
            assert_eq!(
                t.select_direct::<i32, Vec<u8>>(prior[i + 3])?
                    .value_bytes()?,
                Some(b"abcd".as_slice())
            );
        }
    }
    Ok(())
}
