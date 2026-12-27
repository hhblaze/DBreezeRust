use dbreeze::{
    DBreezeEngine, Result, Scan, Transaction,
    exceptions::{DBreezeErrorCode, DBreezeException},
};
use std::path::PathBuf;

fn database(disk: bool) -> Result<DBreezeEngine> {
    if !disk {
        return DBreezeEngine::memory();
    }
    let mut path = PathBuf::from(".artifacts/merge-tests");
    path.push(format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    DBreezeEngine::open(path)
}

#[test]
fn all_heap_sizes_keep_the_first_source_on_ties_in_both_directions() -> Result<()> {
    for disk in [false, true] {
        let db = database(disk)?;
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["bucket/*"])?;
        let names = (0..65)
            .map(|i| format!("bucket/{}", (i * 17) % 65))
            .collect::<Vec<_>>();
        let mut all = vec![];
        for (i, name) in names.iter().enumerate() {
            // Uneven source lengths and shared extrema.
            for k in -7i32..=7 {
                if k.abs() == 7 || ((k + 7) as usize + i).is_multiple_of(i % 4 + 1) {
                    t.insert(name, k, i as i32)?;
                    all.push((k, i));
                }
            }
        }
        t.commit()?;
        for size in [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 64, 65] {
            let mut list = names[..size].iter().map(String::as_str).collect::<Vec<_>>();
            list.push("bucket/missing");
            if size > 0 {
                list.push(&names[0])
            }
            for backward in [false, true] {
                let mut expected = all
                    .iter()
                    .copied()
                    .filter(|&(_, i)| i < size)
                    .collect::<Vec<_>>();
                expected.sort_by_key(|&(k, i)| (if backward { -k } else { k }, i));
                let q = if backward {
                    Scan::default().backward()
                } else {
                    Scan::default()
                };
                let mut merged = t.multi_scan::<i32, i32>(&list, q)?;
                for (key, index) in expected {
                    let r = merged.next().unwrap()?;
                    assert_eq!(r.key, key);
                    assert_eq!(r.table_name.as_deref(), Some(names[index].as_str()));
                    assert_eq!(r.value()?, Some(index as i32));
                }
                assert!(merged.next().is_none() && merged.next().is_none());
            }
        }
    }
    Ok(())
}

#[test]
fn typed_order_and_width_errors_use_the_decoded_key() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["m*"])?;
    t.insert("malformed", [0xc2u8], 1)?;
    t.insert("matching", "�", 2)?;
    t.insert("middle", "€", 3)?;
    t.insert("mixed", "a", 4)?;
    t.insert("mixed", "bb", 5)?;
    t.commit()?;
    for backward in [false, true] {
        let q = if backward {
            Scan::default().backward()
        } else {
            Scan::default()
        };
        let rows = t
            .multi_scan::<String, i32>(&["malformed", "matching", "middle"], q.clone())?
            .map(|r| r?.value())
            .collect::<Result<Vec<_>>>()?;
        let expected = if backward { [1, 2, 3] } else { [3, 1, 2] };
        assert_eq!(rows, expected.map(Some));
        let mut it = t.multi_scan::<String, i32>(&["mixed"], q)?;
        assert_eq!(it.next().unwrap()?.key, if backward { "bb" } else { "a" });
        assert_width_error(it.next().unwrap().err().unwrap());
        assert!(it.next().is_none());
    }
    let mut raw = t.multi_scan::<Vec<u8>, i32>(&["malformed", "matching"], Scan::default())?;
    assert_width_error(raw.next().unwrap().err().unwrap());
    Ok(())
}
fn assert_width_error(e: std::io::Error) {
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::DifferentKeySizes
    );
    assert_eq!(e.to_string(), "Keys in tables have different sizes!");
}

