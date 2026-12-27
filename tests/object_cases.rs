use dbreeze::{
    BlockAddress, DBreezeEngine, Result, Transaction,
    data_types::to_index,
    objects::{Net8Object, ObjectIndex as Index, ObjectWrite as Item},
    utils::BytesProcessing,
};

const NAMES: &[&str] = &[
    "order",
    "suffix",
    "fast",
    "remove",
    "conflict",
    "reused",
    "stale",
    "empty",
    "pending",
    "pending-change",
    "pending-other",
    "pending-fast",
    "pending-flush",
    "pending-rollback",
    "same-size",
    "same-size-flush",
    "grow",
    "grow-flush",
    "no-old",
    "no-old-flush",
    "blocks",
];
fn key(id: i32) -> Result<Vec<u8>> {
    to_index(1, &[&id])
}
fn record(entity: &str, name: &str) -> Result<Item<String>> {
    let mut r = Item::new(
        entity.into(),
        vec![
            Index::new(2, name)?,
            Index::new(1, 1)?.primary(),
            Index::from_parts(3, &[&"unique", &1])?.unique(),
        ],
    );
    r.include_old_entity_into_result = true;
    Ok(r)
}
fn unique(s: &str, id: i32) -> Result<Item<String>> {
    let mut r = Item::new(
        s.into(),
        vec![
            Index::new(1, id)?.primary(),
            Index::new(2, "shared")?.unique(),
        ],
    );
    r.include_old_entity_into_result = true;
    Ok(r)
}
fn ordered(step: usize) -> Result<Item<String>> {
    let p = Index::new(9, 1)?.primary();
    let u = |i| Index::new(i, "U").map(Index::unique);
    let list = match step {
        0 => vec![u(7)?, Index::new(4, "A")?, p, Index::new(2, "B")?, u(8)?],
        1 => vec![p, Index::remove(2)?, Index::remove(7)?, u(5)?, u(6)?],
        2 => vec![p, Index::remove(4)?, Index::remove(8)?, u(1)?],
        _ => vec![p, Index::new(7, "C")?, u(3)?],
    };
    let mut r = Item::new(["X", "Y", "Z", "W"][step].to_string(), list);
    r.include_old_entity_into_result = true;
    Ok(r)
}
fn dump(t: &Transaction, table: &str, lines: &mut Vec<String>) -> Result<()> {
    if table == "blocks" {
        let p = t.select::<_, BlockAddress>(table, 1)?.value()?.unwrap();
        let inner = t.select_data_block(table, p)?;
        let value = t.select_data_block_with_fixed_address::<Vec<u8>>(table, p)?;
        lines.push(format!(
            "blocks {} {}",
            BytesProcessing::to_hex(&inner[8..]),
            BytesProcessing::to_hex(&value)
        ));
        return Ok(());
    }
    lines.push(format!("{table} rows {}", t.count(table)?));
    for row in t.select_forward::<Vec<u8>, Vec<u8>>(table)? {
        let row = row?;
        let link = row.value()?.unwrap();
        let obj = row.object_get_nullable::<String>()?.unwrap();
        let data = t.select_data_block_with_fixed_address::<Vec<u8>>(table, obj.address)?;
        let saved = t.object_get_nullable_by_fixed_address::<String>(table, obj.address)?;
        assert_eq!(obj.entity, saved.entity);
        lines.push(format!(
            "{}/{} {} {}",
            BytesProcessing::to_hex(&row.key),
            BytesProcessing::to_hex(&link[16..]),
            obj.entity.as_deref().unwrap_or("<null>"),
            BytesProcessing::to_hex(&data)
        ));
    }
    Ok(())
}
fn blocks(t: &mut Transaction, table: &str, mode: &str, lines: &mut Vec<String>) -> Result<()> {
    if mode == "seed" {
        let addr = t.insert_data_block_with_fixed_address(table, None, [1u8, 2, 3, 4, 5, 6])?;
        t.insert(table, 1, addr)?;
        t.commit()?;
    }
    if mode != "edit" {
        return Ok(());
    }
    let link = t.select::<_, BlockAddress>(table, 1)?.value()?.unwrap();
    let mut save = |t: &mut Transaction, value: &[u8]| -> Result<()> {
        let before = t.select_data_block(table, link)?;
        assert_eq!(
            t.insert_data_block_with_fixed_address(table, Some(link), value)?,
            link
        );
        let inner = t.select_data_block(table, link)?;
        lines.push(format!("reuse {}", u8::from(inner[..8] == before[..8])));
        dump(t, table, lines)?;
        t.commit()
    };
    save(t, &[10, 11, 12])?;
    save(t, &[1, 2, 3, 4, 5, 6])?;
    save(t, &[1, 2, 3, 4, 5, 6, 7])?;
    t.technical_set_table_overwrite_is_not_allowed(table)?;
    save(t, &[8, 9])
}
fn save(
    t: &mut Transaction,
    table: &str,
    item: &mut Net8Object<String>,
    old: Option<BlockAddress>,
    fast: bool,
    lines: &mut Vec<String>,
) -> Result<()> {
    let r = t.object_insert_net8(table, item, fast)?;
    let link = match (r.ptr_to_object, old) {
        (None, _) => "null",
        (_, None) => "new",
        (Some(a), Some(b)) if a == b => "same",
        _ => "moved",
    };
    lines.push(format!(
        "{table} {} {} {} {} {link}",
        item.item.entity,
        r.entity_was_inserted as u8,
        r.old_entity_was_found as u8,
        r.old_entity.as_deref().unwrap_or("-")
    ));
    Ok(())
}

