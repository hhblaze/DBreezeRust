//! Ordered keys in the DLL are decimal representations of limited
//! precision. Compare both the actual bytes and the decoded IEEE bits.
use dbreeze::{
    DBreezeEngine, Result, Scan, Transaction,
    data_types::{Decimal, DecimalBits},
    utils::BytesProcessing,
};
fn d(coefficient: i128, scale: u8) -> Decimal {
    Decimal { coefficient, scale }
}

#[test]
fn rejected_nonfinite_fields_preserve_earlier_and_later_writes() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("numbers", 1, 23)?;
    for f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for result in [
            tx.insert("numbers", f, 1),
            tx.insert("numbers", 2f32, Some(f)),
        ] {
            assert_eq!(
                FieldError::from_io(&result.unwrap_err()),
                Some(FieldError::ArgumentOutOfRange)
            );
        }
        for result in [
            tx.insert("numbers", f64::from(f), 1),
            tx.insert("numbers", 2, Some(f64::from(f))),
        ] {
            assert_eq!(
                FieldError::from_io(&result.unwrap_err()),
                Some(FieldError::Argument)
            );
        }
        assert_eq!(tx.count("numbers")?, 1);
    }
    tx.insert("numbers", 3, 45)?;
    tx.commit()?;
    drop(tx);
    let tx = db.get_transaction()?;
    assert_eq!(tx.count("numbers")?, 2);
    assert_eq!(tx.select::<_, i32>("numbers", 1)?.value()?, Some(23));
    assert_eq!(tx.select::<_, i32>("numbers", 3)?.value()?, Some(45));
    Ok(())
}

#[test]
fn predecessor_keeps_the_range_inside_the_original_prefix() -> Result<()> {
    for n in 1..=u16::MAX {
        let bytes = n.to_be_bytes();
        let prior = BytesProcessing::decrement(&bytes).unwrap();
        assert_eq!(prior, (n - 1).to_be_bytes());
        assert_eq!(BytesProcessing::increment(&prior, false).unwrap(), bytes);
    }
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    for n in [0u16, 1, 2, 255, 256, 257] {
        tx.insert("keys", n.to_be_bytes(), n)?;
    }
    tx.commit()?;
    let last = BytesProcessing::decrement(&[0, 2]).unwrap();
    let range = Scan::default().start([0u8, 0], true)?.stop(last, true)?;
    let rows = tx
        .scan::<Vec<u8>, u16>("keys", range)?
        .map(|r| r?.value())
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(rows, [Some(0), Some(1)]);
    Ok(())
}

