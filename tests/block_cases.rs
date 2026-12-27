use dbreeze::{BlockAddress, DBreezeEngine, Result, Transaction, utils::BytesProcessing};
const TABLE: &str = "nullable-blocks";
fn value(bytes: Option<Vec<u8>>) -> String {
    bytes.map_or_else(
        || "null".to_owned(),
        |b| format!("[{}]", BytesProcessing::to_hex(&b)),
    )
}
fn desc(ptr: &BlockAddress) -> String {
    format!(
        "{}-{}",
        if ptr[..8] == [0; 8] { "zero" } else { "offset" },
        BytesProcessing::to_hex(&ptr[8..])
    )
}
fn same(a: &BlockAddress, b: &BlockAddress) -> String {
    if a[8..12] == [0; 4] {
        "-".to_owned()
    } else {
        u8::from(a[..8] == b[..8]).to_string()
    }
}
fn addresses(t: &Transaction) -> Result<(BlockAddress, BlockAddress)> {
    let raw = t.select::<_, Vec<u8>>(TABLE, 1)?.value()?.unwrap();
    Ok((raw[..16].try_into().unwrap(), raw[16..].try_into().unwrap()))
}
fn dump(db: &DBreezeEngine, tag: &str, out: &mut Vec<String>) -> Result<()> {
    let t = db.get_transaction()?;
    let (ptr, link) = addresses(&t)?;
    let row = t.select::<_, Vec<u8>>(TABLE, 1)?;
    let inner = t.select_data_block(TABLE, link)?.try_into().unwrap();
    let sub = t.select_table(TABLE, 2, 0)?;
    let child = sub.select_row::<_, BlockAddress>(3)?;
    let child_addr = child.value()?.unwrap();
    out.push(format!(
        "{tag} dynamic {} {} {}",
        desc(&ptr),
        value(t.select_nullable_data_block(TABLE, ptr)?),
        value(row.get_data_block(0)?)
    ));
    out.push(format!(
        "{tag} fixed {} {} {}",
        desc(&inner),
        value(t.select_nullable_data_block_with_fixed_address(TABLE, link)?),
        value(row.get_data_block_with_fixed_address(16)?)
    ));
    out.push(format!(
        "{tag} child {} {} {}",
        desc(&child_addr),
        value(sub.select_nullable_data_block(child_addr)?),
        value(child.get_data_block(0)?)
    ));
    Ok(())
}
fn save(db: &DBreezeEngine, tag: &str, data: Option<&[u8]>, out: &mut Vec<String>) -> Result<()> {
    let mut t = db.get_transaction()?;
    let old = (tag != "missing").then(|| addresses(&t)).transpose()?;
    let previous = old
        .map(|(_, link)| t.select_data_block(TABLE, link))
        .transpose()?;
    if tag == "append" {
        t.technical_set_table_overwrite_is_not_allowed(TABLE)?;
    }
    let ptr = t.insert_nullable_data_block(TABLE, old.map(|p| p.0), data)?;
    let link = t.insert_nullable_data_block_with_fixed_address(TABLE, old.map(|p| p.1), data)?;
    t.insert(TABLE, 1, [ptr, link].concat())?;
    let (child, updated) = {
        let mut sub = t.insert_table(TABLE, 2, 0)?;
        let child = sub.select::<BlockAddress>(3)?;
        if tag == "child-append" {
            sub.technical_set_table_overwrite_is_not_allowed();
        }
        let updated = sub.insert_nullable_data_block(child, data)?;
        sub.insert(3, updated)?;
        (child, updated)
    };
    if let Some((a, p)) = old {
        let inner = t.select_data_block(TABLE, link)?.try_into().unwrap();
        out.push(format!(
            "{tag} offsets {} {} {} {}",
            same(&a, &ptr),
            same(&previous.unwrap().try_into().unwrap(), &inner),
            same(&child.unwrap(), &updated),
            u8::from(p == link)
        ));
    }
    t.commit()?;
    drop(t);
    dump(db, tag, out)
}
fn empty_update(t: &mut Transaction, kind: &str) -> Result<Option<Vec<u8>>> {
    let (p, l) = addresses(t)?;
    match kind {
        "dynamic" => {
            let next = t.insert_nullable_data_block(TABLE, Some(p), Some(&[]))?;
            t.select_nullable_data_block(TABLE, next)
        }
        "fixed" => {
            let next =
                t.insert_nullable_data_block_with_fixed_address(TABLE, Some(l), Some(&[]))?;
            t.select_nullable_data_block_with_fixed_address(TABLE, next)
        }
        _ => {
            let mut sub = t.insert_table(TABLE, 2, 0)?;
            let child = sub.select::<BlockAddress>(3)?;
            let next = sub.insert_nullable_data_block(child, Some(&[]))?;
            sub.select_nullable_data_block(next)
        }
    }
}
pub fn run(e: &DBreezeEngine, mode: &str) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    if matches!(mode, "seed" | "memory") {
        save(e, "missing", None, &mut lines)?;
        save(e, "empty", Some(&[]), &mut lines)?;
        save(e, "six", Some(&[1, 2, 3, 4, 5, 6]), &mut lines)?;
        save(e, "reserved", None, &mut lines)?;
    }
    if matches!(mode, "edit" | "memory") {
        dump(e, "before", &mut lines)?;
        save(e, "three", Some(&[7, 8, 9]), &mut lines)?;
        for kind in ["dynamic", "fixed", "child"] {
            let mut t = e.get_transaction()?;
            let result = value(empty_update(&mut t, kind)?);
            lines.push(format!("zero {kind} {result}"));
            t.rollback();
        }
        dump(e, "rollback", &mut lines)?;
        save(e, "again", Some(&[1, 2, 3, 4, 5, 6]), &mut lines)?;
        save(e, "grow", Some(&[11, 12, 13, 14, 15, 16, 17]), &mut lines)?;
        save(e, "append", None, &mut lines)?;
        save(e, "two", Some(&[11, 22]), &mut lines)?;
        save(e, "child-append", Some(&[33]), &mut lines)?;
        save(e, "final", None, &mut lines)?;
    }
    if matches!(mode, "read" | "memory") {
        dump(e, "reopen", &mut lines)?;
    }
    Ok(lines)
}

