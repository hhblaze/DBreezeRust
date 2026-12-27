use dbreeze::{
    BlockAddress, DBreezeEngine, Decode, Encode, Result, Transaction,
    data_types::{DateTime, DbAscii, DbUnicode, Decimal, Guid},
    objects::ObjectIndex,
    text_search::{Document, TextOperation},
};
use std::collections::BTreeMap;

const INT: &str = "compat-int";
const MASTER: &str = "compat-master";
const BLOCKS: &str = "compat-blocks";
const FIXED: &str = "compat-fixed";
const PARTS: &str = "compat-parts";
const TEXT: &str = "compat-text";
const SORTER: &str = "compat-rks";
const OBJECTS: &str = "compat-objects";
const LIVE: &str = "compat-scheme-live";
const RENAMED: &str = "compat-scheme-renamed";
const SOURCE: &str = "compat-scheme-source";
const TEMP: &str = "compat-scheme-temporary";
const NULLS: &str = "compat-nullable-values";
const DICT: &str = "compat-dictionary";
const SET: &str = "compat-hashset";

fn scalars(tx: &mut Transaction, write: bool) -> Result<()> {
    macro_rules! scalar {
        ($name:literal,$k:expr,$v:expr) => {{
            let table = concat!("compat-type-", $name);
            let key = $k;
            let value = $v;
            if write {
                tx.insert(table, key, value)?;
            } else {
                assert_eq!(tx.count(table)?, 1);
                assert_eq!(
                    tx.select::<_, Vec<u8>>(table, key)?.value()?,
                    Some(value.encode()?),
                    "{table}"
                );
            }
        }};
    }
    scalar!("byte", 7u8, 8u8);
    scalar!("sbyte", -7i8, -8i8);
    scalar!("short", -1234i16, -2345i16);
    scalar!("ushort", 1234u16, 2345u16);
    scalar!("uint", 123456u32, 654321u32);
    scalar!("long", -9876543210i64, 1234567890i64);
    scalar!("ulong", 9876543210u64, 12345678901u64);
    scalar!("float", -12.25f32, 77.5f32);
    scalar!("double", -1234.5f64, 9876.25f64);
    scalar!(
        "decimal",
        Decimal {
            coefficient: -123456789,
            scale: 3
        },
        Decimal {
            coefficient: 987654321,
            scale: 3
        }
    );
    scalar!("string", "ключ-周", "value-ß");
    scalar!("utf8", "utf8-key-周", "utf8-value-ß");
    scalar!(
        "ascii",
        DbAscii("ascii-key".into()),
        DbAscii("ascii-value".into())
    );
    scalar!(
        "unicode",
        DbUnicode("unicode-key-Ж".into()),
        DbUnicode("unicode-value-周".into())
    );
    scalar!("bool", 1, true);
    scalar!("char", 'Ж', '周');
    scalar!(
        "guid",
        Guid(0x11111111_2222_3333_4444_555555555555u128.to_be_bytes()),
        Guid(0xaaaaaaaa_bbbb_cccc_dddd_eeeeeeeeeeeeu128.to_be_bytes())
    );
    for k in 1..=14 {
        if write {
            tx.insert_null(NULLS, k)?;
        } else {
            let row = tx.select::<_, Vec<u8>>(NULLS, k)?;
            assert!(row.exists() && row.value()?.is_none());
        }
    }
    assert_eq!(tx.count(NULLS)?, 14);
    Ok(())
}

