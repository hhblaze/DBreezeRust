use dbreeze::{
    Configuration, DBreezeEngine, Result, Scan, Transaction,
    text_search::{
        Document, Net8TextSearchConfiguration as Config, TextOperation, WabiStreamCrypto,
    },
    utils::{BytesProcessing, FieldError},
};
use std::sync::Arc;
fn hex(b: &[u8]) -> String {
    BytesProcessing::to_hex(b)
}
fn outcome<T>(v: Result<T>, show: impl FnOnce(T) -> String) -> String {
    match v {
        Ok(value) => show(value),
        Err(e) => match FieldError::from_io(&e) {
            Some(kind) => kind.exception_name().into(),
            None if matches!(
                e.to_string().as_str(),
                "missing encryptor" | "missing text encryptor"
            ) =>
            {
                "Exception".into()
            }
            None => panic!("unexpected error {e}"),
        },
    }
}
fn call(value: Result<()>) -> String {
    outcome(value, |_| "ok".into())
}
fn read(t: &Transaction<'_>, name: Option<&str>, ids: Option<&[Option<&[u8]>]>) -> String {
    outcome(t.text_get_documents_searchables_net8(name, ids), |rows| {
        let content = rows
            .into_iter()
            .map(|(key, words)| {
                assert!(
                    ids.unwrap()
                        .iter()
                        .flatten()
                        .any(|id| std::ptr::eq(*id, key))
                );
                let names = words
                    .into_iter()
                    .map(|s| hex(s.as_bytes()))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{}={names}", hex(key))
            })
            .collect::<Vec<_>>()
            .join("|");
        format!("[{content}]")
    })
}
fn state(t: &Transaction<'_>, name: &str) -> Result<String> {
    let mut s = t.text_search_table_net8(name)?;
    let q = s.block_or(Some("alp"), Some("red green blue"), false);
    let query = outcome(
        s.document_ids(&q).and_then(|rows| {
            rows.map(|v| v.map(|id| hex(&id)))
                .collect::<Result<Vec<_>>>()
        }),
        |ids| ids.join(","),
    );
    let two = [2u8];
    let other = [2u8];
    let words = read(
        t,
        Some(name),
        Some(&[Some(&two), Some(&[1]), Some(&other), Some(&[3])]),
    );
    let marker = t.select::<_, i32>(name, 14u8)?.value()?.unwrap_or_default();
    let ids = t.select_table(name, 1u8, 0)?.count();
    let tokens = t.select_table(name, 3u8, 0)?.count();
    Ok(format!("{words} [{query}] {marker} {ids} {tokens}"))
}
fn open(cfg: Config) -> Result<DBreezeEngine> {
    DBreezeEngine::with_config(Configuration {
        text_search_config: cfg.into(),
        ..Default::default()
    })
}
fn settings(encrypted: bool) -> Config {
    Config {
        use_text_encryptor: encrypted,
        text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[0; 16], [0; 16]).unwrap())),
        maximal_word_size: 5,
        quantity_of_words_in_block: 3,
        minimal_block_reserve_in_bytes: 128,
    }
}
fn seed(t: &mut Transaction<'_>) -> Result<()> {
    t.text_insert_net8(Some("s"), Some(&[1]), Some(""), Some("red alpha"), false, 3)?;
    t.text_insert_net8(Some("s"), Some(&[3]), Some(""), Some("green"), false, 3)
}
fn cases(encrypted: bool, later: bool) -> Result<()> {
    let m = format!("{}{}", encrypted as u8, later as u8);
    let db = open(settings(encrypted))?;
    let name = Some("s");
    {
        let mut t = db.get_transaction()?;
        seed(&mut t)?;
        println!("fresh {m} {}", state(&t, "s")?);
        t.commit()?;
    }
    for (op, label) in ["insert", "append", "remove", "clear", "flag"]
        .iter()
        .enumerate()
    {
        let mut seq = 0;
        for min in [i32::MIN, 0, 3, 4, 6, i32::MAX] {
            for text in [
                None,
                Some(""),
                Some("  "),
                Some("red"),
                Some("alpine"),
                Some("Blue RED"),
                Some("alp\t  ёжик"),
                Some("green 🌍sky"),
                Some("abcdefghijkl"),
                Some("αβγ ab"),
            ] {
                let prefix = match seq % 3 {
                    0 => Some("bravo"),
                    1 => None,
                    _ => Some(""),
                };
                let id = [1 + seq % 2];
                let key = Some(id.as_slice());
                {
                    let mut t = db.get_transaction()?;
                    match op {
                        0 => t.text_insert_net8(name, key, prefix, text, later, min)?,
                        1 | 4 => {
                            t.text_append_net8(name, key, prefix, text, later, min, op == 4)?
                        }
                        2 => t.text_remove_net8(name, key, text, later, min)?,
                        _ => t.text_remove_all_net8(name, key, later)?,
                    }
                    print!("{label} {m} {seq} {} ", state(&t, "s")?);
                    t.commit()?;
                }
                if later {
                    db.wait_for_text_indexing()?;
                }
                let t = db.get_transaction()?;
                println!("{}", state(&t, "s")?);
                seq += 1;
            }
        }
    }
    {
        let mut t = db.get_transaction()?;
        println!(
            "read {m} {} {} {} {} {} {} {}",
            read(&t, name, None),
            read(&t, name, Some(&[])),
            read(&t, name, Some(&[None])),
            read(&t, name, Some(&[Some(&[])])),
            read(&t, Some("unknown"), Some(&[Some(&[1])])),
            read(&t, None, Some(&[])),
            read(&t, Some(""), Some(&[]))
        );
        t.text_insert_net8(name, Some(&[1]), Some(""), Some("blue"), false, 3)?;
        t.text_append_net8(name, Some(&[1]), Some(""), Some("green"), false, 3, false)?;
        t.text_remove_all_net8(name, Some(&[3]), false)?;
        println!("undo {m} before {}", state(&t, "s")?);
        t.rollback();
    }
    let t = db.get_transaction()?;
    println!("undo {m} after {}", state(&t, "s")?);
    Ok(())
}
fn controls(encrypted: bool) -> Result<()> {
    for op in 0..4 {
        for name in [None, Some(""), Some("s")] {
            for id in [None, Some([].as_slice()), Some([1].as_slice())] {
                let db = open(settings(encrypted))?;
                let mut t = db.get_transaction()?;
                let write = call(match op {
                    0 => t.text_insert_net8(name, id, None, Some("red"), false, 3),
                    1 => t.text_append_net8(name, id, None, Some("red"), false, -4, true),
                    2 => t.text_remove_net8(name, id, Some("red"), false, 3),
                    _ => t.text_remove_all_net8(name, id, false),
                });
                let commit = call(t.commit());
                println!(
                    "empty {} {op} {} {} {write} {commit} {} {}",
                    encrypted as u8,
                    name.map_or(-1, |s| s.len() as i32),
                    id.map_or(-1, |s| s.len() as i32),
                    read(&t, Some("s"), Some(&[Some(&[]), Some(&[1])])),
                    t.select::<_, i32>("s", 14u8)?.value()?.unwrap_or_default()
                );
            }
        }
    }
    Ok(())
}
fn options() -> Result<()> {
    fn dump(c: &Config, tag: &str) {
        println!(
            "settings {tag} {} {} {} {} {}",
            c.maximal_word_size,
            c.quantity_of_words_in_block,
            c.minimal_block_reserve_in_bytes,
            c.use_text_encryptor as u8,
            c.text_encryptor.is_some() as u8
        );
    }
    dump(&Config::default(), "initial");
    for n in [i32::MIN, -1, 0, 1, 3, 8, 90, 1000, i32::MAX] {
        dump(
            &Config {
                maximal_word_size: n,
                quantity_of_words_in_block: n,
                minimal_block_reserve_in_bytes: n,
                ..settings(true)
            },
            &n.to_string(),
        );
        for k in 0..3 {
            if k == 2 && n == i32::MAX {
                continue;
            }
            let mut cfg = settings(false);
            match k {
                0 => cfg.maximal_word_size = n,
                1 => cfg.quantity_of_words_in_block = n,
                _ => cfg.minimal_block_reserve_in_bytes = n,
            }
            let reserve = cfg.minimal_block_reserve_in_bytes.max(0) as usize;
            let db = open(cfg)?;
            let stage;
            let mut commit = "-".to_owned();
            {
                let mut t = db.get_transaction()?;
                stage = call(t.text_insert_net8(
                    Some("s"),
                    Some(&[1]),
                    Some("abcdefghijklmn"),
                    Some("red blue"),
                    false,
                    3,
                ));
                if stage == "ok" {
                    commit = call(t.commit());
                }
            }
            let t = db.get_transaction()?;
            let blocks = t.select_table("s", 10u8, 0)?;
            let data = read(&t, Some("s"), Some(&[Some(&[1])]));
            let mut large = true;
            for r in blocks.scan::<u32, Vec<u8>>(Scan::default()) {
                large &= r?.value()?.unwrap().len() >= reserve;
            }
            println!(
                "limit {k} {n} {stage} {commit} {data} {} {}",
                blocks.count(),
                large as u8
            );
        }
    }
    Ok(())
}
fn migrate() -> Result<()> {
    for encrypt in [false, true] {
        for cipher in [false, true] {
            for from in [None, Some(""), Some("s"), Some("empty")] {
                for to in [None, Some(""), Some("s"), Some("dest"), Some("full")] {
                    let mut cfg = settings(encrypt);
                    if !cipher {
                        cfg.text_encryptor = None;
                    }
                    let db = open(cfg)?;
                    if cipher {
                        let mut t = db.get_transaction()?;
                        seed(&mut t)?;
                        t.commit()?;
                    }
                    {
                        let mut t = db.get_transaction()?;
                        t.insert("full", 1i32, 2i32)?;
                        t.commit()?;
                    }
                    let status;
                    {
                        let mut t = db.get_transaction()?;
                        status = call(t.support_migration_encrypt_text_search_table(from, to));
                        if status == "ok" {
                            t.commit()?;
                        }
                    }
                    let t = db.get_transaction()?;
                    println!(
                        "migrate {} {} {} {} {status} {}",
                        encrypt as u8,
                        cipher as u8,
                        from.unwrap_or("-"),
                        to.unwrap_or("-"),
                        state(&t, "dest")?
                    );
                }
            }
        }
    }
    Ok(())
}
fn repeat(encrypted: bool) -> Result<()> {
    for op in 0..6 {
        let db = open(settings(encrypted))?;
        {
            let mut t = db.get_transaction()?;
            t.text_append_net8(
                Some("s"),
                Some(&[1]),
                Some(""),
                Some("red"),
                false,
                3,
                op & 1 != 0,
            )?;
            if op < 4 {
                t.commit()?;
            } else {
                t.rollback();
            }
            let before = state(&t, "s")?;
            if op >= 2 {
                t.text_insert_net8(Some("s"), Some(&[2]), Some(""), Some("blue"), false, 3)?;
            }
            let status = call(t.commit());
            print!("cycle {} {op} {status} {before} ", encrypted as u8);
        }
        let t = db.get_transaction()?;
        println!("{}", state(&t, "s")?);
    }
    Ok(())
}
fn layout(t: &Transaction<'_>, tag: &str) -> Result<()> {
    layout_lines(t, tag, "")
}
fn layout_lines(t: &Transaction<'_>, tag: &str, group: &str) -> Result<()> {
    let rows = |k: u8| -> Result<String> {
        let mut pairs = Vec::new();
        for row in t
            .select_table("s", k, 0)?
            .scan::<Vec<u8>, Vec<u8>>(Scan::default())
        {
            let row = row?;
            pairs.push(format!("{}={}", hex(&row.key), hex(&row.value()?.unwrap())));
        }
        Ok(pairs.join("|"))
    };
    let number =
        |k: i32| -> Result<u32> { Ok(t.select::<_, u32>("s", k)?.value()?.unwrap_or_default()) };
    println!(
        "{group}refs {tag} {} {} [{}]",
        number(11)?,
        number(12)?,
        rows(20)?
    );
    println!("{group}bitmap {tag} [{}]", rows(10)?);
    Ok(())
}
fn frame(kind: usize, encrypted: bool, later: bool) -> Result<()> {
    use dbreeze::utils::compression::gzip_compress_net8;
    let db = open(settings(encrypted))?;
    let tag = format!("{} {} {kind}", encrypted as u8, later as u8);
    {
        let mut t = db.get_transaction()?;
        t.text_insert_net8(Some("s"), Some(&[1]), Some(""), Some("red"), false, 3)?;
        t.commit()?;
    }
    let mut link = vec![0u8, 0, 0, 1, 0, 0, 0, 1];
    let mut bitmap = vec![1u8, 0, 2];
    match kind {
        0..=11 => link.resize(kind, 0),
        12 => bitmap[0] = 0,
        13 => bitmap[0] = 2,
        14 => bitmap[0] = 255,
        15 => bitmap[1] = 2,
        16 => bitmap[1] = 255,
        17 => bitmap = vec![0, 255, 2],
        18 | 19 => {
            bitmap = vec![if kind == 18 { 1 } else { 77 }, 1];
            bitmap.extend(gzip_compress_net8(Some(&[2]))?);
        }
        20 => bitmap.truncate(2),
        21 => bitmap.truncate(1),
        22 => bitmap.clear(),
        23 => bitmap.extend([0, 0]),
        24 => bitmap = vec![1, 0, 0, 0, 0],
        25 => link.extend([55, 66, 77, 88]),
        _ => unreachable!(),
    }
    let mut dict = vec![1, bitmap.len() as u8];
    dict.extend(bitmap);
    let zipped = gzip_compress_net8(Some(&dict))?;
    let mut block = ((zipped.len() as i32) ^ i32::MIN).to_be_bytes().to_vec();
    block.extend(zipped);
    {
        let mut t = db.get_transaction()?;
        let key = {
            let words = t.select_table("s", 20u8, 0)?;
            assert_eq!(words.count(), 1);
            words
                .scan::<Vec<u8>, Vec<u8>>(Scan::default())
                .next()
                .unwrap()?
                .key
        };
        t.insert_table("s", 20u8, 0)?.insert(key, link)?;
        t.insert_table("s", 10u8, 0)?.insert(1u32, block)?;
        t.commit()?;
    }
    fn show(res: Result<String>) -> String {
        match res {
            Ok(s) => s,
            Err(e) => {
                if let Some(kind) = FieldError::from_io(&e) {
                    kind.exception_name().into()
                } else if e.kind() == std::io::ErrorKind::InvalidData {
                    "InvalidDataException".into()
                } else {
                    panic!("unexpected framing error {e}")
                }
            }
        }
    }
    let hits = |prefix| -> Result<String> {
        let t = db.get_transaction()?;
        let mut s = t.text_search_table_net8("s")?;
        let q = if prefix {
            s.block_or(Some("red"), Some(""), false)
        } else {
            s.block_and(Some(""), Some("red"), false)
        };
        let ids = s
            .document_ids(&q)?
            .map(|v| v.map(|id| id[0].to_string()))
            .collect::<Result<Vec<_>>>()?;
        Ok(format!("[{}]", ids.join(",")))
    };
    let first = show(hits(false));
    let second = show(hits(true));
    let update = show((|| {
        let mut t = db.get_transaction()?;
        t.text_insert_net8(Some("s"), Some(&[2]), Some(""), Some("red"), later, 3)?;
        t.commit()?;
        Ok("ok".into())
    })());
    if later {
        db.wait_for_text_indexing()?;
    }
    println!(
        "framing {tag} {first} {second} {update} {} {}",
        show(hits(false)),
        show(hits(true))
    );
    if update == "ok" {
        let t = db.get_transaction()?;
        layout_lines(&t, &tag, "framing ")?;
    }
    Ok(())
}
fn recycle(encrypted: bool, later: bool, width: i32) -> Result<()> {
    let db = open(Config {
        maximal_word_size: 32,
        quantity_of_words_in_block: width,
        minimal_block_reserve_in_bytes: 4,
        ..settings(encrypted)
    })?;
    for (i, exact) in [
        "alpha beta gamma omega zulu",
        "alpha gamma zulu newtag other",
        "alpha zulu newtag other third",
        "alpha extra omega last third zulu",
        "alpha",
    ]
    .into_iter()
    .enumerate()
    {
        {
            let mut t = db.get_transaction()?;
            t.text_insert_net8(Some("s"), Some(&[1]), Some(""), Some(exact), later, 3)?;
            t.commit()?;
        }
        if later {
            db.wait_for_text_indexing()?;
        }
        let t = db.get_transaction()?;
        layout(
            &t,
            &format!("{} {} {width} recycle-{i}", encrypted as u8, later as u8),
        )?;
    }
    Ok(())
}
fn wire(encrypted: bool, later: bool, width: i32) -> Result<()> {
    let initial = [
        "zulu red",
        "red RED green alpha red",
        "\u{E000}aa 😀aa \u{FFFD}aa",
        "😁abc \u{FFFD}abc",
        "каша пальма арбуз",
        "abc xyz abc",
        "東京駅 abc abcd",
        "𐐀park \u{E000}park park",
    ];
    let suffixes = [
        "alpha",
        "red apple",
        "\u{E000}abc 😀abc",
        "😀abc 😁abc \u{FFFD}abc",
        "север южный",
        "abcd😀abc",
        "東京駅前 南北線",
        "abc𐐀ab def𐐨ab",
    ];
    let mut config = settings(encrypted);
    config.quantity_of_words_in_block = width;
    if width != 3 {
        config.minimal_block_reserve_in_bytes = 4;
    }
    let db = open(config)?;
    let name = Some("s");
    for (op, label) in [
        "insert", "append", "append", "remove", "insert", "clear", "append",
    ]
    .into_iter()
    .enumerate()
    {
        let dump = |t: &Transaction<'_>, phase: &str| -> Result<()> {
            if phase == "done" {
                layout(
                    t,
                    &format!("{} {} {width} {op}", encrypted as u8, later as u8),
                )?;
            }
            if width != 3 {
                return Ok(());
            }
            let terms = t.select_table("s", 3u8, 0)?;
            for i in 0..initial.len() {
                let row = |marker: u8| -> Result<String> {
                    let key = [128u8, 0, 0, i as u8 + 1, marker];
                    let r = terms.select_row::<_, Vec<u8>>(&key[..])?;
                    Ok(if !r.exists() {
                        "-".to_owned()
                    } else if let Some(value) = r.value()? {
                        hex(&value)
                    } else {
                        "null".to_owned()
                    })
                };
                println!(
                    "wire-{label} {} {} {op} {i} {phase} {} {}",
                    encrypted as u8,
                    later as u8,
                    row(0)?,
                    row(1)?
                );
            }
            Ok(())
        };
        {
            let mut t = db.get_transaction()?;
            let ids: Vec<_> = (1..=initial.len() as u8).map(|id| [id]).collect();
            let mut docs = Vec::new();
            for pos in 0..initial.len() {
                let i = if width >= 7 && op != 0 {
                    initial.len() - 1 - pos
                } else {
                    pos
                };
                let id = &ids[i];
                if width >= 7 {
                    use TextOperation::*;
                    let (op, contains, exact) = match op {
                        0 => (Replace, "", initial[i]),
                        1 => (Append, "", "apple blue RED"),
                        2 => (Append, suffixes[i], "amber"),
                        3 => (Remove, "", "red abc amber park"),
                        4 => (Replace, suffixes[i], initial[i]),
                        5 => (RemoveAll, "", ""),
                        _ => (Append, suffixes[i], initial[i]),
                    };
                    let doc = Document {
                        id,
                        contains,
                        exact,
                        op,
                        minimum: 3,
                    };
                    if later {
                        t.text_stage_deferred("s", doc)?;
                    } else if width == 128 {
                        docs.push(doc);
                    } else {
                        t.text_stage("s", doc)?;
                    }
                    continue;
                }
                let key = Some(id.as_slice());
                let contains = Some(suffixes[i]);
                let exact = Some(initial[i]);
                match op {
                    0 => t.text_insert_net8(name, key, Some(""), exact, later, 3)?,
                    1 => t.text_append_net8(
                        name,
                        key,
                        Some(""),
                        Some("apple blue RED"),
                        later,
                        3,
                        false,
                    )?,
                    2 => t.text_append_net8(name, key, contains, Some("amber"), later, 3, false)?,
                    3 => t.text_remove_net8(name, key, Some("red abc amber park"), later, 3)?,
                    4 => t.text_insert_net8(name, key, contains, exact, later, 3)?,
                    5 => t.text_remove_all_net8(name, key, later)?,
                    _ => t.text_append_net8(name, key, contains, exact, later, 3, false)?,
                }
            }
            if !docs.is_empty() {
                t.text_batch("s", &docs)?;
            }
            dump(&t, "draft")?;
            t.commit()?;
        }
        if later {
            db.wait_for_text_indexing()?;
        }
        let t = db.get_transaction()?;
        dump(&t, "done")?;
    }
    Ok(())
}
fn metadata(encrypted: bool) -> Result<()> {
    fn show(t: &Transaction<'_>, table: &str) -> Result<(String, i64)> {
        let mut roots = String::new();
        for k in [1u8, 2, 3, 10, 20, 14] {
            roots.push(if t.select::<_, Vec<u8>>(table, k)?.exists() {
                '1'
            } else {
                '0'
            });
        }
        let counter = |key: i32| -> Result<String> {
            Ok(t.select::<_, u32>(table, key)?
                .value()?
                .map_or_else(|| "-".into(), |v| v.to_string()))
        };
        let mark = t.select::<_, i64>(table, 4u8)?.value()?;
        let clock = match mark {
            None => "-",
            Some(42) => "old",
            Some(621355968000000000..=3155378975999999999) => "utc",
            _ => "invalid",
        };
        Ok((
            format!(
                "{} {roots} {} {} {clock}",
                t.count(table)?,
                counter(11)?,
                counter(12)?
            ),
            mark.unwrap_or_default(),
        ))
    }
    let db = open(settings(encrypted))?;
    for seeded in [false, true] {
        for op in 0..16 {
            for peer in 0..4 {
                let name = format!("m{}-{op}-{peer}", seeded as u8);
                let other = format!("{name}-peer");
                if seeded {
                    let mut tx = db.get_transaction()?;
                    tx.text_insert_net8(Some(&name), Some(&[1]), None, Some("red"), false, 3)?;
                    tx.commit()?;
                    drop(tx);
                    let mut stamp = db.get_transaction()?;
                    stamp.insert(&name, 4u8, 42i64)?;
                    stamp.commit()?;
                }
                if matches!(op, 12 | 13) {
                    let mut stale = db.get_transaction()?;
                    if op == 12 {
                        stale.insert(&name, 11i32, 0u32)?;
                    }
                    stale.insert(&name, 12i32, 27u32)?;
                    stale.commit()?;
                }
                let dump = |t: &Transaction<'_>, phase: &str| -> Result<()> {
                    let (left, a) = show(t, &name)?;
                    let (right, b) = show(t, &other)?;
                    println!(
                        "metadata {} {} {op} {peer} {phase} {left} {right} {}",
                        encrypted as u8,
                        seeded as u8,
                        u8::from(a != 0 && a == b)
                    );
                    Ok(())
                };
                {
                    let mut t = db.get_transaction()?;
                    let table = Some(name.as_str());
                    let id = Some(&[1u8][..]);
                    t.synchronize_tables(&[&name, &other])?;
                    if peer == 1 {
                        t.text_insert_net8(
                            Some(&other),
                            Some(&[2]),
                            None,
                            Some("green"),
                            op >= 14,
                            3,
                        )?;
                    }
                    match op {
                        0 => t.text_insert_net8(table, id, None, Some("blue"), false, 3)?,
                        1 => t.text_append_net8(table, id, None, Some("blue"), false, 3, false)?,
                        2 => t.text_remove_net8(table, id, Some("red"), false, 3)?,
                        3 => t.text_remove_all_net8(table, id, false)?,
                        4 => t.text_insert_net8(table, id, None, Some("red"), false, 3)?,
                        5 => t.text_append_net8(table, id, None, Some("red"), false, 3, false)?,
                        6 => t.text_remove_net8(table, id, Some("blue"), false, 3)?,
                        7 => t.text_insert_net8(table, id, None, Some("a"), false, 3)?,
                        8 => t.text_remove_all_net8(table, Some(&[3]), false)?,
                        9 => t.text_append_net8(table, id, None, Some(""), false, 3, false)?,
                        10 => t.text_remove_net8(table, id, Some(""), false, 3)?,
                        12 => t.text_insert_net8(table, id, None, Some("blue"), false, 3)?,
                        13 => t.text_remove_all_net8(table, Some(&[3]), false)?,
                        14 => t.text_insert_net8(table, id, None, Some("blue"), true, 3)?,
                        15 => t.text_append_net8(table, id, None, Some("red"), true, 3, false)?,
                        _ => t.text_insert_net8(table, None, None, Some("red"), false, 3)?,
                    }
                    if peer >= 2 {
                        t.text_insert_net8(
                            Some(&other),
                            Some(&[2]),
                            None,
                            Some("green"),
                            op >= 14,
                            3,
                        )?;
                    }
                    dump(&t, "draft")?;
                    if peer == 3 {
                        t.rollback()
                    } else if seeded && op == 12 {
                        assert_eq!(
                            t.commit().unwrap_err().kind(),
                            std::io::ErrorKind::InvalidData
                        );
                        assert_eq!(
                            FieldError::from_io(&t.commit().unwrap_err()),
                            Some(FieldError::InvalidOperation)
                        );
                        t.rollback();
                    } else {
                        t.commit()?
                    }
                }
                if op >= 14 && peer != 3 {
                    db.wait_for_text_indexing()?;
                }
                dump(&db.get_transaction()?, "done")?;
            }
        }
    }
    Ok(())
}