pub fn policy(e: &DBreezeEngine, reopened: bool) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for table in [
        "main-commit",
        "main-rollback",
        "child-commit",
        "child-rollback",
        "child-close",
        "child-dispose",
        "other-commit",
    ] {
        if !reopened {
            let mut t = e.get_transaction()?;
            let a = t.insert_data_block(table, [1u8, 2, 3])?;
            t.insert(table, 0, a)?;
            for i in 1..=2 {
                let mut child = t.insert_table(table, 4, i)?;
                let a = child.insert_data_block(None, [1u8, 2, 3])?;
                child.insert(1, a)?;
            }
            t.commit()?;
            drop(t);
            let mut t = e.get_transaction()?;
            if table.starts_with("main") {
                t.technical_set_table_overwrite_is_not_allowed(table)?;
            } else {
                let mut child = t.insert_table(table, 4, 1)?;
                child.technical_set_table_overwrite_is_not_allowed();
                drop(child);
                if table == "other-commit" {
                    t.insert(table, 7, "other")?;
                }
            }
            if table.ends_with("rollback") {
                t.rollback();
            } else {
                t.commit()?;
            }
        }
        for round in 0..2 {
            let mut t = e.get_transaction()?;
            let a = t.select::<_, BlockAddress>(table, 0)?.value()?.unwrap();
            let root = same(&a, &t.update_data_block(table, a, [4u8, 5, 6])?);
            let mut probe = |i: u32| -> Result<String> {
                let mut c = t.insert_table(table, 4, i)?;
                let p = c.select::<BlockAddress>(1)?.unwrap();
                Ok(same(&p, &c.insert_data_block(Some(p), [9u8, 8, 7])?))
            };
            lines.push(format!(
                "{table} {round} {root} {} {}",
                probe(1)?,
                probe(2)?
            ));
            t.commit()?;
        }
    }
    Ok(lines)
}