fn date(i: u64) -> DateTime {
    DateTime(630822816000000000 + i * 7 * 600000000)
}
fn bytes(i: u8) -> [u8; 5] {
    [i, 0, i.wrapping_mul(3), i.wrapping_mul(7), 90]
}
fn pointer(t: &Transaction, table: &str) -> Result<BlockAddress> {
    Ok(t.select::<_, BlockAddress>(table, 1)?.value()?.unwrap())
}
fn put_base(t: &mut Transaction) -> Result<()> {
    for k in 0..2048 {
        t.insert(INT, k, format!("base-{k:04}"))?;
    }
    for k in 0..256 {
        t.insert("compat-date", date(k), k as i64 * 17)?;
    }
    for k in 0..=255u8 {
        t.insert("compat-bytes", [0, k, 165], bytes(k))?;
    }
    t.insert(PARTS, 1, [0; 24])?;
    t.insert_part(PARTS, 1, [1, 2, 3], 8)?;
    let address = t.insert_data_block(BLOCKS, "compat-ordinary-base")?;
    t.insert(BLOCKS, 1, address)?;
    let fixed = t.insert_data_block_with_fixed_address(FIXED, None, "compat-fixed-base")?;
    t.insert(FIXED, 1, fixed)?;
    {
        let mut top = t.insert_table(MASTER, 1, 0)?;
        for k in 1..=6 {
            top.insert(k, format!("nested-base-{k}"))?;
        }
        top.get_table(100, 1)?.insert(1, 101)?;
        top.get_table(101, 1)?
            .insert_dictionary([(1, "one"), (2, "two")], true)?;
        top.get_table(102, 1)?.insert_hash_set([3, 4], true)?;
    }
    let id = t.object_get_new_identity(OBJECTS, None, 1)?;
    assert_eq!(id, 1);
    t.object_insert(
        OBJECTS,
        [7, 8, 9],
        ObjectIndex::new(1, id)?,
        &[ObjectIndex::new(2, "compat-object")?],
    )?;
    scalars(t, true)?;
    for k in 0..512 {
        t.insert_random_key_sorter(SORTER, k, k * 3)?;
    }
    for k in 0..64 {
        t.remove_random_key_sorter(SORTER, k)?;
    }
    t.insert_dictionary(DICT, None, (0..128).map(|k| (k, k * 11)), false)?;
    t.insert_hash_set(SET, None, 0..128, false)?;
    Ok(())
}

fn put_extended(t: &mut Transaction) -> Result<()> {
    for k in 0..256 {
        t.insert(INT, k, format!("extended-{k:04}"))?;
    }
    for k in 256..512 {
        assert!(t.remove_key(INT, k)?);
    }
    for k in 2048..2304 {
        t.insert(INT, k, format!("added-{k:04}"))?;
    }
    t.insert_part(PARTS, 1, [4, 5], 12)?;
    let address = t.update_data_block(BLOCKS, pointer(t, BLOCKS)?, "compat-ordinary-extended")?;
    t.insert(BLOCKS, 1, address)?;
    let fixed = pointer(t, FIXED)?;
    assert_eq!(
        fixed,
        t.insert_data_block_with_fixed_address(FIXED, Some(fixed), "compat-fixed-next")?
    );
    {
        let mut top = t.insert_table(MASTER, 1, 0)?;
        top.insert(2, "nested-extended-2")?;
        top.insert(7, "nested-added-7")?;
        top.get_table(100, 1)?.insert(2, 202)?;
    }
    for k in 64..96 {
        t.remove_random_key_sorter(SORTER, k)?;
    }
    for k in 512..640 {
        t.insert_random_key_sorter(SORTER, k, k * 5)?;
    }
    t.insert_dictionary(DICT, None, (64..192).map(|k| (k, k * 13)), true)?;
    t.insert_hash_set(SET, None, 64..192, true)?;
    Ok(())
}

fn text(t: &mut Transaction, extended: bool) -> Result<()> {
    let ids = (0i32..160).map(|i| i.encode().unwrap()).collect::<Vec<_>>();
    let groups = ["group0", "group1", "group2", "group3"];
    let mut docs = Vec::new();
    for (i, key) in ids.iter().enumerate() {
        if !extended {
            if i >= 128 {
                break;
            }
            docs.push(Document::new(
                key,
                if i % 2 == 0 {
                    "compatibility prefixable even"
                } else {
                    "compatibility prefixable odd"
                },
                groups[i % 4],
            ));
        } else if i < 32 {
            docs.push(Document::new(key, "updated searchable", "extended"));
        } else if i < 48 {
            docs.push(Document {
                op: TextOperation::RemoveAll,
                ..Document::new(key, "", "")
            });
        } else if i >= 128 {
            docs.push(Document::new(key, "compatibility added", "extended"));
        }
    }
    t.text_batch(TEXT, &docs)
}

