use dbreeze::{
    DBreezeEngine, Encode, Result,
    data_types::{DbText, DbUtf8},
    objects::{Net8Object, Net8ObjectInsertResult, ObjectIndex as Index},
    utils::BytesProcessing,
};
use std::time::{SystemTime, UNIX_EPOCH};
#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

type Item = Net8Object<Option<Vec<u8>>>;
type Outcome = Net8ObjectInsertResult<Option<Vec<u8>>>;
fn hex(value: Option<&[u8]>) -> String {
    value.map_or_else(
        || "-".into(),
        |v| format!("x{}", BytesProcessing::to_hex(v)),
    )
}
fn flags(x: &Index) -> String {
    format!(
        "{}{}",
        u8::from(x.primary_index),
        u8::from(x.append_primary)
    )
}
fn status(x: &Item) -> String {
    let indexes = x.indexes_net8().map_or_else(
        || "-".into(),
        |v| format!("x{}", v.iter().map(flags).collect::<Vec<_>>().join(",")),
    );
    format!(
        "{}{} {} {indexes}",
        u8::from(x.item.new_entity),
        u8::from(x.item.include_old_entity_into_result),
        hex(x.item.entity.as_deref())
    )
}
fn result(r: &Outcome, bytes: bool) -> String {
    let link = if bytes {
        hex(r.ptr_to_object.as_deref())
    } else {
        r.ptr_to_object
            .as_ref()
            .map_or_else(|| "-".into(), |x| format!("p{}", x.len()))
    };
    format!(
        "{}{} {} {link}",
        u8::from(r.entity_was_inserted),
        u8::from(r.old_entity_was_found),
        hex(r.old_entity.as_deref())
    )
}
fn members() -> Result<()> {
    for i in 0u8..16 {
        let mut item = Item::default();
        let mut r = Outcome::default();
        println!("default {i} {} {}", status(&item), result(&r, true));
        item.item.entity = (i & 1 != 0).then(|| vec![i, 0, 9]);
        r.old_entity = item.item.entity.clone();
        item.item.new_entity = i & 2 != 0;
        r.old_entity_was_found = item.item.new_entity;
        item.item.include_old_entity_into_result = i & 4 != 0;
        r.entity_was_inserted = item.item.include_old_entity_into_result;
        item.set_indexes_net8((i & 8 != 0).then(Vec::new));
        r.ptr_to_object = match i % 4 {
            0 => None,
            1 => Some(vec![]),
            2 => Some(vec![i]),
            _ => Some(vec![0; 16]),
        };
        if item.indexes_net8().is_some() && i % 2 > 0 {
            item.item.indexes.push(Index::new(1, 1)?.primary());
        }
        println!("fields {i} {} {}", status(&item), result(&r, true));
    }
    let null = None::<String>;
    let wrapper = DbText::<DbUtf8>::new(None);
    let variants: [Option<&[&dyn Encode]>; 9] = [
        None,
        Some(&[]),
        Some(&[&null]),
        Some(&[&[0u8; 0]]),
        Some(&[&""]),
        Some(&[&1]),
        Some(&[&1, &null, &"x"]),
        Some(&[&wrapper]),
        Some(&[&"a", &2, &3i16]),
    ];
    for n in [0, 1, 2, 127, 254, 255] {
        for (i, v) in variants.into_iter().enumerate() {
            let mut idx = match Index::from_parts_net8(n, v) {
                Ok(idx) => idx,
                Err(_) if n == 0 => {
                    println!("index {n} {i} Exception");
                    continue;
                }
                Err(e) => return Err(e),
            };
            let before = flags(&idx);
            idx.append_primary = !idx.append_primary;
            idx.primary_index = true;
            println!("index {n} {i} {before} {}", flags(&idx));
        }
    }
    Ok(())
}
fn zero(db: &DBreezeEngine, m: &str) -> Result<()> {
    for mode in 0..4 {
        let table = format!("zero-{mode}");
        let result = match Index::from_parts_net8(0, Some(&[&88u8])) {
            Err(_) => "Exception".to_owned(),
            Ok(mut index) => {
                index.primary_index = mode < 2;
                index.append_primary = mode % 2 == 0;
                flags(&index)
            }
        };
        let exists = if db.scheme().if_user_table_exists(&table)? {
            "True"
        } else {
            "False"
        };
        println!("zero {m} {mode} {result} {exists}");
    }
    Ok(())
}
const DATA: [Option<&[u8]>; 6] = [
    None,
    Some(&[]),
    Some(&[1, 2, 3]),
    Some(&[7, 8, 9]),
    Some(&[1]),
    Some(&[90, 91, 92, 93, 94, 95, 96, 97, 98]),
];
fn keys(suffix: u8) -> Result<Vec<Index>> {
    Ok(vec![
        Index::new(1, 8u8)?.primary(),
        Index::new(2, suffix)?,
        Index::new(3, 255u8)?.unique(),
    ])
}
fn record(i: usize, suffix: u8) -> Result<Item> {
    let mut item = Item::default();
    item.item.entity = DATA[i].map(<[u8]>::to_vec);
    item.item.include_old_entity_into_result = true;
    item.set_indexes_net8(Some(keys(suffix)?));
    Ok(item)
}
fn opt(item: Option<Item>) -> String {
    item.as_ref().map_or_else(|| "_".into(), status)
}
fn print(tx: &dbreeze::Transaction<'_>, table: &str, old: &[u8]) -> Result<String> {
    let at = |key: &[u8]| -> Result<String> {
        let row = tx.select::<_, Vec<u8>>(table, key)?;
        Ok(opt(row.object_get_converted_net8::<Vec<u8>>()?))
    };
    let original = opt(tx.object_get_by_link_net8::<Vec<u8>>(table, Some(old))?);
    Ok(format!(
        "{} {} {} {} {} {original}",
        tx.count(table)?,
        at(&[1, 8])?,
        at(&[2, 10, 8])?,
        at(&[2, 20, 8])?,
        at(&[3, 255])?
    ))
}
fn changes(db: &DBreezeEngine, m: &str) -> Result<()> {
    for variant in 0..2 {
        for i in 0..DATA.len() {
            for op in 0..8 {
                let fast = variant != 0;
                let table = format!("object-{variant}-{i}-{op}");
                let label = format!("{m} {variant} {i} {op}");
                let p = {
                    let mut tx = db.get_transaction()?;
                    let r: Outcome = tx
                        .object_insert_net8(&table, &mut record(i, 10)?, fast)?
                        .into();
                    let p = r.ptr_to_object.as_ref().unwrap();
                    println!(
                        "create {label} {} {}",
                        result(&r, false),
                        print(&tx, &table, p)?
                    );
                    tx.commit()?;
                    r.ptr_to_object.unwrap()
                };
                {
                    let mut tx = db.get_transaction()?;
                    tx.values_lazy_loading_is_on = i % 2 == 0;
                    println!("before {label} {}", print(&tx, &table, &p)?);
                    let mut item = match op {
                        1 => tx
                            .select::<_, Vec<u8>>(&table, [1u8, 8])?
                            .object_get_converted_net8::<Vec<u8>>()?
                            .unwrap(),
                        2 => tx
                            .object_get_by_link_net8::<Vec<u8>>(&table, Some(&p))?
                            .unwrap(),
                        _ => record(i, 10)?,
                    };
                    if op != 0 {
                        item.item.entity = DATA[(i + 1) % DATA.len()].map(<[u8]>::to_vec);
                        item.set_indexes_net8(Some(keys(20)?));
                        item.item.include_old_entity_into_result = op != 6;
                        item.item.new_entity = op == 3;
                    }
                    let changed: Outcome = tx.object_insert_net8(&table, &mut item, fast)?.into();
                    println!(
                        "change {label} {} {}",
                        result(&changed, false),
                        print(&tx, &table, &p)?
                    );
                    match op {
                        4 => tx.object_remove_net8(&table, Some(&[1, 8]), fast)?,
                        5 => tx.object_remove_net8(&table, Some(&[2, 20, 8]), fast)?,
                        6 => tx.object_remove_net8(&table, None, fast)?,
                        _ => {}
                    }
                    tx.random_key_sorter().flush(Some(&table))?;
                    println!("flushed {label} {}", print(&tx, &table, &p)?);
                    if op == 7 { tx.rollback() } else { tx.commit()? }
                }
                let mut read = db.get_transaction()?;
                println!("final {label} {}", print(&read, &table, &p)?);
                read.object_remove_net8(&table, Some(&[3, 255]), fast)?;
                read.commit()?;
                println!("removed {label} {}", print(&read, &table, &p)?);
            }
        }
    }
    Ok(())
}
fn lookup(db: &DBreezeEngine, m: &str) -> Result<()> {
    let table = "raw-object";
    let mut tx = db.get_transaction()?;
    let p = tx
        .object_insert_net8(table, &mut record(2, 10)?, false)?
        .ptr_to_object
        .unwrap();
    let mut high = p;
    high[0] = 255;
    let mut nil = p;
    nil[12] = 128;
    let addresses = [
        None,
        Some(vec![]),
        Some(vec![1]),
        Some(p[..15].to_vec()),
        Some(vec![0; 16]),
        Some(p.to_vec()),
        Some(high.to_vec()),
        Some(nil.to_vec()),
        Some([p.as_slice(), &[1, 2]].concat()),
    ];
    for (i, a) in addresses.iter().enumerate() {
        tx.insert(table, [9, i as u8], a)?;
    }
    tx.commit()?;
    for lazy in [true, false] {
        tx.values_lazy_loading_is_on = lazy;
        for i in 0..=addresses.len() {
            let a = addresses.get(i).and_then(Option::as_deref);
            let row = tx.select::<_, Vec<u8>>(table, [9, i as u8])?;
            let observe = |value: Result<Option<Item>>| match value {
                Ok(item) => Ok(opt(item)),
                Err(e)
                    if dbreeze::utils::FieldError::from_io(&e)
                        == Some(dbreeze::utils::FieldError::Argument) =>
                {
                    Ok("ArgumentException".to_owned())
                }
                Err(e) => Err(e),
            };
            let first = observe(row.object_get_converted_net8::<Vec<u8>>())?;
            let second = observe(tx.object_get_by_link_net8::<Vec<u8>>(table, a))?;
            let last = observe(tx.object_get_by_link_net8::<Vec<u8>>("absent", a))?;
            println!(
                "lookup {m} {} {i} {first} {second} {last}",
                if lazy { "True" } else { "False" }
            );
        }
    }
    Ok(())
}
fn snapshot(tx: &mut dbreeze::Transaction<'_>, table: &str) -> Result<String> {
    tx.random_key_sorter().flush(Some(table))?;
    let mut keys = Vec::new();
    for row in tx.select_forward::<Vec<u8>, Vec<u8>>(table)? {
        keys.push(hex(Some(&row?.key)));
    }
    Ok(format!("K{}", keys.join(",")))
}
fn check_input(db: &DBreezeEngine, m: &str) -> Result<()> {
    for variant in 0..2 {
        for i in 0..16 {
            let table = format!("input-{variant}-{i}");
            let mut tx = db.get_transaction()?;
            let pk = Index::new(1, 10u8)?.primary();
            let empty = Index::remove(2)?.primary();
            let second = Index::new(3, 30u8)?;
            let unique = Index::new(4, 40u8)?.unique();
            let list = match i {
                0 | 1 => None,
                2 => Some(vec![]),
                3 => Some(vec![pk.clone(), empty]),
                4 => Some(vec![empty]),
                5 => Some(vec![second.clone()]),
                6 => Some(vec![unique]),
                7 => Some(vec![empty, second.clone(), unique]),
                8 => Some(vec![pk.clone(), second.clone(), Index::new(3, 31u8)?]),
                9 => Some(vec![
                    pk.clone(),
                    second.clone(),
                    unique,
                    Index::new(4, 41u8)?,
                ]),
                10 => Some(vec![Index::from_parts_net8(6, Some(&[]))?]),
                11 => Some(vec![Index::remove(6)?]),
                12 => Some(vec![Index::new(6, [0u8; 0])?.primary(), second.clone()]),
                13 => Some(vec![pk.clone(), Index::from_parts_net8(6, Some(&[]))?]),
                14 => Some(vec![unique, Index::remove(2)?]),
                _ => Some(vec![empty, unique]),
            };
            let mut item = Item::default();
            item.item.entity = Some(vec![1, 2]);
            item.item.new_entity = variant != 0;
            item.set_indexes_net8(list);
            let first = match tx.object_insert_nullable_net8(
                &table,
                (i != 0).then_some(&mut item),
                false,
            ) {
                Ok(r) => result(&r, false),
                Err(e) if dbreeze::exceptions::DBreezeException::from_io(&e).is_some() => {
                    "DBreezeException".to_owned()
                }
                Err(e) => dbreeze::utils::FieldError::from_io(&e)
                    .map_or("Exception", |field| field.exception_name())
                    .to_owned(),
            };
            let keys = snapshot(&mut tx, &table)?;
            let after = item
                .item
                .indexes
                .into_iter()
                .find(|idx| idx.number == 3)
                .unwrap_or(second);
            let mut retry = Item::default();
            retry.item.entity = Some(vec![3]);
            retry.set_indexes_net8(Some(vec![pk, after]));
            let next = result(
                &tx.object_insert_nullable_net8(&table, Some(&mut retry), false)?,
                false,
            );
            println!(
                "input {m} {variant} {i} {first} {keys} {next} {}",
                snapshot(&mut tx, &table)?
            );
            tx.rollback();
        }
    }
    Ok(())
}
fn aliases(db: &DBreezeEngine, m: &str) -> Result<()> {
    use dbreeze::storage::StorageBuffer;
    for i in 0..4 {
        let table = format!("alias-{i}");
        let pk = StorageBuffer::new(vec![10, 20]);
        let part = StorageBuffer::new(vec![30, 40]);
        let end = StorageBuffer::new(vec![50]);
        let primary =
            Index::from_buffers_net8(1, &[pk.clone(), end.clone()][..1 + (i & 1)])?.primary();
        let second = Index::from_buffers_net8(2, &[part.clone(), end.clone()][..1 + (i >> 1)])?;
        let unique = Index::from_buffers_net8(3, &[part.clone(), end.clone()])?.unique();
        let mut item = Item::default();
        item.item.entity = Some(vec![9]);
        item.set_indexes_net8(Some(vec![primary, second, unique]));
        let mut tx = db.get_transaction()?;
        for j in 0u8..3 {
            let change = |n: u8| -> Result<()> {
                pk.overwrite(0, &[10 + n])?;
                part.overwrite(1, &[40 + n])?;
                end.overwrite(0, &[50 + n])
            };
            change(j * 2 + 1)?;
            let r = tx.object_insert_nullable_net8(&table, Some(&mut item), false)?;
            change(j * 2 + 2)?;
            println!(
                "alias {m} {i} {j} {} {}",
                result(&r, false),
                snapshot(&mut tx, &table)?
            );
            tx.commit()?;
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let folder = format!(
        ".artifacts/object-members/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (m, path) in [
        ("m", "memory".into()),
        ("d", format!("{folder}/d")),
        ("r", format!("remote={folder}/r")),
    ] {
        let db = scan_store::open(&path)?;
        if m == "m" {
            members()?;
        }
        check_input(&db, m)?;
        aliases(&db, m)?;
        zero(&db, m)?;
        lookup(&db, m)?;
        changes(&db, m)?;
    }
    Ok(())
}