#[test]
fn nullable_blocks_match_memory_net8() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let actual = run(&db, "memory")?;
    let expected = include_str!("blocks-memory.txt")
        .lines()
        .collect::<Vec<_>>();
    for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
        assert_eq!(a, b, "reference line {}", i + 1);
    }
    assert_eq!(actual.len(), expected.len());
    Ok(())
}

#[test]
fn independent_overwrite_policy_ends_at_writer_disposal() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let results = policy(&db, false)?;
    assert_eq!(results.len(), 14);
    for line in results {
        assert!(line.ends_with("1 1 1"), "{line}");
    }
    Ok(())
}

#[test]
fn typed_nullable_fixed_address_and_corrupt_reservations() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let p = t.insert_data_block_with_fixed_address("x", None, None::<i32>)?;
    let addr = t.insert_data_block("x", None::<i32>)?;
    assert_eq!(addr[12..], [128, 0, 0, 0]);
    assert_eq!(t.select_nullable_data_block("x", addr)?, None);
    assert_eq!(
        t.select_nullable_data_block_with_fixed_address::<Option<i32>>("x", p)?,
        None
    );
    t.commit()?;
    let updated = t.insert_data_block_with_fixed_address("x", Some(p), Some(-42))?;
    assert_eq!(updated, p);
    t.commit()?;
    assert_eq!(
        t.select_nullable_data_block_with_fixed_address::<Option<i32>>("x", p)?,
        Some(Some(-42))
    );
    let invalid = [
        [0u64.to_be_bytes(), 1u64.to_be_bytes()].concat(),
        [64u64.to_be_bytes(), 0x80000001u64.to_be_bytes()].concat(),
        [64u64.to_be_bytes(), 0x7fff_ffff_8000_0000u64.to_be_bytes()].concat(),
    ];
    for bytes in invalid {
        let bad = bytes.try_into().unwrap();
        assert!(t.select_nullable_data_block("x", bad).is_err());
        assert!(t.update_data_block("x", bad, [0u8]).is_err());
        assert!(t.insert_nullable_data_block("x", Some(bad), None).is_err());
    }
    t.rollback();
    Ok(())
}

const READD: &[&str] = &[
    "remove",
    "clear",
    "recreate",
    "replace",
    "remove-close",
    "clear-close",
    "remove-flag",
    "clear-flag",
    "child-only",
    "control",
];

pub fn readd(db: &DBreezeEngine, read: bool) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for &action in READD {
        let table = format!("reopen-{action}");
        if !read {
            {
                let mut t = db.get_transaction()?;
                {
                    let mut sub = t.insert_table(&table, 4, 1)?;
                    if action.ends_with("-flag") {
                        sub.technical_set_table_overwrite_is_not_allowed();
                    }
                    sub.insert(1, 111)?;
                }
                t.commit()?;
            }
            {
                let mut t = db.get_transaction()?;
                match action {
                    "remove" | "remove-close" | "remove-flag" => {
                        assert!(t.remove_key(&table, 4)?);
                    }
                    "clear" | "clear-close" | "clear-flag" => t.remove_all_keys(&table)?,
                    "recreate" => t.remove_all_keys_with_recreation(&table)?,
                    "replace" => {
                        t.insert(&table, 4, [0u8; 256])?;
                    }
                    "child-only" => t.insert_table(&table, 4, 1)?.remove_all_keys()?,
                    "control" => {}
                    _ => unreachable!(),
                }
                t.commit()?;
            }
            let mut t = db.get_transaction()?;
            {
                let mut child = t.insert_table(&table, 4, 1)?;
                child.insert(2, 222)?;
                lines.push(format!(
                    "{action} before count={} old={} next={}",
                    child.count(),
                    u8::from(child.select::<i32>(1)? == Some(111)),
                    u8::from(child.select::<i32>(2)? == Some(222))
                ));
            }
            t.commit()?;
        }
        let t = db.get_transaction()?;
        let row = t.select::<_, Vec<u8>>(&table, 4)?;
        let child = t.select_table(&table, 4, 1)?;
        let state = if read { "reopened" } else { "after" };
        lines.push(format!(
            "{action} {state} row={} count={} old={} next={}",
            u8::from(row.exists()),
            child.count(),
            u8::from(child.select::<i32>(1)? == Some(111)),
            u8::from(child.select::<i32>(2)? == Some(222))
        ));
    }
    Ok(lines)
}

