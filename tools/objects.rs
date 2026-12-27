use dbreeze::{
    BlockAddress, DBreezeEngine, Result, Transaction,
    data_types::to_index,
    objects::{Identity, ObjectIndex, ObjectWrite},
};
#[path = "../tests/block_cases.rs"]
mod block_cases;
#[path = "../tests/key_types.rs"]
mod key_types;
#[path = "../tests/numeric.rs"]
mod numeric;
#[path = "../tests/object_cases.rs"]
mod object_cases;
const TABLE: &str = "objects";
fn record(entity: &str, id: i32, name: &str, create: bool) -> Result<ObjectWrite<String>> {
    let mut r = ObjectWrite::new(
        entity.into(),
        vec![
            ObjectIndex::new(2, name)?,
            ObjectIndex::new(1, id)?.primary(),
            ObjectIndex::from_parts(3, &[&"unique", &id])?.unique(),
        ],
    );
    r.new_entity = create;
    r.include_old_entity_into_result = true;
    Ok(r)
}
fn key(id: i32) -> Result<Vec<u8>> {
    to_index(1, &[&id])
}
fn read(t: &Transaction, k: Vec<u8>) -> Result<String> {
    Ok(t.select::<_, BlockAddress>(TABLE, k)?
        .object_get::<String>()?
        .map_or_else(|| "-".into(), |o| o.entity))
}
fn dump(t: &Transaction, state: &str) -> Result<()> {
    let mut rows = Vec::new();
    for row in t.select_forward::<Vec<u8>, BlockAddress>(TABLE)? {
        let row = row?;
        rows.push(format!(
            "{}={}",
            dbreeze::utils::BytesProcessing::to_hex(&row.key),
            row.object_get::<String>()?.unwrap().entity
        ));
    }
    println!("{state} {}", rows.join(","));
    Ok(())
}
fn write(
    t: &mut Transaction,
    item: ObjectWrite<String>,
    fast: bool,
    old: Option<BlockAddress>,
) -> Result<Option<BlockAddress>> {
    let entity = item.entity.clone();
    let r = t.object_insert_with_options(TABLE, item, fast)?;
    let link = match (r.ptr_to_object, old) {
        (None, _) => "null",
        (_, None) => "new",
        (Some(a), Some(b)) if a == b => "same",
        _ => "moved",
    };
    println!(
        "write {entity} {} {} {} {link}",
        r.entity_was_inserted as u8,
        r.old_entity_was_found as u8,
        r.old_entity.as_deref().unwrap_or("-")
    );
    Ok(r.ptr_to_object)
}
fn id<T: Identity + std::fmt::Display>(t: &mut Transaction, tag: u8, initial: u32) -> Result<()> {
    let a = t.object_get_new_identity_as::<T>("ids", Some(&[tag]), initial)?;
    let b = t.object_get_new_identity_as::<T>("ids", Some(&[tag]), 0)?;
    println!(
        "id {tag} {a} {b} {}",
        t.select::<_, Vec<u8>>("ids", [tag])?.exists() as u8
    );
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if let Some(action) = args[1].strip_prefix("cases-") {
        let db = if action == "memory" || action == "block-memory" || args[2] == "-" {
            DBreezeEngine::memory()?
        } else {
            DBreezeEngine::open(&args[2])?
        };
        if let Some(op) = action.strip_prefix("pair-") {
            return object_cases::pair(&db, op);
        }
        let lines = if let Some(mode) = action.strip_prefix("block-") {
            block_cases::run(&db, mode)?
        } else if matches!(action, "policy" | "policy-check") {
            block_cases::policy(&db, action == "policy-check")?
        } else if matches!(action, "readd" | "readd-check") {
            block_cases::readd(&db, action == "readd-check")?
        } else if action == "lifetimes" {
            block_cases::lifetimes(&db)?
        } else {
            object_cases::run(&db, action)?
        };
        for line in lines {
            println!("{line}");
        }
        return Ok(());
    }
    if let Some(action) = args[1].strip_prefix("numeric-") {
        let e = if action == "memory" {
            DBreezeEngine::memory()?
        } else {
            DBreezeEngine::open(&args[2])?
        };
        for line in numeric::run(&e, action)? {
            println!("{line}");
        }
        return Ok(());
    }
    if let Some(action) = args[1].strip_prefix("keys-") {
        let db = if action == "memory" {
            DBreezeEngine::memory()?
        } else {
            DBreezeEngine::open(&args[2])?
        };
        let lines = match action {
            "write" | "memory" => key_types::write(&db)?,
            "read" => key_types::read(&db)?,
            _ => panic!("unexpected mode"),
        };
        for line in lines {
            println!("{line}");
        }
        return Ok(());
    }
    let db = DBreezeEngine::open(&args[2])?;
    let mut t = db.get_transaction()?;
    match args[1].as_str() {
        "repeat" => {
            write(&mut t, record("draft", 1, "alpha", true)?, false, None)?;
            write(&mut t, record("second", 1, "beta", false)?, false, None)?;
            write(&mut t, record("transient", 2, "alpha", true)?, false, None)?;
            t.object_remove(TABLE, key(2)?)?;
            t.commit()?;
            dump(&t, "replaced")?;
            write(&mut t, record("rolled", 1, "gamma", false)?, false, None)?;
            t.flush(None)?;
            dump(&t, "dirty")?;
            t.rollback();
            dump(&t, "reset")?;
            let obj = t
                .select::<_, BlockAddress>(TABLE, key(1)?)?
                .object_get::<String>()?
                .unwrap();
            let mut edit = obj.into_write(vec![ObjectIndex::new(1, 1)?.primary()]);
            edit.entity = "third".into();
            edit.include_old_entity_into_result = true;
            write(&mut t, edit, false, None)?;
            t.commit()?;
            dump(&t, "preserved")?;
        }
        "sorter" => {
            t.synchronize_tables(&["sort-*", "ids"])?;
            let mut s = t.random_key_sorter();
            println!("limit {}", s.automatic_flush_limit_quantity_per_table());
            *s.automatic_flush_limit_quantity_per_table() = 1;
            s.insert("sort-a", 1, "a")?;
            s.insert("sort-a", 2, "b")?;
            s.insert("sort-b", 1, "x")?;
            println!(
                "queued {} {} {}",
                db.scheme().if_user_table_exists("sort-a")? as u8,
                db.scheme().if_user_table_exists("sort-b")? as u8,
                t.count("sort-a")?
            );
            let mut s = t.random_key_sorter();
            s.remove("sort-a", 2)?;
            s.insert("sort-a", 1, "c")?;
            s.flush(Some("sort-a"))?;
            println!(
                "flush {} {} {}",
                t.count("sort-a")?,
                t.select::<_, String>("sort-a", 1)?.value()?.unwrap(),
                t.count("sort-b")?
            );
            t.random_key_sorter().flush(None)?;
            println!("all {}", t.count("sort-b")?);
            t.rollback();
            println!("rollback {} {}", t.count("sort-a")?, t.count("sort-b")?);
            id::<i16>(&mut t, 1, 32767)?;
            id::<u16>(&mut t, 2, 65535)?;
            id::<i32>(&mut t, 3, 2147483647)?;
            id::<u32>(&mut t, 4, u32::MAX)?;
            id::<i64>(&mut t, 5, 0)?;
            id::<u64>(&mut t, 6, u32::MAX)?;
            t.commit()?;
            for row in t.select_forward::<Vec<u8>, Vec<u8>>("ids")? {
                let row = row?;
                println!(
                    "counter {} {}",
                    row.key[0],
                    dbreeze::utils::BytesProcessing::to_hex(&row.value()?.unwrap())
                );
            }
        }
        "create" => {
            let addr = write(&mut t, record("one", 1, "alice", true)?, false, None)?.unwrap();
            write(&mut t, record("two", 2, "alice", true)?, false, None)?;
            println!(
                "before {} {}",
                read(&t, key(1)?)?,
                t.object_get_by_fixed_address::<String>(TABLE, addr)?.entity
            );
            t.flush(Some(TABLE))?;
            dump(&t, "flushed")?;
            t.commit()?;
            dump(&t, "base")?;
        }
        "extend" => {
            dump(&t, "base")?;
            let old = t
                .select::<_, BlockAddress>(TABLE, key(1)?)?
                .value()?
                .unwrap();
            write(&mut t, record("one", 1, "alice", false)?, false, Some(old))?;
            let mut modified = record("ONE", 1, "bob", false)?;
            modified.indexes[2] = ObjectIndex::remove(3)?;
            write(&mut t, modified, false, Some(old))?;
            println!("before {}", read(&t, key(1)?)?);
            t.commit()?;
            dump(&t, "changed")?;
            let moved = write(&mut t, record("fast", 1, "bob", false)?, true, Some(old))?.unwrap();
            t.commit()?;
            println!(
                "links {} {}",
                t.object_get_by_fixed_address::<String>(TABLE, old)?.entity,
                t.object_get_by_fixed_address::<String>(TABLE, moved)?
                    .entity
            );
            dump(&t, "fast")?;
            t.object_remove_with_options(TABLE, to_index(2, &[&"alice", &2])?, true)?;
            dump(&t, "buffered")?;
            t.commit()?;
            dump(&t, "extended")?;
        }
        "verify" => {
            dump(&t, "extended")?;
            assert_eq!(read(&t, key(1)?)?, "fast");
            assert_eq!(read(&t, key(2)?)?, "-");
            assert_eq!(t.count(TABLE)?, 3);
        }
        _ => panic!("invalid action"),
    }
    Ok(())
}