fn resources(extended: bool) -> BTreeMap<String, Option<Vec<u8>>> {
    let items = [
        ("null", None),
        ("empty", Some(vec![])),
        ("value", Some(vec![1, 2, 3])),
        (
            "update",
            Some(if extended { vec![40, 41] } else { vec![4] }),
        ),
        if extended {
            ("added", Some(vec![6, 7]))
        } else {
            ("remove", Some(vec![5]))
        },
        ("prefix-a", Some(vec![if extended { 100 } else { 10 }])),
        ("prefix-empty", Some(vec![])),
        ("prefix-null", None),
        ("prefix-z", Some(vec![26])),
    ];
    items
        .into_iter()
        .map(|(k, v)| (format!("compat-resource-{k}"), v))
        .collect()
}

fn write(db: &DBreezeEngine, extended: bool) -> Result<()> {
    {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["compat-*"])?;
        if extended {
            put_extended(&mut t)?;
        } else {
            put_base(&mut t)?;
        }
        text(&mut t, extended)?;
        t.commit()?;
    }
    let r = db.resources();
    if extended {
        r.insert("compat-resource-update", [40, 41])?;
        r.remove("compat-resource-remove")?;
        r.insert("compat-resource-added", [6, 7])?;
        r.insert("compat-resource-prefix-a", [100])?;
        db.scheme().rename_table(LIVE, RENAMED)?;
        {
            let mut t = db.get_transaction()?;
            t.insert(TEMP, 1, 1)?;
            t.commit()?;
        }
        db.scheme().delete_table(TEMP)?;
    } else {
        {
            let mut t = db.get_transaction()?;
            t.insert(SOURCE, 1, "scheme-value")?;
            t.commit()?;
        }
        db.scheme().rename_table(SOURCE, LIVE)?;
        for (k, v) in resources(false) {
            if let Some(b) = v {
                r.insert(&k, b)?;
            } else {
                r.insert(&k, None::<i32>)?;
            }
        }
    }
    Ok(())
}