#[test]
fn inserting_after_parent_deletion_preserves_the_new_child() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    for read in [false, true] {
        let lines = readd(&e, read)?;
        for line in lines {
            let expected = if line.starts_with("control ") {
                "count=2 old=1 next=1"
            } else {
                "count=1 old=0 next=1"
            };
            assert!(line.ends_with(expected), "{line}");
        }
    }
    Ok(())
}

pub fn lifetimes(db: &DBreezeEngine) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for restrict in [false, true] {
        let table = if restrict {
            "dictionary-locked"
        } else {
            "dictionary-default"
        };
        let before = {
            let mut t = db.get_transaction()?;
            let mut sub = t.insert_table(table, 4, 1)?;
            if restrict {
                sub.technical_set_table_overwrite_is_not_allowed();
            }
            let pointer = sub.insert_or_skip(100, 111, false)?.pointer;
            t.commit()?;
            pointer
        };
        {
            use dbreeze::Key;
            let mut t = db.get_transaction()?;
            t.insert_dictionary(table, Some((&4_i32.encode_key()?, 1)), [(100, 222)], false)?;
            t.commit()?;
        }
        let t = db.get_transaction()?;
        let sub = t.select_table(table, 4, 1)?;
        let row = sub.select_row::<_, i32>(100)?;
        lines.push(format!(
            "{table} {} {}",
            row.value()?.unwrap(),
            u8::from(row.link_to_value() == Some(before))
        ));
    }
    for table in [
        "child-replace",
        "child-flush",
        "child-move",
        "child-rename",
        "main-remove",
        "main-clear",
        "main-replace",
        "main-recreate",
        "main-rename",
        "child-recreate",
        "child-rolled",
    ] {
        let child = table.starts_with("child-");
        let mut current = table.to_string();
        let mut key = 4;
        let seed = |name: &str, k: i32, id: i32| -> Result<()> {
            let mut t = db.get_transaction()?;
            if child {
                let mut sub = t.insert_table(name, k, 1)?;
                let a = sub.insert_data_block(None, [1u8, 2, 3])?;
                sub.insert(id, a)?;
            } else {
                let a = t.insert_data_block(name, [1u8, 2, 3])?;
                t.insert(name, id, a)?;
            }
            t.commit()
        };
        seed(&current, key, 1)?;
        {
            let mut t = db.get_transaction()?;
            if child {
                t.insert_table(&current, key, 1)?
                    .technical_set_table_overwrite_is_not_allowed();
            } else {
                t.technical_set_table_overwrite_is_not_allowed(&current)?;
            }
            t.commit()?;
        }
        if table.ends_with("rename") {
            let renamed = format!("{current}-renamed");
            db.scheme().rename_table(&current, &renamed)?;
            current = renamed;
        } else {
            let mut t = db.get_transaction()?;
            match table {
                "main-clear" => t.remove_all_keys(&current)?,
                "main-recreate" | "child-recreate" => {
                    t.remove_all_keys_with_recreation(&current)?
                }
                "main-replace" | "child-replace" => {
                    t.insert(&current, if child { key } else { 1 }, [0u8; 256])?;
                }
                "child-flush" => t.insert_table(&current, key, 1)?.remove_all_keys()?,
                "child-move" => {
                    t.change_key(&current, key, 44)?;
                    key = 44;
                }
                _ => {
                    assert!(t.remove_key(&current, if child { key } else { 1 })?);
                }
            }
            if table == "child-rolled" {
                t.rollback();
            } else {
                t.commit()?;
            }
        }
        seed(&current, key, 2)?;
        let mut t = db.get_transaction()?;
        let (old, a, p) = if child {
            let mut sub = t.insert_table(&current, key, 1)?;
            let old = sub.select_row::<_, Vec<u8>>(1)?.exists();
            let a = sub.select::<BlockAddress>(2)?.unwrap();
            (old, a, sub.insert_data_block(Some(a), [4u8, 5, 6])?)
        } else {
            let old = t.select::<_, Vec<u8>>(&current, 1)?.exists();
            let a = t.select::<_, BlockAddress>(&current, 2)?.value()?.unwrap();
            (old, a, t.update_data_block(&current, a, [4u8, 5, 6])?)
        };
        lines.push(format!("{table} {} {}", u8::from(old), same(&a, &p)));
        t.commit()?;
    }
    Ok(lines)
}