#[test]
fn merge_keeps_eager_cache_and_pinned_short_values_across_commits() -> Result<()> {
    for disk in [false, true] {
        let db = database(disk)?;
        let mut seed = db.get_transaction()?;
        seed.insert("numbers", 7, 11)?;
        seed.commit()?;
        drop(seed);
        let t = db.get_transaction()?;
        fn first<'a>(tx: &'a Transaction<'_>, q: Scan) -> Result<dbreeze::Row<'a, i32, i32>> {
            tx.multi_scan::<i32, i32>(&["numbers"], q)?.next().unwrap()
        }
        let plain = first(&t, Scan::default())?;
        let eager = first(&t, Scan::default().eager())?;
        let fixed = first(&t, Scan::default().pin_snapshot())?;
        assert!(!plain.is_value_loaded() && eager.is_value_loaded() && !fixed.is_value_loaded());
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut w = db.get_transaction()?;
                w.insert("numbers", 7, 22)?;
                w.commit()
            })
            .join()
            .unwrap()
        })?;
        assert_eq!(plain.value()?, Some(22));
        assert_eq!(fixed.value()?, Some(11));
        assert_eq!(eager.value()?, Some(11));
    }
    Ok(())
}

#[test]
fn different_mantissas_that_decode_to_one_use_source_order() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.synchronize_tables(&["key/*"])?;
    t.insert("key/f32a", [0xad_u8, 0x98, 0x96, 0x80], 1)?;
    t.insert("key/f32b", 1f32, 2)?;
    t.insert("key/f64a", [0x81_u8, 0x44, 0, 0, 0, 0, 0, 0, 1], 1)?;
    t.insert("key/f64b", 1f64, 2)?;
    t.commit()?;
    for q in [Scan::default(), Scan::default().backward()] {
        for expected in [[1, 2], [2, 1]] {
            macro_rules! order {
                ($k:ty,$a:literal,$b:literal) => {{
                    let names = if expected[0] == 1 { [$a, $b] } else { [$b, $a] };
                    let mut merged = t.multi_scan::<$k, i32>(&names, q.clone())?;
                    for v in expected {
                        let r = merged.next().unwrap()?;
                        assert_eq!(r.key, 1.0);
                        assert_eq!(r.value()?, Some(v));
                    }
                    assert!(merged.next().is_none());
                }};
            }
            order!(f32, "key/f32a", "key/f32b");
            order!(f64, "key/f64a", "key/f64b");
        }
    }
    Ok(())
}

#[test]
fn cursor_failure_stops_the_whole_merge() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["r*"])?;
    t.insert("r1", 1_i32, 1)?;
    t.insert("r2", vec![0xffu8], 2)?;
    t.commit()?;
    // Priming every cursor decodes its first key before yielding anything.
    let mut merged = t.multi_scan::<i32, i32>(&["r1", "r2"], Scan::default())?;
    assert_eq!(
        merged.next().unwrap().err().unwrap().to_string(),
        "incorrect field width"
    );
    assert!(merged.next().is_none());
    Ok(())
}

#[test]
fn empty_start_obeys_direction_inclusion_and_skip_in_main_and_nested_tables() -> Result<()> {
    for disk in [false, true] {
        let db = database(disk)?;
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["keys", "empty", "parent"])?;
        for (i, key) in ["", "a", "b", "c", "d"].into_iter().enumerate() {
            t.insert("keys", key, i as i32)?;
            t.insert_table("parent", 1, 0)?.insert(key, i as i32)?;
        }
        t.insert("empty", "k", 2)?;
        t.remove_key("empty", "k")?;
        t.commit()?;
        let child = t.select_table("parent", 1, 0)?;
        let absent = t.select_table("parent", 1, 1)?;
        for backward in [false, true] {
            for inclusive in [false, true] {
                for skip in [0, 1, 3, 4, usize::MAX] {
                    let mut q = Scan::default();
                    if backward {
                        q = q.backward();
                    }
                    let start = q.start("", inclusive)?.skip(skip);
                    let expected = ["", "a", "b", "c", "d"]
                        .into_iter()
                        .filter(|k| if k.is_empty() { inclusive } else { !backward })
                        .skip(skip)
                        .collect::<Vec<_>>();
                    for rows in [
                        t.scan::<String, i32>("keys", start.clone())?,
                        child.scan(start.clone()),
                    ] {
                        assert_eq!(
                            rows.map(|r| r.map(|r| r.key)).collect::<Result<Vec<_>>>()?,
                            expected
                        );
                    }
                    for mut rows in [
                        t.scan::<String, i32>("empty", start.clone())?,
                        t.scan("missing", start.clone())?,
                        absent.scan(start),
                    ] {
                        assert!(rows.next().is_none());
                    }
                }
            }
        }
        assert!(
            t.scan::<String, i32>("keys", Scan::default().prefix("")?)?
                .next()
                .is_none()
        );
    }
    Ok(())
}