fn case(t: &mut Transaction, table: &str, mode: &str, lines: &mut Vec<String>) -> Result<()> {
    if table == "blocks" {
        return blocks(t, table, mode, lines);
    }
    if mode == "seed" {
        let input = match table {
            "order" => ordered(0)?,
            "conflict" => {
                save(t, table, &mut unique("left", 1)?.into(), None, false, lines)?;
                unique("right", 2)?
            }
            "empty" => record("", "base")?,
            _ => record("old", "base")?,
        };
        save(t, table, &mut input.into(), None, false, lines)?;
        t.commit()?;
        if matches!(table, "suffix" | "fast" | "remove") {
            let mut value = t.select::<_, Vec<u8>>(table, key(1)?)?.value()?.unwrap();
            value.extend([123, 42, 99]);
            t.insert(table, key(1)?, value)?;
            t.commit()?;
        }
        return Ok(());
    }
    if mode != "edit" {
        return Ok(());
    }
    if table == "order" {
        let addr = t
            .select::<_, BlockAddress>(table, to_index(9, &[&1])?)?
            .value()?;
        for step in 1..=3 {
            save(t, table, &mut ordered(step)?.into(), addr, false, lines)?;
            t.commit()?;
            dump(t, table, lines)?;
        }
        save(t, table, &mut ordered(3)?.into(), addr, false, lines)?;
        return t.commit();
    }
    let p = t
        .select::<_, Vec<u8>>(table, key(1)?)?
        .object_get::<String>()?
        .unwrap()
        .address;
    match table {
        "suffix" | "fast" => save(
            t,
            table,
            &mut record("new", "branch")?.into(),
            Some(p),
            table == "fast",
            lines,
        )?,
        "remove" => {
            assert!(t.object_remove(table, key(1)?)?);
        }
        "conflict" => {
            assert!(t.object_remove(table, key(1)?)?);
            t.commit()?;
            dump(t, table, lines)?;
            save(
                t,
                table,
                &mut unique("right", 2)?.into(),
                None,
                false,
                lines,
            )?;
        }
        "reused" => {
            let mut item = Net8Object::from(record("A", "leaf")?);
            for s in ["A", "B", "C"] {
                item.item.entity = s.into();
                save(t, table, &mut item, Some(p), false, lines)?;
                t.commit()?;
                dump(t, table, lines)?;
            }
            return Ok(());
        }
        "stale" => {
            let mut stale = t
                .select::<_, Vec<u8>>(table, key(1)?)?
                .object_get_net8::<String>()?
                .unwrap();
            save(
                t,
                table,
                &mut record("changed", "now")?.into(),
                Some(p),
                false,
                lines,
            )?;
            t.commit()?;
            stale.item.indexes = record("X", "stale")?.indexes;
            stale.item.entity = "stale".into();
            stale.item.include_old_entity_into_result = true;
            save(t, table, &mut stale, Some(p), false, lines)?;
        }
        "empty" => {
            save(
                t,
                table,
                &mut record("", "base")?.into(),
                Some(p),
                false,
                lines,
            )?;
            save(
                t,
                table,
                &mut record("after", "test")?.into(),
                Some(p),
                false,
                lines,
            )?;
        }
        _ if table.starts_with("pending") => {
            save(
                t,
                table,
                &mut record("fast-first", "temp")?.into(),
                Some(p),
                true,
                lines,
            )?;
            if table == "pending-flush" {
                t.flush(None)?;
            }
            let last = match table {
                "pending-change" => record("new", "base")?,
                "pending-other" => record("new", "next")?,
                _ => record("old", "base")?,
            };
            save(
                t,
                table,
                &mut last.into(),
                Some(p),
                table == "pending-fast",
                lines,
            )?;
            if table == "pending-rollback" {
                t.rollback();
                return Ok(());
            }
            t.commit()?;
            lines.push(format!(
                "address {}",
                t.object_get_by_fixed_address::<String>(table, p)?.entity
            ));
            return Ok(());
        }
        _ => {
            let mut a = record(
                if table.starts_with("same-size") {
                    "new"
                } else {
                    "ordinary"
                },
                "temp",
            )?;
            let mut b = record("new", "base")?;
            a.include_old_entity_into_result = !table.starts_with("no-old");
            b.include_old_entity_into_result = a.include_old_entity_into_result;
            save(t, table, &mut a.into(), Some(p), false, lines)?;
            if table.ends_with("-flush") {
                t.flush(None)?;
            }
            save(t, table, &mut b.into(), Some(p), false, lines)?;
        }
    }
    t.commit()
}
pub fn run(e: &DBreezeEngine, mode: &str) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let phases: &[&str] = if mode == "memory" {
        &["seed", "edit", "read"]
    } else {
        std::slice::from_ref(&mode)
    };
    for &phase in phases {
        for &name in NAMES {
            let mut t = e.get_transaction()?;
            case(&mut t, name, phase, &mut lines)?;
            dump(&t, name, &mut lines)?;
        }
    }
    Ok(lines)
}