#[test]
fn memory_overwrite_policy_after_relocation_or_recreation() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let result = lifetimes(&db)?;
    assert_eq!(
        result,
        [
            "dictionary-default 222 1",
            "dictionary-locked 222 1",
            "child-replace 0 1",
            "child-flush 0 1",
            "child-move 1 1",
            "child-rename 1 1",
            "main-remove 0 1",
            "main-clear 0 1",
            "main-replace 1 1",
            "main-recreate 0 1",
            "main-rename 1 1",
            "child-recreate 0 1",
            "child-rolled 1 1",
        ]
    );
    Ok(())
}

#[test]
fn dictionary_writes_respect_slot_policy_and_clear_only_replaced_descendants() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    use dbreeze::Key;
    let table = "slot-overwrite";
    let key = 4_i32;
    let mut tx = db.get_transaction()?;
    let before = {
        let mut sub = tx.insert_table(table, key, 1)?;
        sub.technical_set_table_overwrite_is_not_allowed();
        let pointer = sub.insert_or_skip(100, 111, false)?.pointer;
        for i in 1..=4 {
            let mut child = sub.get_table(i, 2)?;
            child.insert(1, 111)?;
            child.technical_set_table_overwrite_is_not_allowed();
        }
        pointer
    };
    tx.commit()?;
    tx.insert_dictionary(table, Some((&key.encode_key()?, 1)), [(100, 222)], false)?;
    {
        let mut sub = tx.insert_table(table, key, 1)?;
        assert_eq!(sub.select::<i32>(100)?, Some(222));
        assert_ne!(before, sub.insert_or_skip(100, 333, true)?.pointer);
        sub.insert_dictionary([(1, [0u8; 192])], false)?;
        sub.apply(
            [
                (2_i32.encode_key()?, None),
                (3_i32.encode_key()?, Some(vec![0u8; 192])),
            ]
            .into(),
        )?;
    }
    tx.commit()?;
    {
        let mut sub = tx.insert_table(table, key, 1)?;
        for i in 1..=4 {
            let mut child = sub.get_table(i, 2)?;
            let a = child.insert_data_block(None, [1u8, 2, 3])?;
            let b = child.insert_data_block(Some(a), [2u8, 3, 4])?;
            assert_eq!(a == b, i != 4, "child {i}");
        }
    }
    tx.rollback();
    tx.insert_hash_set(table, None, [90_i32], true)?;
    tx.commit()?;
    let mut sub = tx.insert_table(table, key, 1)?;
    let a = sub.insert_data_block(None, [1u8, 2, 3])?;
    assert_eq!(a, sub.insert_data_block(Some(a), [2u8, 3, 4])?);
    Ok(())
}

#[test]
fn net8_block_arrays_use_width_capacity_and_null_flag_independently() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let first = tx.insert_data_block_net8("main", None, Some(b"abcdef"))?;
    let mut high = first;
    high[0] = 255;
    high[12] = 128;
    for err in [
        tx.select_data_block_net8("main", Some(&high)).unwrap_err(),
        tx.insert_data_block_net8("main", Some(&high), None)
            .unwrap_err(),
    ] {
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
    }
    let nil = tx.insert_data_block_net8("main", Some(&first), None)?;
    assert_eq!(&nil[..12], &first[..12]);
    let small = tx.insert_data_block_net8("main", Some(&nil), Some(b"xy"))?;
    assert_eq!(&small[..12], &first[..12]);
    assert_eq!(
        tx.select_data_block_net8("main", Some(&small))?,
        Some(b"xy".to_vec())
    );
    assert_eq!(tx.select_data_block("main", first)?, b"xycdef");
    let empty = tx.insert_data_block_net8("main", Some(&small), Some(&[]))?;
    assert_eq!(
        tx.select_data_block_net8("main", Some(&empty))?,
        Some(vec![])
    );
    assert_eq!(tx.select_data_block_net8("main", Some(&first[..15]))?, None);
    let mut child = tx.insert_table("main", 0, 0)?;
    let p = child.insert_data_block_net8(Some(&[0; 16]), Some(b"nested"))?;
    assert_eq!(
        child.select_data_block_net8(Some(&p))?,
        Some(b"nested".to_vec())
    );
    child.close_table();
    tx.commit()?;
    assert_eq!(
        tx.select_table("main", 0, 0)?
            .select_data_block_net8(Some(&p))?,
        Some(b"nested".to_vec())
    );
    assert_eq!(tx.select_data_block_net8("missing", Some(&p))?, None);
    let err = tx
        .select_table("missing", 0, 0)?
        .select_data_block_net8(None)
        .unwrap_err();
    assert_eq!(
        FieldError::from_io(&err).unwrap().exception_name(),
        "NullReferenceException"
    );
    Ok(())
}