fn seed(t: &mut Transaction<'_>) -> Result<()> {
    let f = f32::from_bits(1);
    let g = f64::from_bits(1);
    let fs = [-1.0, -0.5, -f, 0.0, f, 0.5, 1.0, 1.0f32.next_up(), f32::MAX];
    let ds = [-1.0, -0.5, -g, 0.0, g, 0.5, 1.0, 1.0f64.next_up(), f64::MAX];
    let ms = [
        d(-1, 0),
        d(-5, 1),
        d(-1, 28),
        d(0, 0),
        d(1, 28),
        d(5, 1),
        d(1, 0),
        d(10, 1),
        d((1i128 << 96) - 1, 0),
    ];
    for i in 0..fs.len() {
        t.insert("single", fs[i], i as i32)?;
        t.insert("double", ds[i], i as i32)?;
        t.insert("decimal", ms[i], i as i32)?;
    }
    t.commit()
}
fn edit(t: &mut Transaction<'_>) -> Result<()> {
    t.remove_key("single", 0.5f32)?;
    t.remove_key("double", 0.5f64)?;
    t.remove_key("decimal", d(5, 1))?;
    t.insert("single", 1f32, 106)?;
    t.insert("double", 1f64, 106)?;
    t.insert("decimal", d(1, 0), 106)?;
    t.insert("single", -0.0f32, 103)?;
    t.insert("double", -0.0f64, 103)?;
    t.insert("decimal", d(0, 2), 103)?;
    t.commit()
}
fn report(t: &Transaction<'_>, out: &mut Vec<String>) -> Result<()> {
    for name in ["single", "double", "decimal"] {
        out.push(format!("{name} count {}", t.count(name)?));
        for row in t.select_forward::<Vec<u8>, i32>(name)? {
            let r = row?;
            out.push(format!(
                "{name} raw {} {}",
                BytesProcessing::to_hex(&r.key).to_ascii_uppercase(),
                r.value()?.unwrap()
            ));
        }
    }
    for row in t.select_forward::<f32, i32>("single")? {
        let r = row?;
        out.push(format!(
            "single typed {:08X} {}",
            r.key.to_bits(),
            r.value()?.unwrap()
        ));
    }
    for row in t.select_forward::<f64, i32>("double")? {
        let r = row?;
        out.push(format!(
            "double typed {:016X} {}",
            r.key.to_bits(),
            r.value()?.unwrap()
        ));
    }
    for row in t.select_forward::<DecimalBits, i32>("decimal")? {
        let r = row?;
        let [lo, mid, hi, flags] = r.key.0;
        out.push(format!(
            "decimal typed {lo:08X}{mid:08X}{hi:08X}{flags:08X} {}",
            r.value()?.unwrap()
        ));
    }
    out.push(format!(
        "single at one {}",
        t.select::<_, i32>("single", 1f32)?.value()?.unwrap()
    ));
    out.push(format!(
        "double at one {}",
        t.select::<_, i32>("double", 1f64)?.value()?.unwrap()
    ));
    out.push(format!(
        "decimal at one {}",
        t.select::<_, i32>("decimal", d(1, 0))?.value()?.unwrap()
    ));
    out.push(format!(
        "decimal at scaled one {}",
        t.select::<_, i32>("decimal", d(10, 1))?.value()?.unwrap()
    ));
    for (name, scan) in [
        (
            "single",
            Scan::default().start(0f32, true)?.stop(1f32, true)?,
        ),
        (
            "double",
            Scan::default().start(0f64, true)?.stop(1f64, true)?,
        ),
        (
            "decimal",
            Scan::default().start(d(0, 0), true)?.stop(d(1, 0), true)?,
        ),
    ] {
        let ids = t
            .scan::<Vec<u8>, i32>(name, scan)?
            .map(|row| Ok(row?.value()?.unwrap().to_string()))
            .collect::<Result<Vec<_>>>()?;
        out.push(format!("{name} range {}", ids.join(",")));
    }
    let last = t.select_backward::<f64, i32>("double")?.next().unwrap()?;
    let found = t
        .select::<_, i32>("double", last.key)
        .is_ok_and(|r| r.exists());
    out.push(format!(
        "double last lookup {}",
        if found { "True" } else { "False" }
    ));
    Ok(())
}
pub fn run(e: &DBreezeEngine, action: &str) -> Result<Vec<String>> {
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["single", "double", "decimal"])?;
    let mut rows = Vec::new();
    if matches!(action, "seed" | "memory") {
        seed(&mut t)?;
    }
    if action == "memory" {
        report(&t, &mut rows)?;
    }
    if matches!(action, "edit" | "memory") {
        edit(&mut t)?;
    }
    report(&t, &mut rows)?;
    Ok(rows)
}

#[test]
fn raw_order_ranges_and_numeric_aliases_match_the_dll() -> Result<()> {
    let rows = run(&DBreezeEngine::memory()?, "memory")?;
    let expected = include_str!("numeric-first.txt")
        .lines()
        .chain(include_str!("numeric-edited.txt").lines())
        .collect::<Vec<_>>();
    assert_eq!(rows, expected);
    Ok(())
}