pub fn pair(e: &DBreezeEngine, action: &str) -> Result<()> {
    let tables = ["fixed-a", "fixed-b"];
    let changed = matches!(action, "edit" | "verify");
    let original = ["base", "larger-payload", "tiny"];
    let updated = ["next", "smaller", "larger-payload"];
    let expected = if changed { updated } else { original };
    let label = if changed { "blue" } else { "pink" };
    if matches!(action, "create" | "edit") {
        let mut tx = e.get_transaction()?;
        tx.synchronize_tables(&tables)?;
        for table in tables {
            for i in 0i32..3 {
                let mut item = record(expected[i as usize], label)?;
                item.indexes[1] = Index::new(1, i)?.primary();
                item.indexes[2] = Index::from_parts(3, &[&"unique", &i])?.unique();
                let result = tx.object_insert_with_options(table, item, false)?;
                assert!(result.entity_was_inserted);
                if changed {
                    assert_eq!(result.old_entity.as_deref(), Some(original[i as usize]));
                } else {
                    let fixed = result.ptr_to_object.unwrap();
                    let mut data = fixed.to_vec();
                    data.extend(tx.select_data_block(table, fixed)?);
                    tx.insert(table, to_index(9, &[&i])?, data)?;
                }
            }
        }
        tx.commit()?;
    }
    let t = e.get_transaction()?;
    for table in tables {
        assert_eq!(t.count(table)?, 12);
        for i in 0i32..3 {
            let baseline = t
                .select::<_, Vec<u8>>(table, to_index(9, &[&i])?)?
                .value()?
                .unwrap();
            let fixed: BlockAddress = baseline[..16].try_into().unwrap();
            for k in [
                key(i)?,
                to_index(2, &[&label, &i])?,
                to_index(3, &[&"unique", &i])?,
            ] {
                let row = t.select::<_, BlockAddress>(table, k)?;
                assert_eq!(row.value()?, Some(fixed));
                assert_eq!(
                    row.object_get::<String>()?.unwrap().entity,
                    expected[i as usize]
                );
            }
            let inner = t.select_data_block(table, fixed)?;
            if !changed {
                assert_eq!(inner, baseline[16..]);
            }
            assert_eq!(inner[..12] == baseline[16..28], !changed || i < 2);
            assert_eq!(
                t.object_get_by_fixed_address::<String>(table, fixed)?
                    .entity,
                expected[i as usize]
            );
        }
    }
    println!("fixed 2 24 {label}");
    Ok(())
}

#[test]
fn memory_object_cases_match_net8() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let actual = run(&e, "memory")?;
    let expected = include_str!("objects-seed.txt")
        .lines()
        .chain(include_str!("objects-edit.txt").lines())
        .chain(include_str!("objects-read.txt").lines());
    let expected = expected.collect::<Vec<_>>();
    for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
        assert_eq!(a, b, "reference line {}", i + 1);
    }
    assert_eq!(actual.len(), expected.len());
    Ok(())
}

#[test]
fn two_participants_keep_identity_and_reuse_capacity() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for action in ["create", "base", "edit", "verify"] {
        pair(&db, action)?;
    }
    Ok(())
}