fn indicators(action: Option<&str>, path: Option<&str>) -> Result<()> {
    let choices = if path.is_none() {
        &[false, true][..]
    } else {
        &[false][..]
    };
    for &use_cipher in choices {
        for &later in choices {
            let mut cfg = settings(use_cipher);
            if action == Some("missing") {
                cfg.text_encryptor = None;
            }
            let db = DBreezeEngine::with_config(Configuration {
                folder: path.map(Into::into),
                text_search_config: cfg.into(),
                ..Default::default()
            })?;
            for flag in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
                for (op, kind) in ["insert", "append", "remove", "clear"]
                    .into_iter()
                    .enumerate()
                {
                    let name = format!("s{}-{op}", flag as u32);
                    let tag = format!("{flag} {} {} {op}", use_cipher as u8, later as u8);
                    for phase in ["create", "extend", "verify", "missing"] {
                        if !action.map_or(phase != "missing", |a| a == phase) {
                            continue;
                        }
                        let table = Some(name.as_str());
                        let id = Some(&[1u8][..]);
                        if phase == "missing" {
                            let mut t = db.get_transaction()?;
                            let before = state(&t, &name)?;
                            let status = call(t.text_append_net8(
                                table,
                                id,
                                None,
                                Some("extra"),
                                false,
                                3,
                                false,
                            ));
                            t.rollback();
                            println!("indicator-missing {tag} {before} {status}");
                            continue;
                        }
                        if phase == "create" {
                            let mut seed = db.get_transaction()?;
                            seed.insert(&name, 14u8, flag)?;
                            seed.commit()?;
                        }
                        if phase != "verify" {
                            let mut t = db.get_transaction()?;
                            if phase == "create" {
                                t.text_insert_net8(table, id, None, Some("red green"), later, 3)?;
                            } else {
                                match op {
                                    0 => {
                                        t.text_insert_net8(table, id, None, Some("blue"), later, 3)?
                                    }
                                    1 => t.text_append_net8(
                                        table,
                                        id,
                                        None,
                                        Some("blue"),
                                        later,
                                        3,
                                        false,
                                    )?,
                                    2 => t.text_remove_net8(table, id, Some("red"), later, 3)?,
                                    _ => t.text_remove_all_net8(table, id, later)?,
                                }
                            }
                            t.commit()?;
                            drop(t);
                            if later {
                                db.wait_for_text_indexing()?;
                            }
                        }
                        let t = db.get_transaction()?;
                        let group = match phase {
                            "create" => "insert",
                            "verify" => "read",
                            _ => kind,
                        };
                        let rows = |k: u8| -> Result<String> {
                            let mut values = Vec::new();
                            for row in t
                                .select_table(&name, k, 0)?
                                .scan::<Vec<u8>, Vec<u8>>(Scan::default())
                            {
                                let row = row?;
                                let value =
                                    row.value()?.map_or_else(|| "-".to_owned(), |v| hex(&v));
                                values.push(format!("{}={value}", hex(&row.key)));
                            }
                            Ok(values.join("|"))
                        };
                        println!(
                            "indicator-{group} {tag} {phase} {} [{}] [{}]",
                            state(&t, &name)?,
                            rows(3)?,
                            rows(20)?
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn cycle_dump(t: &Transaction<'_>, name: &str, phase: &str) -> Result<()> {
    let rows = |k: u8| -> Result<String> {
        let mut fields = Vec::new();
        for row in t
            .select_table(name, k, 0)?
            .scan::<Vec<u8>, Vec<u8>>(Scan::default())
        {
            let row = row?;
            let value = row.value()?.map_or_else(|| "-".to_owned(), |v| hex(&v));
            fields.push(format!("{}={value}", hex(&row.key)));
        }
        Ok(fields.join("|"))
    };
    let mut roots = String::new();
    for k in [1u8, 2, 3, 10, 20, 14, 4] {
        roots.push(if t.select::<_, Vec<u8>>(name, k)?.exists() {
            '1'
        } else {
            '0'
        });
    }
    let count =
        |k: i32| -> Result<u32> { Ok(t.select::<_, u32>(name, k)?.value()?.unwrap_or_default()) };
    let mut exact = Vec::new();
    for word in ["alpha", "red", "blue", "green"] {
        let mut search = t.text_search_table_net8(name)?;
        let block = search.block_or(Some(""), Some(word), false);
        exact.push(
            search
                .document_ids(&block)?
                .map(|v| v.map(|id| hex(&id)))
                .collect::<Result<Vec<_>>>()?
                .join(","),
        );
    }
    println!(
        "{name} {phase} {} {} {roots} {} {} [{}] [{}] [{}] [{}] [{}] [{}]",
        state(t, name)?,
        t.count(name)?,
        count(11)?,
        count(12)?,
        rows(1)?,
        rows(2)?,
        rows(3)?,
        rows(20)?,
        rows(10)?,
        exact.join("/")
    );
    Ok(())
}

fn pause_batches(db: &DBreezeEngine) -> Result<Arc<std::sync::Mutex<()>>> {
    // Match SequentialWrite in the oracle. Hold this gate before the
    // first commit so a worker cannot read a partially filled batch.
    let gate = Arc::new(std::sync::Mutex::new(()));
    let worker_gate = gate.clone();
    db.set_background_tasks_external_notifier(Some(Arc::new(move |event, _| {
        if event == "TextDefferedIndexingHasStarted" {
            drop(worker_gate.lock().unwrap());
        }
    })))?;
    Ok(gate)
}

fn boundary(mode: &str, encrypted: bool, path: Option<&str>) -> Result<()> {
    let names = ["left", "middle", "right"];
    let config = Configuration {
        folder: path.map(Into::into),
        text_search_config: settings(encrypted).into(),
        ..Default::default()
    };
    let (mode, db) = if let Some(action) = mode.strip_prefix("replay-") {
        (
            action,
            DBreezeEngine::with_text_queue_replay_net8(config, &names)?,
        )
    } else {
        (mode, DBreezeEngine::with_config(config)?)
    };
    let dump = |phase: &str| -> Result<()> {
        let t = db.get_transaction()?;
        for name in names {
            cycle_dump(&t, name, phase)?;
        }
        Ok(())
    };
    if mode != "read" {
        let gate = pause_batches(&db)?;
        let _guard = gate.lock().unwrap();
        for i in 1..=12_u8 {
            let mut t = db.get_transaction()?;
            if i >= 9 {
                t.synchronize_tables(&names)?;
            }
            if i <= 8 {
                t.text_insert_net8(Some("pad"), Some(&[i]), None, Some("alpha"), true, 3)?;
            }
            if i >= 10 {
                t.text_insert_net8(
                    Some(names[i as usize - 10]),
                    Some(&[1]),
                    None,
                    Some("green"),
                    true,
                    3,
                )?;
            }
            if (9..=11).contains(&i) {
                t.text_insert_net8(
                    Some(names[i as usize - 9]),
                    Some(&[1]),
                    None,
                    Some("blue"),
                    true,
                    3,
                )?;
            }
            t.commit()?;
        }
        dump(&format!("queued{}", db.pending_index_tasks()?))?;
        if mode == "exit" {
            use std::io::Write;
            std::io::stdout().flush()?;
            std::process::exit(86);
        }
    }
    db.wait_for_text_indexing()?;
    assert_eq!(db.pending_index_tasks()?, 0);
    dump("fresh")
}

fn mixed(mode: &str, path: Option<&str>) -> Result<()> {
    for encrypted in [false, true] {
        let mut cases = Vec::new();
        for seeded in [false, true] {
            for first in [false, true] {
                for second in [false, true] {
                    for op in 0..6 {
                        for next in 1..=5u8 {
                            if next == 4 && (op < 4 || second) || next == 5 && op != 5 {
                                continue;
                            }
                            let name = format!(
                                "m{}{}{}{}{op}{next}",
                                encrypted as u8, seeded as u8, first as u8, second as u8
                            );
                            cases.push((name, seeded, first, second, op, next));
                        }
                    }
                }
            }
        }
        let config = Configuration {
            folder: path.map(|p| std::path::Path::new(p).join((encrypted as u8).to_string())),
            text_search_config: settings(encrypted).into(),
            ..Default::default()
        };
        let db = if mode == "replay" {
            let names: Vec<_> = cases.iter().map(|case| case.0.as_str()).collect();
            DBreezeEngine::with_text_queue_replay_net8(config, &names)?
        } else {
            DBreezeEngine::with_config(config)?
        };
        let gate = pause_batches(&db)?;
        for (name, seeded, first, second, op, next) in cases {
            let table = Some(name.as_str());
            let id = Some(&[1u8][..]);
            if mode != "read" {
                if seeded {
                    let mut t = db.get_transaction()?;
                    t.text_insert_net8(table, id, None, Some("red alpha"), false, 3)?;
                    t.text_insert_net8(table, Some(&[3]), None, Some("green"), false, 3)?;
                    t.commit()?;
                }
                {
                    let _gate = gate.lock().unwrap();
                    let mut t = db.get_transaction()?;
                    match op {
                        0 => t.text_insert_net8(table, id, None, Some("blue"), first, 3),
                        1 => t.text_append_net8(table, id, None, Some("blue"), first, 3, false),
                        2 => t.text_remove_net8(table, id, Some("red"), first, 3),
                        3 => t.text_remove_all_net8(table, id, first),
                        4 | 5 => {
                            let key = if next == 5 { 2 } else { 1 };
                            t.text_insert_net8(table, Some(&[key]), None, Some("blue"), first, 3)?;
                            if op == 4 {
                                t.commit()
                            } else {
                                t.rollback_net8()
                            }
                        }
                        _ => unreachable!(),
                    }?;
                    if next == 3 {
                        t.text_insert_net8(table, id, None, Some("red alpha"), second, 3)?;
                    } else if next != 4 {
                        let key = if next == 5 { 1 } else { next };
                        t.text_insert_net8(table, Some(&[key]), None, Some("green"), second, 3)?;
                    }
                    cycle_dump(&t, &name, "draft")?;
                    t.commit()?;
                    // This writer owns the table until Drop. The queued job
                    // cannot commit while inspecting this state.
                    cycle_dump(&t, &name, &format!("queued{}", db.pending_index_tasks()?))?;
                }
                db.wait_for_text_indexing()?;
                assert_eq!(db.pending_index_tasks()?, 0);
            }
            cycle_dump(&db.get_transaction()?, &name, "fresh")?;
        }
    }
    Ok(())
}

fn cycles(mode: &str, path: Option<&str>) -> Result<()> {
    for encrypted in [false, true] {
        let db = DBreezeEngine::with_config(Configuration {
            folder: path.map(|p| std::path::Path::new(p).join((encrypted as u8).to_string())),
            text_search_config: settings(encrypted).into(),
            ..Default::default()
        })?;
        for seeded in [false, true] {
            for undo in [false, true] {
                for first in 0..4 {
                    for next in 0..10 {
                        let name = format!(
                            "w{}{}{}{first}{next}",
                            encrypted as u8, seeded as u8, undo as u8
                        );
                        let table = Some(name.as_str());
                        let id = Some(&[1u8][..]);
                        let edit = |t: &mut Transaction<'_>, op| match op {
                            0 => t.text_insert_net8(table, id, None, Some("blue"), false, 3),
                            1 => t.text_append_net8(table, id, None, Some("blue"), false, 3, false),
                            2 => t.text_remove_net8(table, id, Some("red"), false, 3),
                            3 => t.text_remove_all_net8(table, id, false),
                            4 => {
                                t.text_insert_net8(table, Some(&[2]), None, Some("green"), false, 3)
                            }
                            5 => Ok(()),
                            6 => {
                                t.text_insert_net8(table, Some(&[2]), None, Some("blue"), false, 3)
                            }
                            7 => {
                                t.text_append_net8(table, id, None, Some("alpha"), false, 3, false)
                            }
                            8 => t.text_insert_net8(table, id, None, Some("red alpha"), false, 3),
                            9 => t.text_insert_net8(table, Some(&[3]), None, Some("red"), false, 3),
                            _ => unreachable!(),
                        };
                        if mode != "read" {
                            if seeded {
                                let mut t = db.get_transaction()?;
                                t.text_insert_net8(table, id, None, Some("red alpha"), false, 3)?;
                                t.text_insert_net8(
                                    table,
                                    Some(&[3]),
                                    None,
                                    Some("green"),
                                    false,
                                    3,
                                )?;
                                t.commit()?;
                            }
                            let mut t = db.get_transaction()?;
                            if mode == "replay" {
                                t.enable_text_cache_replay_net8(&name)?;
                            }
                            edit(&mut t, first)?;
                            if undo {
                                t.rollback_net8()?;
                            } else {
                                t.commit()?;
                            }
                            cycle_dump(&t, &name, "before")?;
                            edit(&mut t, next)?;
                            cycle_dump(&t, &name, "draft")?;
                            t.commit()?;
                            cycle_dump(&t, &name, "done")?;
                        }
                        cycle_dump(&db.get_transaction()?, &name, "fresh")?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn repair(action: &str, encrypted: bool, path: &str) -> Result<()> {
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(path.into()),
        text_search_config: settings(encrypted).into(),
        ..Default::default()
    })?;
    let marker = [128u8, 0, 0, 2, 1];
    if action == "write" {
        let saved = {
            let mut tx = db.get_transaction()?;
            tx.text_insert("s", &[1], "", "red")?;
            tx.commit()?;
            let mut blocks = tx.insert_table("s", 10u8, 0)?;
            let saved = blocks.select::<Vec<u8>>(1u32)?.unwrap();
            blocks.insert(1u32, &saved[..3])?;
            tx.commit()?;
            tx.text_insert_deferred("s", &[2], "", "red")?;
            tx.commit()?;
            saved
        };
        assert!(db.wait_for_text_indexing().is_err());
        assert_eq!(db.pending_index_tasks()?, 1);
        let mut tx = db.get_transaction()?;
        assert!(
            tx.select_table("s", 3u8, 0)?
                .select::<Vec<u8>>(&marker[..])?
                .is_some()
        );
        let mut blocks = tx.insert_table("s", 10u8, 0)?;
        assert_eq!(blocks.select::<Vec<u8>>(1u32)?.unwrap(), saved[..3]);
        blocks.insert(1u32, saved)?;
        tx.commit()?;
        println!("pending=1 marker=1");
    } else {
        db.wait_for_text_indexing()?;
        assert_eq!(db.pending_index_tasks()?, 0);
        let tx = db.get_transaction()?;
        assert!(
            !tx.select_table("s", 3u8, 0)?
                .select_row::<_, Vec<u8>>(&marker[..])?
                .exists()
        );
        let hits = tx
            .text_search("s", "", "red", true)?
            .document_ids()
            .map(|k| k[0].to_string())
            .collect::<Vec<_>>();
        println!("pending=0 hits={}", hits.join(","));
    }
    Ok(())
}

// See TextWrites.DraftClear for the independent .NET writer and reader.
fn draft_clear(action: &str, path: &str) -> Result<()> {
    let (action, cases) = if let Some((mode, value)) = action.split_once('-') {
        let i: u8 = value.parse().unwrap();
        assert!((32..=35).contains(&i) && matches!(mode, "exit" | "resume" | "extend"));
        (mode, i..i + 1)
    } else {
        (action, 0..48)
    };
    for i in cases {
        let db = DBreezeEngine::open(std::path::Path::new(path).join(format!("db{i}")))?;
        if action == "extend" {
            db.wait_for_text_indexing()?;
            let mut tx = db.get_transaction()?;
            tx.remove_all_keys_net8(Some("s"), i & 2 != 0)?;
            tx.text_insert("s", &[3], "", "blue")?;
            tx.commit()?;
            println!("{i} extended");
            continue;
        }
        if matches!(action, "read" | "resume") {
            db.wait_for_text_indexing()?;
            assert_eq!(db.pending_index_tasks()?, 0);
            let tx = db.get_transaction()?;
            let hits = |word| {
                tx.text_search("s", "", word, true)
                    .map(|h| h.document_ids().count())
            };
            let root = tx.select::<_, Vec<u8>>("s", 3u8)?.value()?;
            println!(
                "{i} {} {} {} {} {} {} {}",
                tx.count("s")?,
                tx.select_table("s", 1u8, 0)?.count(),
                tx.select_table("s", 3u8, 0)?.count(),
                hits("red")?,
                hits("green")?,
                hits("blue")?,
                root.map_or(0, |v| v.len()),
            );
            continue;
        }
        let later = i & 32 != 0;
        let insert = |tx: &mut Transaction<'_>, id, word: &str| match action {
            "write" if later && id == 2 => tx.text_insert_deferred("s", &[id], "", word),
            "write" => tx.text_insert("s", &[id], "", word),
            "net8" | "exit" => tx.text_insert_net8(
                Some("s"),
                Some(&[id]),
                Some(""),
                Some(word),
                later && id == 2,
                3,
            ),
            _ => panic!("unknown clear scenario"),
        };
        if i & 1 != 0 {
            let mut seed = db.get_transaction()?;
            insert(&mut seed, 1, "red")?;
            seed.commit()?;
        }
        let committed = i & 16 != 0;
        let separate = committed && i & 8 != 0;
        if separate {
            let mut writer = db.get_transaction()?;
            insert(&mut writer, 2, "green")?;
            writer.commit()?;
        }
        let gate = later.then(|| pause_batches(&db)).transpose()?;
        let guard = gate.as_ref().map(|g| g.lock().unwrap());
        let mut tx = db.get_transaction()?;
        if !separate {
            insert(&mut tx, 2, "green")?;
            if committed {
                tx.commit()?;
            }
        }
        let clear = call(tx.remove_all_keys_net8(Some("s"), i & 2 != 0));
        let mut phase = "insert";
        let result = (|| -> Result<()> {
            if i & 4 != 0 {
                insert(&mut tx, 3, "blue")?;
            }
            if !committed && i & 8 != 0 {
                phase = "rollback";
                tx.rollback();
            } else {
                phase = "commit";
                tx.commit()?;
            }
            Ok(())
        })();
        let status = call(result);
        drop(tx);
        if later {
            println!(
                "{i} {clear} {phase} {status} queued={}",
                db.pending_index_tasks()?
            );
            if action == "exit" {
                use std::io::Write;
                std::io::stdout().flush()?;
                std::process::exit(86);
            }
            drop(guard);
            db.wait_for_text_indexing()?;
            assert_eq!(db.pending_index_tasks()?, 0);
        } else {
            println!("{i} {clear} {phase} {status}");
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("draft-clear") => return draft_clear(&args.next().unwrap(), &args.next().unwrap()),
        Some("repair") => {
            return repair(
                &args.next().unwrap(),
                args.next().unwrap() == "1",
                &args.next().unwrap(),
            );
        }
        Some("indicators") => return indicators(args.next().as_deref(), args.next().as_deref()),
        Some("boundary") => {
            return boundary(
                &args.next().unwrap(),
                args.next().unwrap() == "1",
                args.next().as_deref(),
            );
        }
        Some("mixed") => return mixed(&args.next().unwrap(), args.next().as_deref()),
        Some("cycles") => return cycles(&args.next().unwrap(), args.next().as_deref()),
        _ => {}
    }
    repeat(false)?;
    repeat(true)?;
    metadata(false)?;
    metadata(true)?;
    for encrypted in [false, true] {
        for kind in 0..26 {
            frame(kind, encrypted, false)?;
            if matches!(kind, 8..=11 | 18 | 20 | 22..=25) {
                frame(kind, encrypted, true)?;
            }
        }
    }
    options()?;
    migrate()?;
    for encrypted in [false, true] {
        controls(encrypted)?;
        cases(encrypted, false)?;
        cases(encrypted, true)?;
        for width in [3, 1, 7, 128] {
            wire(encrypted, false, width)?;
            wire(encrypted, true, width)?;
        }
        for width in [8, 32] {
            recycle(encrypted, false, width)?;
            recycle(encrypted, true, width)?;
        }
    }
    Ok(())
}