#[test]
fn pinned_decimal_thresholds_replace_the_platform_logarithm() -> Result<()> {
    use dbreeze::{Decode, Encode, Key};
    let edges = [
        1,
        10,
        100,
        1_000,
        10_000,
        100_000,
        1_000_000,
        10_000_000,
        100_000_000,
        1_000_000_000,
        10_000_000_000,
        100_000_000_000,
        1_000_000_000_000,
        10_000_000_000_000,
        100_000_000_000_000,
        999_999_999_999_998,
        9_999_999_999_999_939,
        99_999_999_999_999_593,
        999_999_999_999_995_969,
        9_999_999_999_999_960_576,
        99_999_999_999_999_598_080,
        999_999_999_999_995_871_489,
        9_999_999_999_999_959_105_665,
        99_999_999_999_999_597_346_833,
        999_999_999_999_995_889_581_952,
        9_999_999_999_999_959_030_038_400,
        99_999_999_999_999_583_857_935_617,
        999_999_999_999_995_958_838_429_184,
        9_999_999_999_999_958_901_189_509_377,
    ];
    for (index, edge) in edges.into_iter().enumerate() {
        for n in [edge - 1, edge, edge + 1] {
            let expected = if n < edge { index } else { index + 1 };
            for scale in 0..=28 {
                for neg in [false, true] {
                    let value = d(if neg { -n } else { n }, scale);
                    let mut bits = DecimalBits::try_from(value)?;
                    if neg {
                        bits.0[3] |= 1 << 31;
                    }
                    let bytes = bits.encode()?;
                    assert_eq!((bytes[14] & 31) as usize, expected);
                    assert_eq!(bits.key_bytes(&mut [0; 16])?.as_ref(), bytes);
                    assert_eq!(DecimalBits::decode(&bytes)?, bits);
                    assert_eq!(Decimal::decode(&bytes)?, value);
                    assert!(DecimalBits::is_canonical_key(&bytes)?);
                    assert_eq!(&Some(bits).encode()?[1..], bytes);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn noncanonical_decimal_key_retains_its_stored_address() -> Result<()> {
    use dbreeze::{Decode, Encode};
    let raw = BytesProcessing::from_hex("F1033B2E3C9FD07C9B18D9E1000014")?.unwrap();
    let value = d(9_999_999_999_999_960_065, 0);
    assert_eq!(Decimal::decode(&raw)?, value);
    let canonical = value.encode()?;
    assert!(!DecimalBits::is_canonical_key(&raw)?);
    assert!(DecimalBits::is_canonical_key(&canonical)?);
    assert!(DecimalBits::is_canonical_key(&raw[..14]).is_err());
    let mut invalid = raw.clone();
    invalid[13..].copy_from_slice(&[3, 255]);
    assert!(DecimalBits::is_canonical_key(&invalid).is_err());
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("money", &raw, 71)?;
    tx.insert("money", value, 72)?;
    tx.commit()?;
    assert_eq!(tx.count("money")?, 2);
    assert_eq!(tx.select::<_, i32>("money", value)?.value()?, Some(72));
    let mut mismatches = Vec::new();
    for row in tx.select_forward::<Vec<u8>, i32>("money")? {
        let row = row?;
        if !DecimalBits::is_canonical_key(&row.key)? {
            mismatches.push((row.key.clone(), row.value()?.unwrap()));
        }
    }
    assert_eq!(mismatches, [(raw.clone(), 71)]);
    for lazy in [true, false] {
        tx.values_lazy_loading_is_on = lazy;
        for scan in [Scan::default(), Scan::default().backward()] {
            let mut rows = 0;
            for result in tx.scan::<Decimal, i32>("money", scan)? {
                let row = result?;
                assert_eq!(row.key, value);
                let mut copy = row.copy_stored_numeric_key()?;
                assert_eq!(row.is_value_loaded(), !lazy);
                let original = if row.value()? == Some(71) {
                    &raw
                } else {
                    &canonical
                };
                assert_eq!(copy.as_slice(), original);
                copy[0] ^= 1;
                assert_ne!(copy, row.copy_stored_numeric_key()?);
                rows += 1;
            }
            assert_eq!(rows, 2);
        }
    }
    let key = tx
        .select_backward::<DecimalBits, i32>("money")?
        .next()
        .unwrap()?
        .copy_stored_numeric_key()?;
    assert_eq!(key.as_slice(), raw);
    tx.insert("money", key, 83)?;
    assert_eq!(tx.select::<_, i32>("money", key)?.value()?, Some(83));
    assert_eq!(tx.select::<_, i32>("money", value)?.value()?, Some(72));
    tx.rollback();
    assert_eq!(tx.select::<_, i32>("money", key)?.value()?, Some(71));
    tx.remove_key("money", key)?;
    tx.commit()?;
    assert_eq!(tx.count("money")?, 1);
    assert_eq!(tx.select::<_, i32>("money", value)?.value()?, Some(72));
    let missing = tx
        .select::<_, i32>("money", d(0, 0))?
        .copy_stored_numeric_key()
        .unwrap_err();
    assert_eq!(
        dbreeze::utils::FieldError::from_io(&missing),
        Some(dbreeze::utils::FieldError::InvalidOperation)
    );
    Ok(())
}

#[test]
fn finite_endpoints_support_merged_reads_and_writes_by_the_stored_key() -> Result<()> {
    use dbreeze::Encode;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["lo", "hi", "f"])?;
    tx.insert("lo", f64::MIN, f64::MAX)?;
    tx.insert("hi", f64::MAX, f64::MIN)?;
    tx.insert("f", 0.5f32, 4)?;
    tx.commit()?;
    let single = tx.select::<_, i32>("f", 0.5f32)?;
    assert_eq!(
        single.copy_stored_numeric_key()?.as_slice(),
        0.5f32.encode()?
    );
    let direct = tx.select_direct::<f32, i32>("f", single.link_to_value().unwrap())?;
    assert_eq!(
        direct.copy_stored_numeric_key()?,
        single.copy_stored_numeric_key()?
    );
    for (scan, expected) in [
        (Scan::default(), [f64::MIN, f64::MAX]),
        (Scan::default().backward(), [f64::MAX, f64::MIN]),
    ] {
        let rows = tx
            .multi_scan::<f64, f64>(&["hi", "lo"], scan)?
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(rows.len(), 2);
        for (r, limit) in rows.iter().zip(expected) {
            assert_eq!(r.key, limit);
            assert_eq!(r.value()?, Some(-limit));
            let key = r.copy_stored_numeric_key()?;
            assert_eq!(key.as_slice(), limit.encode()?);
            assert_eq!(
                tx.select::<_, f64>(r.table_name.as_deref().unwrap(), key)?
                    .value()?,
                Some(-limit)
            );
        }
    }
    for (table, limit) in [("lo", f64::MIN), ("hi", f64::MAX)] {
        let key = tx.select_forward::<f64, f64>(table)?.next().unwrap()?.key;
        assert!(tx.insert(table, key, key)?.was_updated);
        tx.commit()?;
        assert_eq!(tx.count(table)?, 1);
        assert_eq!(tx.select::<_, f64>(table, limit)?.value()?, Some(limit));
    }
    Ok(())
}

#[test]
fn numeric_byte_order_for_ranges_and_conditional_writes() -> Result<()> {
    use dbreeze::Encode;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["legacy", "scales"])?;
    for (i, key) in [0.0, 0.5, 1.0].into_iter().enumerate() {
        tx.insert("legacy", key, i as i32)?;
    }
    let nearby = 1.0f64.next_up();
    assert_eq!(nearby.encode()?, 1.0f64.encode()?);
    assert!(tx.insert_or_skip("legacy", nearby, 33, true)?.was_updated);
    assert_eq!(tx.select::<_, i32>("legacy", 1.0)?.value()?, Some(2));
    assert!(tx.insert("legacy", nearby, 44)?.was_updated);
    for (i, key) in [d(1, 0), d(10, 1), d(100, 2)].into_iter().enumerate() {
        assert!(
            !tx.insert_or_skip("scales", key, i as i32, true)?
                .was_updated
        );
        assert_eq!(
            tx.select::<_, i32>("scales", key)?
                .copy_stored_numeric_key()?
                .as_slice(),
            key.encode()?
        );
    }
    tx.commit()?;
    assert_eq!(tx.count("scales")?, 3);
    assert_eq!(tx.count("legacy")?, 3);
    let range = Scan::default().start(0.0, true)?.stop(1.0, true)?;
    let bounded = tx
        .scan::<f64, i32>("legacy", range)?
        .map(|r| Ok(r?.key))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(bounded, [0.0, 1.0]);
    let mut all = tx
        .select_forward::<f64, i32>("legacy")?
        .map(|r| Ok(r?.key))
        .collect::<Result<Vec<_>>>()?;
    all.sort_by(f64::total_cmp);
    assert_eq!(all, [0.0, 0.5, 1.0]);
    tx.remove_random_key_sorter("legacy", 1.0)?;
    assert_eq!(tx.select::<_, i32>("legacy", 1.0)?.value()?, Some(44));
    tx.flush(Some("legacy"))?;
    assert!(!tx.insert_or_skip("legacy", 1.0, 55, true)?.was_updated);
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("legacy", 1.0)?.value()?, Some(55));
    Ok(())
}

#[test]
fn decimal_range_order_across_different_scales_matches_the_dll() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let small = d(9_999_999_999_999_939, 1);
    let large = d(999_999_999_999_994, 0);
    tx.insert("d", small, 1)?;
    tx.insert("d", large, 2)?;
    tx.commit()?;
    let keys = tx
        .select_forward::<Decimal, i32>("d")?
        .map(|r| Ok(r?.key))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(keys, [large, small]);
    let range = Scan::default().start(small, true)?.stop(large, true)?;
    assert!(tx.scan::<Decimal, i32>("d", range)?.next().is_none());
    Ok(())
}