fn verify(db: &DBreezeEngine, extended: bool) -> Result<()> {
    let mut t = db.get_transaction()?;
    let mut ints = t.select_forward::<i32, String>(INT)?;
    for k in 0..if extended { 2304 } else { 2048 } {
        let group = match k {
            0..256 if extended => "extended",
            256..512 if extended => continue,
            2048.. => "added",
            _ => "base",
        };
        let row = ints.next().unwrap()?;
        assert_eq!(row.key, k);
        assert_eq!(row.value()?, Some(format!("{group}-{k:04}")));
    }
    assert!(ints.next().is_none());
    drop(ints);
    assert_eq!(t.count("compat-date")?, 256);
    assert_eq!(t.count("compat-bytes")?, 256);
    for k in 0..=255u8 {
        assert_eq!(
            t.select::<_, i64>("compat-date", date(k.into()))?.value()?,
            Some(i64::from(k) * 17)
        );
        assert_eq!(
            t.select::<_, [u8; 5]>("compat-bytes", [0, k, 165])?
                .value()?,
            Some(bytes(k))
        );
    }
    let mut parts = [0; 24];
    parts[8..11].copy_from_slice(&[1, 2, 3]);
    if extended {
        parts[12..14].copy_from_slice(&[4, 5]);
    }
    assert_eq!(t.select::<_, [u8; 24]>(PARTS, 1)?.value()?, Some(parts));
    assert_eq!(
        String::decode(&t.select_data_block(BLOCKS, pointer(&t, BLOCKS)?)?)?,
        if extended {
            "compat-ordinary-extended"
        } else {
            "compat-ordinary-base"
        }
    );
    assert_eq!(
        t.select_data_block_with_fixed_address::<String>(FIXED, pointer(&t, FIXED)?)?,
        if extended {
            "compat-fixed-next"
        } else {
            "compat-fixed-base"
        }
    );
    let nested = t.select_table(MASTER, 1, 0)?;
    for i in 1..=if extended { 7 } else { 6 } {
        let value = match i {
            2 if extended => "nested-extended-2".into(),
            7 => "nested-added-7".into(),
            _ => format!("nested-base-{i}"),
        };
        assert_eq!(nested.select::<String>(i)?, Some(value));
    }
    let child = nested.get_table(100, 1)?;
    assert_eq!(child.select::<i32>(1)?, Some(101));
    assert_eq!(child.select::<i32>(2)?, extended.then_some(202));
    assert_eq!(
        nested
            .get_table(101, 1)?
            .select_dictionary::<i32, String>()?,
        [(1, Some("one".into())), (2, Some("two".into()))].into()
    );
    assert_eq!(
        nested.get_table(102, 1)?.select_hash_set::<i32>()?,
        [3, 4].into()
    );
    let key = ObjectIndex::new(1, 1i64)?.bytes();
    let address = t.select::<_, BlockAddress>(OBJECTS, key)?.value()?.unwrap();
    assert_eq!(
        t.object_get_by_fixed_address::<Vec<u8>>(OBJECTS, address)?
            .entity,
        [7, 8, 9]
    );
    scalars(&mut t, false)?;
    let sorted = if extended { 96..640 } else { 64..512 };
    assert_eq!(t.count(SORTER)?, sorted.len() as u64);
    for k in sorted {
        assert_eq!(
            t.select::<_, i32>(SORTER, k)?.value()?,
            Some(k * if k >= 512 { 5 } else { 3 })
        );
    }
    let keys = if extended { 64..192 } else { 0..128 };
    assert_eq!(
        t.select_dictionary::<i32, i32>(DICT, None)?,
        keys.clone()
            .map(|k| (k, Some(k * if extended { 13 } else { 11 })))
            .collect()
    );
    assert_eq!(t.select_hash_set::<i32>(SET, None)?, keys.collect());
    let ids = |contains: &str, exact: &str| {
        t.text_search(TEXT, contains, exact, false)?
            .document_ids()
            .map(|id| i32::decode(&id))
            .collect::<Result<Vec<_>>>()
    };
    assert_eq!(
        ids("pref", "")?,
        ((if extended { 48 } else { 0 })..128)
            .rev()
            .collect::<Vec<_>>()
    );
    if extended {
        assert_eq!(
            ids("", "extended")?,
            (0..32).chain(128..160).rev().collect::<Vec<_>>()
        );
    } else {
        assert_eq!(
            ids("", "group1")?,
            (0..128).filter(|i| i % 4 == 1).rev().collect::<Vec<_>>()
        );
    }
    let r = db.resources();
    let expected = resources(extended);
    for prefix in ["compat-resource-", "compat-resource-prefix-"] {
        assert_eq!(
            r.select_starts_with::<Vec<u8>>(prefix, Default::default())?,
            expected
                .clone()
                .into_iter()
                .filter(|(k, _)| k.starts_with(prefix))
                .collect::<Vec<_>>()
        );
    }
    let scheme = if extended { RENAMED } else { LIVE };
    assert!(db.scheme().if_user_table_exists(scheme)?);
    assert!(
        !db.scheme()
            .if_user_table_exists(if extended { LIVE } else { SOURCE })?
    );
    assert!(!db.scheme().if_user_table_exists(TEMP)?);
    assert_eq!(
        t.select::<_, String>(scheme, 1)?.value()?.as_deref(),
        Some("scheme-value")
    );
    Ok(())
}

/// Recovery must route journal-b through its configured alternative location.
pub fn journal(path: &std::path::Path, create: bool) -> Result<()> {
    assert_eq!(path.exists(), !create);
    let db = DBreezeEngine::with_config(dbreeze::Configuration {
        folder: Some(path.into()),
        alternative_locations: vec![("journal-b".into(), Some(path.join("alternative")))],
        notify_ahead_when_write_table_possible_deadlock: false,
        ..Default::default()
    })?;
    let mut t = db.get_transaction()?;
    if create {
        t.synchronize_tables(&["journal-a", "journal-b"])?;
        t.insert("journal-a", 1, "a")?;
        t.insert("journal-b", 2, "b")?;
        t.commit()?;
        panic!("journal crash hook did not fire");
    }
    assert_eq!(
        t.select::<_, String>("journal-a", 1)?.value()?.as_deref(),
        Some("a")
    );
    assert_eq!(
        t.select::<_, String>("journal-b", 2)?.value()?.as_deref(),
        Some("b")
    );
    Ok(())
}

pub fn run(db: &DBreezeEngine, action: &str) -> Result<()> {
    match action {
        "create" => write(db, false),
        "extend" => write(db, true),
        "verify-base" => verify(db, false),
        "verify-extended" => verify(db, true),
        _ => panic!("invalid disk action"),
    }
}