#[test]
fn net8_fixed_link_returns_a_usable_link_for_all_empty_forms() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let issued = tx.insert_data_block_net8("fixed", None, None)?;
    for raw in [None, Some(&[][..]), Some(&[0; 16]), Some(&issued)] {
        let p = tx.insert_data_block_with_fixed_address_net8("fixed", raw, -12i32)?;
        assert_eq!(p.len(), 16);
        assert_ne!(p[..8], [0; 8]);
        assert_eq!(&p[12..], &16u32.to_be_bytes());
        assert_eq!(
            tx.select_data_block_with_fixed_address_net8::<i32>("fixed", Some(&p))?,
            -12
        );
        assert_eq!(
            p,
            tx.insert_data_block_with_fixed_address_net8("fixed", Some(&p), 42i32)?
        );
        assert_eq!(
            tx.select_data_block_with_fixed_address_net8::<i32>("fixed", Some(&p))?,
            42
        );
    }
    let typed = tx.insert_data_block_with_fixed_address("fixed", Some([0; 16]), -12i32)?;
    assert_eq!(
        tx.select_data_block_with_fixed_address_net8::<i32>("fixed", Some(&typed))?,
        -12
    );
    let p = tx.insert_data_block_with_fixed_address_net8("fixed", None, Some(-12i32))?;
    tx.commit()?;
    assert_eq!(
        tx.select_data_block_with_fixed_address_net8::<Option<i32>>("fixed", Some(&p))?,
        Some(-12)
    );
    tx.technical_set_table_overwrite_is_not_allowed("fixed")?;
    let q = tx.insert_data_block_with_fixed_address_net8("fixed", Some(&p), None::<i32>)?;
    assert_eq!(q, p);
    assert_eq!(
        tx.select_data_block_with_fixed_address_net8::<Option<i32>>("fixed", Some(&q))?,
        None
    );
    tx.rollback();
    assert_eq!(
        tx.select_data_block_with_fixed_address_net8::<Option<i32>>("fixed", Some(&p))?,
        Some(-12)
    );
    Ok(())
}

#[test]
fn repeated_in_place_block_edits_retain_the_staged_suffix() -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let dir = format!(
        ".artifacts/test/block-edits-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let (a, b) = {
        let db = DBreezeEngine::open(&dir)?;
        let mut tx = db.get_transaction()?;
        let a = tx.insert_data_block("x", *b"original")?;
        tx.commit()?;
        let twice = |tx: &mut Transaction<'_>| -> Result<BlockAddress> {
            let next = tx.update_data_block("x", a, *b"abcdefgh")?;
            assert_eq!(a, next);
            let short = tx.update_data_block("x", next, *b"xyz")?;
            assert_eq!(tx.select_data_block("x", a)?, b"xyzdefgh");
            assert_eq!(tx.select_data_block("x", short)?, b"xyz");
            Ok(short)
        };
        twice(&mut tx)?;
        tx.rollback();
        assert_eq!(tx.select_data_block("x", a)?, b"original");
        let b = twice(&mut tx)?;
        tx.commit()?;
        (a, b)
    };
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select_data_block("x", a)?, b"xyzdefgh");
    assert_eq!(tx.select_data_block("x", b)?, b"xyz");
    Ok(())
}