#[test]
fn low_level_start_from_accepts_empty_keys() -> Result<()> {
    use dbreeze::{
        Configuration,
        liana_trie::{
            LTrie, LTrieRootNode,
            iterations::{Backward, Forward},
        },
        storage::{StorageLayer, TrieSettings},
    };
    let t = LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?;
    let root = LTrieRootNode::new(&t);
    let forwards = Forward::new(&root, true);
    let backwards = Backward::new(&root, true);
    assert!(forwards.start_from(&[], true, false)?.next().is_none());
    assert!(backwards.skip_from(&[], 1, false)?.next().is_none());
    assert!(
        forwards
            .from_to(&[], &[1], true, true, false)?
            .next()
            .is_none()
    );
    Ok(())
}

#[test]
fn decimal_comparison_normalizes_discarded_digits_but_preserves_signed_zero() -> Result<()> {
    use dbreeze::data_types::{Decimal, DecimalBits};
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.synchronize_tables(&["dec/*"])?;
    let number = |coefficient| Decimal {
        coefficient,
        scale: 0,
    };
    t.insert(
        "dec/raw",
        [
            0xdeu8, 3, 0x3b, 0x2e, 0x3c, 0x9f, 0xd0, 0x80, 0x3c, 0xe8, 0, 0, 1, 0, 1,
        ],
        11,
    )?;
    t.insert("dec/one", number(1), 12)?;
    t.insert("dec/minus", DecimalBits([0, 0, 0, 1 << 31]), 21)?;
    t.insert("dec/plus", number(0), 22)?;
    t.commit()?;
    for (q, order) in [
        (Scan::default(), [21, 22]),
        (Scan::default().backward(), [22, 21]),
    ] {
        for (pair, expected) in [
            (["dec/raw", "dec/one"], [11, 12]),
            (["dec/one", "dec/raw"], [12, 11]),
            (["dec/plus", "dec/minus"], order),
            (["dec/minus", "dec/plus"], order),
        ] {
            let mut plain = t.multi_scan::<Decimal, i32>(&pair, q.clone())?;
            let mut bits = t.multi_scan::<DecimalBits, i32>(&pair, q.clone())?;
            for n in expected {
                let p = plain.next().unwrap()?;
                let b = bits.next().unwrap()?;
                assert_eq!(p.value()?, Some(n));
                assert_eq!(b.value()?, Some(n));
                assert_eq!(p.key, number(i128::from(n < 20)));
                assert_eq!(b.key.0[3] >> 31, u32::from(n == 21));
            }
        }
    }
    Ok(())
}

#[test]
fn unstarted_scan_opens_by_name_and_does_not_hold_a_scheme_reservation() -> Result<()> {
    for disk in [false, true] {
        let db = database(disk)?;
        {
            let mut writer = db.get_transaction()?;
            writer.insert("before", 1, 101)?;
            writer.commit()?;
        }
        let reader = db.get_transaction()?;
        let mut old = reader.select_forward::<i32, i32>("before")?;
        let mut new = reader.select_forward::<i32, i32>("after")?;
        let mut merged = reader.multi_scan::<i32, i32>(&["before", "after"], Scan::default())?;
        let mut pinned = reader.scan::<i32, i32>("after", Scan::default().pin_snapshot())?;
        db.scheme().rename_table("before", "after")?;
        assert!(pinned.next().is_none());
        assert!(old.next().is_none());
        assert_eq!(new.next().unwrap()?.value()?, Some(101));
        let row = merged.next().unwrap()?;
        assert_eq!(row.table_name.as_deref(), Some("after"));
        assert_eq!(row.value()?, Some(101));
        assert!(merged.next().is_none());
        assert_eq!(
            db.scheme().delete_table("after").unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let mut invalid = reader.select_forward::<i32, i32>("")?;
        assert!(invalid.next().unwrap().is_err());
        assert!(invalid.next().is_none());
    }
    Ok(())
}
