use dbreeze::{
    Configuration, DBreezeEngine, NestedTable, Pointer, Result, Row, Transaction,
    exceptions::DBreezeException,
    remote::{Remote, RemoteTablesHandler},
    utils::{BytesProcessing, FieldError},
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
const KEYS: [Option<&str>; 8] = [
    None,
    Some(""),
    Some("a"),
    Some("aa"),
    Some("b"),
    Some("é"),
    Some("🧊"),
    Some("lost"),
];
const VALUES: [Option<&[u8]>; 6] = [
    None,
    Some(&[]),
    Some(&[1, 2, 3, 4]),
    Some(&[33, 11, 99, 77]),
    Some(&[3, 4]),
    Some(&[0, 255, 1]),
];
fn hex(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(
        || "-".into(),
        |data| format!("x{}", BytesProcessing::to_hex(data)),
    )
}

fn pair(row: Option<Row<'_, String, Vec<u8>>>) -> Result<String> {
    let Some(row) = row else {
        return Ok("_".into());
    };
    let key = row.key_net8()?;
    let i = KEYS.iter().position(|k| *k == key.as_deref()).unwrap();
    Ok(format!("{i}={}", hex(row.value_bytes()?)))
}

enum Writer<'t, 'a> {
    Main(&'t mut Transaction<'a>, &'t str),
    Child(NestedTable<'t>),
}
use Writer::*;
impl Writer<'_, '_> {
    fn link(&self, key: Option<&str>) -> Result<Option<Pointer>> {
        Ok(match self {
            Main(tx, n) => tx.select::<_, Vec<u8>>(n, key)?.link_to_value(),
            Child(t) => t.select_row::<_, Vec<u8>>(key)?.link_to_value(),
        })
    }
    fn state(&self) -> Result<String> {
        let mut rows = Vec::new();
        for (i, key) in KEYS.iter().enumerate().skip(1) {
            let key = key.unwrap();
            let row = match self {
                Main(tx, n) => tx.select::<_, Vec<u8>>(n, key)?,
                Child(t) => t.select_row::<_, Vec<u8>>(key)?,
            };
            let Some(p) = row.link_to_value() else {
                continue;
            };
            let direct = match self {
                Main(tx, n) => tx.select_direct::<String, Vec<u8>>(n, p)?,
                // Preserve an empty key even when its record ends exactly at EOF.
                Child(t) => {
                    t.select_direct_net8::<String, Vec<u8>>(Some(&p))?
                        .unwrap()
                        .row
                }
            };
            let mut item = format!("{i}={}", hex(row.value_bytes()?));
            let addr = pair(Some(direct))?;
            if addr != item {
                item.push('/');
                item.push_str(&addr);
            }
            rows.push(item);
        }
        let (count, lo, hi) = match self {
            Main(tx, n) => (tx.count(n)?, tx.min(n)?, tx.max(n)?),
            Child(t) => (t.count() as u64, t.min()?, t.max()?),
        };
        Ok(format!(
            "{count} {} {} {}",
            pair(lo)?,
            pair(hi)?,
            rows.join(",")
        ))
    }
    fn apply(&mut self, op: &str, api: usize, i: usize, j: usize, skip: bool) -> Result<String> {
        let a = KEYS[i];
        let b = if op == "rename" { KEYS[j] } else { a };
        let original = self.link(a)?;
        let dest = self.link(b)?;
        let mut removed = None;
        let (addr, flag) = match op {
            "rename" => {
                let ptr = match self {
                    Main(tx, n) => tx.change_key_net8(n, a, b)?,
                    Child(t) => t.change_key_net8(a, b)?,
                };
                (ptr, api == 2 && ptr.is_some())
            }
            "add" => {
                let data = VALUES[j];
                match self {
                    Main(tx, n) => {
                        let r = if api == 3 {
                            tx.insert_or_skip(n, a, data, skip)?
                        } else {
                            tx.insert(n, a, data)?
                        };
                        (Some(r.pointer), api >= 2 && r.was_updated)
                    }
                    Child(t) if api == 0 => {
                        t.insert(a, data)?;
                        (None, false)
                    }
                    Child(t) => {
                        let r = t.insert_or_skip(a, data, skip)?;
                        (Some(r.pointer), api >= 2 && r.was_updated)
                    }
                }
            }
            "remove" => {
                let found = if api == 2 {
                    let data = match self {
                        Main(tx, n) => tx.remove_returning(n, a)?,
                        Child(t) => t.remove_returning(a)?,
                    };
                    let found = data.is_some();
                    removed = data.flatten();
                    found
                } else {
                    match self {
                        Main(tx, n) => tx.remove_key(n, a)?,
                        Child(t) => t.remove_key(a)?,
                    }
                };
                (None, api != 0 && found)
            }
            _ => unreachable!(),
        };
        let link = self.link(b)?;
        let p = if api == 0 || addr.is_none() {
            "-"
        } else if addr == Some([0; 8]) {
            "zero"
        } else if addr != link {
            "wrong"
        } else if addr == original {
            "source"
        } else if addr == dest {
            "target"
        } else {
            "fresh"
        };
        Ok(format!(
            "{}:{p}:{}",
            u8::from(flag),
            hex(removed.as_deref())
        ))
    }
}
fn handle_series(medium: &str, db: &DBreezeEngine) -> Result<()> {
    for mode in 0..4 {
        for close in 0..3 {
            for action in 0..4 {
                let name = format!("handle{mode}{close}{action}");
                let mut first = {
                    let mut tx = db.get_transaction()?;
                    let mut t = tx.insert_table(&name, 0, 0)?;
                    t.insert(1, 111)?;
                    let first = if mode < 2 {
                        t.close_table();
                        None
                    } else {
                        Some(t.into_handle())
                    };
                    tx.commit()?;
                    first
                };
                let flagged = {
                    let mut tx = db.get_transaction()?;
                    let mut t = tx.insert_table(&name, 0, 0)?;
                    t.technical_set_table_overwrite_is_not_allowed();
                    if action > 1 {
                        t.insert(2, 222)?;
                    }
                    if mode == 1 || mode == 3 {
                        drop(first.take());
                    }
                    let h = match close {
                        0 => Some(t.into_handle()),
                        1 => {
                            t.close_table();
                            None
                        }
                        _ => {
                            drop(t.into_handle());
                            None
                        }
                    };
                    if action % 2 == 0 {
                        tx.commit()?;
                    } else {
                        tx.rollback();
                    }
                    h
                };
                let mut tx = db.get_transaction()?;
                let mut t = tx.insert_table(&name, 0, 0)?;
                let prior = t.select_row::<_, i32>(1)?.link_to_value();
                let p = t.insert_or_skip(1, 333, false)?.pointer;
                println!(
                    "handle {medium} {mode} {close} {action} {} {}",
                    u8::from(prior == Some(p)),
                    u8::from(t.select_row::<_, i32>(2)?.exists())
                );
                drop(t);
                drop(first);
                drop(flagged);
            }
        }
    }
    Ok(())
}
fn direct_history(db: &DBreezeEngine) -> Result<()> {
    for count in [1u8, 2, 3, 7, 9, 16, 17, 31, 32, 33, 64, 127] {
        for length in [
            1, 27, 28, 29, 30, 31, 32, 64, 133, 242, 243, 244, 251, 260, 512,
        ] {
            for mode in 0..3 {
                let name = format!("history{count}x{length}x{mode}");
                let mut tx = db.get_transaction()?;
                let probe = |tx: &Transaction<'_>, phase: &str| -> Result<()> {
                    let result = match tx.select_direct_net8::<Vec<u8>, Vec<u8>>(&name, Some(&[0]))
                    {
                        Ok(None) => "miss",
                        Ok(Some(_)) => "hit",
                        Err(e) => {
                            if let Some(field) = FieldError::from_io(&e) {
                                field.exception_name()
                            } else {
                                return Err(e);
                            }
                        }
                    };
                    println!("main-history {count} {length} {mode} {phase} {result}");
                    Ok(())
                };
                for i in 1..=count {
                    tx.insert(&name, vec![i], vec![88u8])?;
                }
                tx.commit()?;
                probe(&tx, "seed")?;
                let change = |tx: &mut Transaction<'_>| -> Result<()> {
                    if mode == 2 {
                        tx.technical_set_table_overwrite_is_not_allowed(&name)?;
                    }
                    tx.insert(
                        &name,
                        vec![if mode == 1 { count + 1 } else { 1 }],
                        vec![0u8; length],
                    )?;
                    Ok(())
                };
                change(&mut tx)?;
                probe(&tx, "draft")?;
                tx.rollback();
                probe(&tx, "rollback")?;
                change(&mut tx)?;
                tx.commit()?;
                probe(&tx, "write")?;
                for i in (2..=count + 1).rev() {
                    tx.remove_key(&name, vec![i])?;
                }
                tx.commit()?;
                probe(&tx, "removed")?;
                tx.insert_data_block(&name, vec![0u8; 256])?;
                tx.commit()?;
                probe(&tx, "block")?;
                tx.remove_all_keys(&name)?;
                tx.commit()?;
                probe(&tx, "empty")?;
                tx.insert(&name, vec![1u8], vec![1u8])?;
                tx.commit()?;
                probe(&tx, "refill")?;
            }
        }
    }
    Ok(())
}
fn describe(result: Result<String>) -> Result<String> {
    match result {
        Err(e) if FieldError::from_io(&e).is_some() => {
            Ok(FieldError::from_io(&e).unwrap().exception_name().to_owned())
        }
        other => other,
    }
}

fn read_link(
    tx: &Transaction<'_>,
    sub: Option<&dbreeze::NestedRead<'_>>,
    name: &str,
    i: u8,
) -> Result<String> {
    read_link_bytes(tx, sub, name, &[i])
}

fn read_link_bytes(
    tx: &Transaction<'_>,
    sub: Option<&dbreeze::NestedRead<'_>>,
    name: &str,
    address: &[u8],
) -> Result<String> {
    let found = match sub {
        Some(t) => t.select_direct_net8::<Vec<u8>, Vec<u8>>(Some(address)),
        None => tx.select_direct_net8::<Vec<u8>, Vec<u8>>(name, Some(address)),
    };
    describe(found.and_then(|selected| {
        let Some(hit) = selected else {
            return Ok("miss".to_owned());
        };
        let k = describe(hit.row.key_net8().map(|k| hex(k.as_deref())))?;
        let v = describe(hit.row.value_bytes().map(hex))?;
        Ok(format!("hit {k} {v}"))
    }))
}

fn check_link(
    tx: &Transaction<'_>,
    sub: Option<&dbreeze::NestedRead<'_>>,
    name: &str,
    row: &Row<'_, Vec<u8>, Vec<u8>>,
) -> Result<()> {
    let addr = row.link_to_value().expect("missing positive link control");
    let direct = match sub {
        Some(table) => table.select_direct_net8::<Vec<u8>, Vec<u8>>(Some(&addr))?,
        None => tx.select_direct_net8::<Vec<u8>, Vec<u8>>(name, Some(&addr))?,
    }
    .expect("real link rejected")
    .row;
    assert!(direct.exists());
    assert_eq!(direct.key, row.key);
    assert_eq!(direct.value_bytes()?, row.value_bytes()?);
    Ok(())
}

fn sibling_links(
    tx: &Transaction<'_>,
    sub: Option<&dbreeze::NestedRead<'_>>,
    name: &str,
    offset: u8,
) -> Result<String> {
    if offset != 0 {
        return Ok(String::new());
    }
    let Some(table) = sub else {
        let row = tx.select::<_, Vec<u8>>(name, vec![128u8, 0, 0, 0])?;
        check_link(tx, None, name, &row)?;
        return Ok(" parent".into());
    };
    let mut values = Vec::new();
    for row in table.scan::<Vec<u8>, Vec<u8>>(dbreeze::Scan::default()) {
        let row = row?;
        check_link(tx, sub, name, &row)?;
        values.push(format!(
            "{}={}",
            hex(Some(&row.key)),
            hex(row.value_bytes()?)
        ));
    }
    Ok(format!(" [{}]", values.join("|")))
}

fn deep_prefixes(depth: usize) -> Result<()> {
    assert!((1..=65534).contains(&depth));
    for child in [false, true] {
        for terminal in [true, false] {
            let db = DBreezeEngine::memory()?;
            let name = if child { "child" } else { "main" };
            let mut first: Vec<_> = (0..depth).map(|i| (i * 13 + (i >> 10)) as u8).collect();
            let mut second = first.clone();
            if !terminal {
                first.push(1);
            }
            second.push(2);
            let fixed = 16 * depth + if terminal { 82 } else { 90 } + if child { 89 } else { 0 };
            let target = ((fixed + 4096) / 65537 + 1) * 65537;
            let data = vec![0xabu8; target - fixed];
            let mut tx = db.get_transaction()?;
            if child {
                let mut t = tx.insert_table(name, 0, 0)?;
                t.insert(first.clone(), data)?;
                t.insert(second.clone(), [3u8, 4, 5])?;
            } else {
                tx.insert(name, first.clone(), data)?;
                tx.insert(name, second.clone(), [3u8, 4, 5])?;
            }
            tx.commit()?;
            drop(tx);
            let read = db.get_transaction()?;
            let sub = child.then(|| read.select_table(name, 0, 0)).transpose()?;
            for key in [first, second] {
                let row = match &sub {
                    Some(t) => t.select_row::<_, Vec<u8>>(key)?,
                    None => read.select::<_, Vec<u8>>(name, key)?,
                };
                check_link(&read, sub.as_ref(), name, &row)?;
            }
            for offset in [0, 2, 4, 5, 6] {
                let value = read_link(&read, sub.as_ref(), name, offset)?;
                println!(
                    "{name}-prefix {depth} {} {offset} {value}",
                    u8::from(terminal)
                );
            }
        }
    }
    Ok(())
}

fn direct_reservations(home: &Path) -> Result<()> {
    for medium in ["m", "d", "r"] {
        let path = home.join(medium);
        let db = match medium {
            "m" => DBreezeEngine::memory()?,
            "r" => DBreezeEngine::with_config(Configuration {
                remote: Some(Remote(Arc::new(RemoteTablesHandler::new(path)?))),
                folder: Some("reserved".into()),
                ..Configuration::default()
            })?,
            _ => DBreezeEngine::open(path)?,
        };
        let name = "held";
        let link = {
            let mut seed = db.get_transaction()?;
            seed.insert(name, 1, 7)?;
            seed.commit()?;
            let bytes = [0u8, 0, 0, 1, 0, 0, 1, 0, 0xef, 0xac];
            let block = seed.insert_data_block(name, &bytes[..])?;
            seed.commit()?;
            (u64::from_be_bytes(block[..8].try_into().unwrap()) + 1).to_be_bytes()
        };
        for kind in ["none", "other", "exact", "mask", "write", "wildwrite"] {
            for commit in [false, true] {
                let sample = |tx: &Transaction<'_>, phase: &str| -> Result<()> {
                    let done = if commit { "True" } else { "False" };
                    let value = read_link_bytes(tx, None, name, &link)?;
                    println!("main-reservation {medium} {kind} {done} {phase} {value}");
                    Ok(())
                };
                let mut tx = db.get_transaction()?;
                sample(&tx, "before")?;
                match kind {
                    "other" => tx.synchronize_tables(&["other"])?,
                    "exact" => tx.synchronize_tables(&[name])?,
                    "mask" | "wildwrite" => tx.synchronize_tables(&["he*"])?,
                    _ => {}
                }
                sample(&tx, "reserved")?;
                if matches!(kind, "write" | "wildwrite") {
                    tx.insert(name, 1, 8)?;
                }
                sample(&tx, "draft")?;
                if commit {
                    tx.commit()?;
                } else {
                    tx.rollback_net8()?;
                }
                sample(&tx, "finished")?;
                tx.commit()?;
                sample(&tx, "empty")?;
                drop(tx);
                sample(&db.get_transaction()?, "released")?;
            }
        }
    }
    Ok(())
}

fn sibling_edits() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for high in [1u32, 3, 7, 255] {
        for (kind, plan) in [
            ("move", "A0 B0|A0x|B0x|B0y A0y|A0s B0s"),
            ("before", "A0 A0x B0|A0y B0x|A0s B0y"),
            ("low", "B0 B0x|A0 B0y|A0x"),
            ("chain", "A0 B0 A0x B0x A0y B0y|B0z A0z"),
            ("del", "A0 B0 A1 B1|B0- A1-|A0- B1-|A1 B1|B0 A0"),
            ("one", "A0 B0|A0-|A0|B0-|B0"),
            ("empty", "A0 A0- B0|A0 B0-|B0"),
            ("reuse", "B0|B0-|A0 B0|A0- B0-|B0 A0"),
            ("clear", "A0 B0 A1 B1 B2 A2|A!|B!|B3 A3|A0 B0"),
            ("both", "A0 B0 A1 B1|B! A! B0 A0|A1 B1"),
            ("turn", "A0 B0 A0- A0 B0- B0|A0- A0 B0- B0"),
            ("versions", "A0 B0 A1 B1|A0x B0x|A0- B0-|A0 B0|A! B!|A1 B1"),
            ("mix", "B0 B1|A0 A1 B0x|A1x B1-|A! B0-|B0 A0 A1 B1"),
            (
                "branch",
                "A0 B0 A1 B1 A2 B2 A3 B3|A0- B1- B2- A3-|B0x A1x|A! B!|A1 B1",
            ),
            ("triple", "A0 C0 B0|B0x C0x A0x|C0- B! A0-|A0 B0 C0"),
            ("stages", "B0 B0x|C0 C0x B0-|A0 B0 C!|B0x C0 A!|A1 B1 C1"),
            (
                "clash",
                "A0 A1 B0 C0|C0x A0- B0y|C0- A0 B0-|C1 B1 A!|A0 B0 C0",
            ),
            ("repeat", "B0 B0|B0 A0|B0 A0"),
            ("inplace", "A0 B0|B0 A0|A0 B0 A1 B1|B0 A0 B1 A1 B2 A2"),
            ("alternate", "A0 B0|A0+ B0|A0 B0+|A0+ B0+|A0 B0"),
            ("flags", "A0+ B0|A1+ B1|A2 B2+|B3+ A3+|A0x B0x"),
            (
                "flagremove",
                "A0 B0 A1 B1|A0-+ B0-|B1-+ A1-+|A0 B0|A!+ B!|A1 B1",
            ),
            ("flagclear", "A0 B0 A1 B1|A!+ B!+|A1 B1|A! B!|B0+ A0"),
            ("beforeflag", "B0+|B0+|B1+ A0|A0+ B0x|B0+ A0"),
            ("flagfirst", "A0 B0|A0+ A1 B0+ B1|A2 A3+ B2+ B3|A0x B0x"),
            ("flaglast", "A0 B0|A1 A0+ B1 B0+|B0+ B2 A0 A2+|A1 B1"),
            (
                "flagthree",
                "A0 C0 B0|C0+ B0 A0|A0+ C0 B0+|B1 A1 C1+|A!+ C! B!+",
            ),
        ] {
            let three = plan.contains('C');
            if three && high == 1 {
                continue;
            }
            let name = format!("sibling-edits-{high}-{kind}");
            let slot = |id| match id {
                b'A' => high,
                b'B' => 0,
                _ => high / 2,
            };
            for (pass, batch) in plan.split('|').enumerate() {
                let mut tx = db.get_transaction()?;
                for edit in batch.split(' ') {
                    let append = edit.ends_with('+');
                    let edit = edit.trim_end_matches('+').as_bytes();
                    let id = edit[0];
                    let mut t = tx.insert_table(&name, 0, slot(id))?;
                    if append {
                        t.technical_set_table_overwrite_is_not_allowed();
                    }
                    if edit[1] == b'!' {
                        t.remove_all_keys()?;
                    } else {
                        let n = edit[1] - b'0';
                        let key = vec![1 + n / 2, n];
                        match edit[edit.len() - 1] {
                            b'-' => assert!(t.remove_key(key)?),
                            op => {
                                let length = match op {
                                    b'x' => 19,
                                    b'y' => 51,
                                    b'z' => 89,
                                    b's' => 5,
                                    _ => 4,
                                };
                                t.insert(key, vec![id + n; length])?;
                            }
                        }
                    }
                    t.close_table();
                }
                tx.commit()?;
                drop(tx);
                let tx = db.get_transaction()?;
                for id in (if three { "PABC" } else { "PAB" }).bytes() {
                    let sub = (id != b'P')
                        .then(|| tx.select_table(&name, 0, slot(id)))
                        .transpose()?;
                    let (group, count) = match &sub {
                        None => ("main-sibling-edits", tx.count(&name)? as usize),
                        Some(t) => ("child-sibling-edits", t.count() as usize),
                    };
                    for offset in [0, 1, 4, 5, 6] {
                        let result = read_link(&tx, sub.as_ref(), &name, offset)?;
                        let links = sibling_links(&tx, sub.as_ref(), &name, offset)?;
                        println!(
                            "{group} {high} {kind} {pass} {} {offset} {count} {result}{links}",
                            char::from(id)
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn sibling_slots() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for high in [1u32, 3, 7, 255, 603, 604, 16384] {
        for (kind, plan) in [
            ("pair", "AB"),
            ("split", "A B"),
            ("zigzag", "ABABBA"),
            ("again", "AAB"),
            ("cycles", "AB BA ABAB A B"),
            ("grow", "B A"),
            ("grow-once", "BA"),
            ("expand", "BA AB BAAB A B"),
            ("three", "ACB BCA CABAC C B A"),
            ("steps", "BCA ABC"),
            ("later", "B C A ABC"),
        ] {
            let three = plan.contains('C');
            if high == 1 && three || high > 255 && kind != "grow-once" {
                continue;
            }
            let name = format!("sibling{high}-{kind}");
            let slot = |id| match id {
                b'A' => high,
                b'B' => 0,
                _ => high / 2,
            };
            let mut counts = [0u8; 3];
            for (pass, batch) in plan.split(' ').enumerate() {
                let mut tx = db.get_transaction()?;
                for id in batch.bytes() {
                    let mut t = tx.insert_table(&name, 0, slot(id))?;
                    let count = &mut counts[usize::from(id - b'A')];
                    let n = *count;
                    *count += 1;
                    t.insert(vec![1 + n / 2, n], i32::from(id) * 100 + i32::from(n))?;
                    t.close_table();
                }
                tx.commit()?;
                drop(tx);
                if counts[0] == 0 || counts[1] == 0 {
                    continue;
                }
                let tx = db.get_transaction()?;
                for id in (if three { "PABC" } else { "PAB" }).bytes() {
                    let sub = (id != b'P')
                        .then(|| tx.select_table(&name, 0, slot(id)))
                        .transpose()?;
                    if let Some(t) = &sub {
                        assert_eq!(
                            t.count() as usize,
                            usize::from(counts[usize::from(id - b'A')])
                        );
                    }
                    let group = if sub.is_none() {
                        "main-sibling"
                    } else {
                        "child-sibling"
                    };
                    for offset in [0, 1, 4, 5, 6] {
                        let result = read_link(&tx, sub.as_ref(), &name, offset)?;
                        let links = sibling_links(&tx, sub.as_ref(), &name, offset)?;
                        println!(
                            "{group} {high} {kind} {pass} {} {offset} {result}{links}",
                            char::from(id)
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn removal_runs() -> Result<()> {
    const SIZE: u16 = 4100;
    for child in [false, true] {
        for clear in [false, true] {
            let db = DBreezeEngine::memory()?;
            let name = if child { "child-runs" } else { "main-runs" };
            let kind = if clear { "clear" } else { "pairs" };
            let mut tx = db.get_transaction()?;
            let size = if clear { 1 } else { SIZE };
            if child {
                let mut t = tx.insert_table(name, 0, 0)?;
                for i in 0..size {
                    t.insert(i, i32::from(i) + 1)?;
                }
                t.close_table();
            } else {
                for i in 0..size {
                    tx.insert(name, i, i32::from(i) + 1)?;
                }
            }
            tx.commit()?;
            let mut done = 0u16;
            for count in [255, 256, 257, 511, 512, 513, 1024, 1025, 2049] {
                if child {
                    let mut t = tx.insert_table(name, 0, 0)?;
                    for i in done..count {
                        if clear {
                            t.remove_all_keys()?;
                            t.insert(i + 1, i32::from(i) + 2)?;
                        } else {
                            assert!(t.remove_key(i)?);
                            assert!(t.remove_key(SIZE - 1 - i)?);
                        }
                    }
                    t.close_table();
                } else {
                    for i in done..count {
                        if clear {
                            tx.remove_all_keys(name)?;
                            tx.insert(name, i + 1, i32::from(i) + 2)?;
                        } else {
                            assert!(tx.remove_key(name, i)?);
                            assert!(tx.remove_key(name, SIZE - 1 - i)?);
                        }
                    }
                }
                tx.commit()?;
                done = count;
                let sub = child.then(|| tx.select_table(name, 0, 0)).transpose()?;
                let remaining = match &sub {
                    Some(t) => t.count(),
                    None => tx.count(name)? as usize,
                };
                assert_eq!(
                    remaining,
                    if clear {
                        1
                    } else {
                        usize::from(SIZE - 2 * count)
                    }
                );
                let key = count.to_be_bytes().to_vec();
                let row = match &sub {
                    Some(t) => t.select_row::<_, Vec<u8>>(key)?,
                    None => tx.select::<_, Vec<u8>>(name, key)?,
                };
                check_link(&tx, sub.as_ref(), name, &row)?;
                for offset in [0, 1, 4, 5, 6] {
                    let result = read_link(&tx, sub.as_ref(), name, offset)?;
                    println!("{name} {kind} {count} {offset} {result}");
                }
            }
        }
    }
    Ok(())
}

// The accepted SelectDirect contract rejects service offsets. Use the
// current reader for both invalid offsets and real links returned by Insert.
fn read_batch_link(
    tx: &Transaction<'_>,
    sub: Option<&dbreeze::NestedRead<'_>>,
    name: &str,
    address: &[u8],
) -> Result<String> {
    let hit = match sub {
        Some(table) => table.select_direct_net8::<Vec<u8>, Vec<u8>>(Some(address))?,
        None => tx.select_direct_net8::<Vec<u8>, Vec<u8>>(name, Some(address))?,
    };
    let Some(hit) = hit else {
        return Ok("miss".into());
    };
    let key = hit.row.key_net8()?;
    Ok(format!(
        "hit {} {}",
        hex(key.as_deref()),
        hex(hit.row.value_bytes()?)
    ))
}

fn long_batches() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for (child, slot) in [
        (false, 0),
        (true, 0),
        (true, 1),
        (true, 2),
        (true, 3),
        (true, 7),
        (true, 31),
        (true, 255),
    ] {
        let label = if child { "child" } else { "main" };
        for (varied, kind) in [(false, "fixed"), (true, "varied")] {
            let name = if slot == 0 {
                format!("{label}-{kind}")
            } else {
                format!("{label}-{kind}-{slot}")
            };
            let end = if slot == 0 { 1026_u16 } else { 258 };
            let mut first = [0; 8];
            for i in 0..end {
                let key = i.to_be_bytes().to_vec();
                let value = if varied {
                    vec![65 + (i % 26) as u8; 1 + usize::from(i % 7)]
                } else {
                    vec![1, 2, 3, 4]
                };
                let link = {
                    let mut tx = db.get_transaction()?;
                    let link = if child {
                        let mut t = tx.insert_table(&name, 0, slot)?;
                        if varied && i % 5 == 1 {
                            t.technical_set_table_overwrite_is_not_allowed();
                        }
                        let pointer = t.insert_or_skip(key, value, false)?.pointer;
                        t.close_table();
                        pointer
                    } else {
                        tx.insert(&name, key, value)?.pointer
                    };
                    tx.commit()?;
                    link
                };
                if i == 0 {
                    first = link;
                }
                let count = i + 1;
                let sample = if slot == 0 {
                    matches!(count, 256 | 257 | 258 | 513 | 514 | 1025 | 1026)
                } else {
                    matches!(count, 1 | 2 | 9 | 256 | 257 | 258)
                };
                if !sample && !(child && slot == 0 && count <= 16) {
                    continue;
                }
                let tx = db.get_transaction()?;
                let sub = child.then(|| tx.select_table(&name, 0, slot)).transpose()?;
                for i in [0, 1, 4, 5, 6] {
                    if sample {
                        let result = read_batch_link(&tx, sub.as_ref(), &name, &[i])?;
                        println!("{name} {count} {i} {result}");
                    }
                    if child {
                        let result = read_batch_link(&tx, None, &name, &[i])?;
                        println!("parent-{name} {count} {i} {result}");
                    }
                }
                if sample {
                    for (label, addr) in [("first", first), ("last", link)] {
                        let hit = read_batch_link(&tx, sub.as_ref(), &name, &addr)?;
                        println!("{name} {count} {label} {hit}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn interior_links(path: Option<&Path>, splits: &[Vec<Vec<u8>>]) -> Result<()> {
    const SPLIT_BASE: i32 = 1000;
    const CYCLE_BASE: i32 = 2000;
    const RESERVE_BASE: i32 = 3000;
    const APPEND_BASE: i32 = 4000;
    const LATER_BASE: i32 = 5000;
    const SINGLE_BASE: i32 = 6000;
    const WIDTH_BASE: i32 = 7000;
    const GROW_BASE: i32 = 8000;
    const MOVE_BASE: i32 = 9000;
    const REPEAT_BASE: i32 = 10000;
    const DELETE_BASE: i32 = 11000;
    const REFILL_BASE: i32 = 12000;
    const REPLACE_BASE: i32 = 13000;
    const EMPTY_BASE: i32 = 14000;
    const RESTART_BASE: i32 = 15000;
    const CLEAR_BASE: i32 = 16000;
    const RELOAD_BASE: i32 = 17000;
    const PAYLOAD_BASE: i32 = 18000;
    let (db, group) = match path {
        Some(p) => (DBreezeEngine::open(p)?, "interior"),
        None => (DBreezeEngine::memory()?, "memory"),
    };
    for child in [false, true] {
        let label = if child { "child" } else { "main" };
        let counts = [1, 8, 16, 24, 32, 33, 37, 64, 128, 255];
        let aligned = [(192, 1), (65536, 2), (256, 3), (257, 6)];
        let fixtures = counts
            .into_iter()
            .map(|n| (n, 0, 0))
            .chain(
                aligned
                    .into_iter()
                    .filter(|_| path.is_none())
                    .map(|(pos, i)| (1, pos, i)),
            )
            .chain((0..splits.len() as i32).map(|i| (SPLIT_BASE + i, 0, 0)))
            .chain((0..splits.len() as i32).map(|i| (CYCLE_BASE + i, 0, 0)))
            .chain((0..splits.len() as i32).map(|i| (RESERVE_BASE + i, 0, 0)))
            .chain(
                [
                    APPEND_BASE,
                    LATER_BASE,
                    SINGLE_BASE,
                    GROW_BASE,
                    MOVE_BASE,
                    REPEAT_BASE,
                    DELETE_BASE,
                    REFILL_BASE,
                    REPLACE_BASE,
                    EMPTY_BASE,
                    RESTART_BASE,
                    CLEAR_BASE,
                    RELOAD_BASE,
                ]
                .into_iter()
                .flat_map(|base| {
                    splits
                        .iter()
                        .enumerate()
                        .filter(move |(_, keys)| base >= GROW_BASE || keys.len() <= 256)
                        .map(move |(i, _)| (base + i as i32, 0, 0))
                }),
            )
            .chain(
                [
                    EMPTY_BASE + 999,
                    RESTART_BASE + 999,
                    CLEAR_BASE + 999,
                    RELOAD_BASE + 999,
                ]
                .into_iter()
                .filter(|_| path.is_none())
                .map(|n| (n, 0, 0)),
            )
            .chain(
                (PAYLOAD_BASE..PAYLOAD_BASE + 6)
                    .filter(|_| path.is_none())
                    .map(|n| (n, 0, 0)),
            )
            .chain(
                [31, 32, 33, 37, 38, 39, 63, 64, 65, 128, 255]
                    .into_iter()
                    .filter(|_| path.is_none() && !child)
                    .map(|i| (WIDTH_BASE + i, 0, 0)),
            );
        for (n, position, offset) in fixtures {
            let mut name = format!("{}{n}", if child { "sub" } else { "top" });
            if path.is_none() {
                name.push_str(&format!("-{position}"));
                if position != 0 {
                    let mut tx = db.get_transaction()?;
                    let bytes = vec![0u8; position - if child { 161 } else { 72 }];
                    if child {
                        tx.insert_table(&name, 0, 0)?.insert(vec![1u8], bytes)?;
                    } else {
                        tx.insert(&name, vec![1u8], bytes)?;
                    }
                    tx.commit()?;
                } else if n >= PAYLOAD_BASE {
                    let units = [16usize, 17, 32][(n - PAYLOAD_BASE) as usize % 3];
                    let len = units * 65537 - if child { 195 } else { 106 };
                    let second = if n >= PAYLOAD_BASE + 3 { len / 2 } else { 0 };
                    let data = (0..len + 3)
                        .map(|i| (i * 13 + (i >> 10)) as u8)
                        .collect::<Vec<_>>();
                    let mut tx = db.get_transaction()?;
                    let (a, b) = data.split_at(len - second);
                    if child {
                        let mut t = tx.insert_table(&name, 0, 0)?;
                        t.insert(vec![1u8, 1], a)?;
                        t.insert(vec![1u8, 2], b)?;
                    } else {
                        tx.insert(&name, vec![1u8, 1], a)?;
                        tx.insert(&name, vec![1u8, 2], b)?;
                    }
                    tx.commit()?;
                    if second != 0 {
                        if child {
                            tx.insert_table(&name, 0, 0)?
                                .insert(vec![1u8, 3], vec![7u8])?;
                        } else {
                            tx.insert(&name, vec![1u8, 3], vec![7u8])?;
                        }
                        tx.commit()?;
                    }
                } else if n >= DELETE_BASE {
                    let single = [vec![1u8]];
                    let keys: &[Vec<u8>] = if n % 1000 == 999 {
                        &single
                    } else {
                        &splits[(n % 1000) as usize]
                    };
                    let mut tx = db.get_transaction()?;
                    let rounds = if (REFILL_BASE..REPLACE_BASE).contains(&n)
                        || (RESTART_BASE..CLEAR_BASE).contains(&n)
                        || n >= RELOAD_BASE
                    {
                        3
                    } else {
                        2
                    };
                    for round in 0..rounds {
                        if round == 1 && n >= CLEAR_BASE {
                            if child {
                                let mut sub = tx.insert_table(&name, 0, 0)?;
                                sub.remove_all_keys()?;
                                sub.close_table();
                            } else {
                                tx.remove_all_keys(&name)?;
                            }
                            tx.commit()?;
                            continue;
                        }
                        let step = if round == 0 || n >= EMPTY_BASE { 1 } else { 3 };
                        let changes = keys.iter().enumerate().step_by(step).map(|(i, k)| {
                            let value = if round == 0 {
                                i as i32 + 1
                            } else {
                                -(i as i32) - 1
                            };
                            (k, value)
                        });
                        if child {
                            let mut sub = tx.insert_table(&name, 0, 0)?;
                            for (key, value) in changes {
                                if round == 1 {
                                    assert!(sub.remove_key(key.clone())?);
                                    if !(REPLACE_BASE..EMPTY_BASE).contains(&n) {
                                        continue;
                                    }
                                }
                                sub.insert(key.clone(), value)?;
                            }
                            sub.close_table();
                        } else {
                            for (key, value) in changes {
                                if round == 1 {
                                    assert!(tx.remove_key(&name, key.clone())?);
                                    if !(REPLACE_BASE..EMPTY_BASE).contains(&n) {
                                        continue;
                                    }
                                }
                                tx.insert(&name, key.clone(), value)?;
                            }
                        }
                        tx.commit()?;
                    }
                } else if (RESERVE_BASE..APPEND_BASE).contains(&n) || n >= GROW_BASE {
                    let keys = &splits[(n % 1000) as usize];
                    let mut tx = db.get_transaction()?;
                    let rounds = if n >= GROW_BASE { 2 } else { 3 };
                    for round in 0..rounds {
                        let disable = round == 1 && (MOVE_BASE..REPEAT_BASE).contains(&n);
                        let changes = keys
                            .iter()
                            .enumerate()
                            .filter_map(|(i, key)| {
                                let mut len = match round {
                                    0 => 20,
                                    1 if i % 3 != 2 => i % 8,
                                    2 if i % 3 == 0 => 16,
                                    _ => return None,
                                };
                                if (GROW_BASE..MOVE_BASE).contains(&n) || n >= REPEAT_BASE {
                                    len = if round == 0 { 1 } else { 16 };
                                }
                                let first = (key.clone(), vec![(i + round + 1) as u8; len]);
                                let next = (n >= REPEAT_BASE && round == 1 && i % 3 == 0)
                                    .then(|| (key.clone(), vec![0u8; 31]));
                                Some(std::iter::once(first).chain(next))
                            })
                            .flatten();
                        if disable && !child {
                            tx.technical_set_table_overwrite_is_not_allowed(&name)?;
                        }
                        if child {
                            let mut sub = tx.insert_table(&name, 0, 0)?;
                            if disable {
                                sub.technical_set_table_overwrite_is_not_allowed();
                            }
                            for (key, bytes) in changes {
                                sub.insert(key, bytes)?;
                            }
                        } else {
                            for (key, bytes) in changes {
                                tx.insert(&name, key, bytes)?;
                            }
                        }
                        tx.commit()?;
                    }
                } else {
                    let sequence = n % 1000;
                    let keys: Vec<_> = if (SPLIT_BASE..WIDTH_BASE).contains(&n) {
                        splits[sequence as usize].clone()
                    } else {
                        (1..=sequence).map(|i| vec![i as u8]).collect()
                    };
                    let step = if (CYCLE_BASE..SINGLE_BASE).contains(&n) {
                        (1 + sequence as usize % 6)
                            .min(keys.len() - 1)
                            .max(keys.len().div_ceil(256))
                    } else {
                        keys.len()
                    };
                    for (batch, part) in keys.chunks(step).enumerate() {
                        let disable = n >= APPEND_BASE
                            && batch == usize::from((LATER_BASE..SINGLE_BASE).contains(&n));
                        let mut tx = db.get_transaction()?;
                        if disable && !child {
                            tx.technical_set_table_overwrite_is_not_allowed(&name)?;
                        }
                        if child {
                            let mut sub = tx.insert_table(&name, 0, 0)?;
                            if disable {
                                sub.technical_set_table_overwrite_is_not_allowed();
                            }
                            for (i, key) in part.iter().enumerate() {
                                sub.insert(key.clone(), (batch * step + i + 1) as i32)?;
                            }
                            sub.close_table();
                        } else {
                            for (i, key) in part.iter().enumerate() {
                                tx.insert(&name, key.clone(), (batch * step + i + 1) as i32)?;
                            }
                        }
                        tx.commit()?;
                    }
                }
            }
            let tx = db.get_transaction()?;
            let sub = child.then(|| tx.select_table(&name, 0, 0)).transpose()?;
            let offsets = if path.is_some() {
                (4u8..=8).chain(30..=61)
            } else {
                (4..=8).chain(30..=57)
            };
            let chosen = [0u8, if n >= PAYLOAD_BASE { 2 } else { 1 }]
                .into_iter()
                .filter(|_| n >= CYCLE_BASE)
                .chain(
                    (offset != 0)
                        .then_some(offset)
                        .into_iter()
                        .chain(offsets.filter(|&i| offset == 0 && (n < SPLIT_BASE || i <= 6))),
                );
            let sample = if position == 0 { n } else { -(position as i32) };
            for i in chosen {
                let result = read_link(&tx, sub.as_ref(), &name, i)?;
                println!("{label}-{group} {sample} {i} {result}");
            }
        }
    }
    Ok(())
}
fn direct_headers(medium: &str, db: &DBreezeEngine) -> Result<()> {
    let samples = [
        "00000200000002CAFEABCD",
        "0100020000000200000002CAFEABCD",
        "0100020000000200000001CAFEABCD",
        "0100020000000200001000CAFEABCD",
        "000002FFFFFFFFCAFE",
        "0100028000000000000000CAFE",
        "00000100000000CA",
        "00000000000000AA",
        "0200020000000200000002CAFEABCD",
        "FF00020000000000000000CAFE",
        "0200028000000000000000CAFE",
        "00006800000001CACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACA0A",
        "0100650000000100000002EFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFAC",
        "0500650000000100000002EFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFAC",
        "00000100000100EFACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACAC",
        "",
        "00",
        "0001",
        "00FFFF",
        "00000100",
        "0000010000",
        "000001000000",
        "0100",
        "0100F1",
        "01000000000000",
        "01000000000000000000",
        "0100000000000000000000",
        "00000000000000",
        "00000100000000",
        "00000200000000CC",
        "00000500000002CCDD",
        "00000200000001CCDD",
        "00000200000002CCDDEE",
        "00000000000001",
        "0100000000000100000001",
        "0200",
        "02",
        "00000080",
        "FFFFFFFF",
        "00008000000000AB",
        "00000100001000DEAD",
        "0100010000100000001000DEAD",
        "00006800000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
        "00006900000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
        "0100640000000200000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
        "0100650000000200000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
        "00000100000FF8CC",
        "00000100000FF9CC",
        "01000100000FF400000FF4CC",
        "01000100000FF500000FF5CC",
        "0000020000000101",
        "0100010000000000",
    ];
    for child in [false, true] {
        let label = if child { "child" } else { "main" };
        for (i, sample) in samples.iter().enumerate() {
            let name = format!("header{label}{i}");
            let mut bytes = vec![0u8];
            bytes.extend(
                (0..sample.len())
                    .step_by(2)
                    .map(|p| u8::from_str_radix(&sample[p..p + 2], 16).unwrap()),
            );
            let mut pos = [0; 8];
            {
                let mut seed = db.get_transaction()?;
                if child {
                    seed.insert_table(&name, 0, 0)?.insert(1, 2)?;
                } else {
                    seed.insert(&name, 1, 2)?;
                }
                seed.commit()?;
            }
            for phase in 0..2 {
                let mut tx = db.get_transaction()?;
                let result = {
                    let mut t;
                    let found = if child && phase == 0 {
                        t = tx.insert_table(&name, 0, 0)?;
                        let block = t.insert_data_block(None, bytes.as_slice())?;
                        pos =
                            (u64::from_be_bytes(block[..8].try_into().unwrap()) + 1).to_be_bytes();
                        t.select_direct_net8::<Vec<u8>, Vec<u8>>(Some(&pos))
                    } else if child {
                        tx.select_table(&name, 0, 0)?
                            .select_direct_net8::<Vec<u8>, Vec<u8>>(Some(&pos))
                    } else {
                        if phase == 0 {
                            let block = tx.insert_data_block(&name, bytes.as_slice())?;
                            pos = (u64::from_be_bytes(block[..8].try_into().unwrap()) + 1)
                                .to_be_bytes();
                        }
                        tx.select_direct_net8::<Vec<u8>, Vec<u8>>(&name, Some(&pos))
                    };
                    describe(found.and_then(|selected| {
                        let Some(hit) = selected else {
                            return Ok("miss".to_owned());
                        };
                        let k = describe(hit.row.key_net8().map(|k| hex(k.as_deref())))?;
                        let v = describe(hit.row.value_bytes().map(hex))?;
                        Ok(format!("hit {k} {v}"))
                    }))?
                };
                println!("{label}-header {medium} {i} {phase} {result}");
                if phase == 0 {
                    tx.commit()?;
                }
            }
        }
    }
    Ok(())
}
fn direct_limits(medium: &str, db: &DBreezeEngine) -> Result<()> {
    for child in [false, true] {
        let label = if child { "child" } else { "main" };
        for count in [1, 8, 16, 24, 32, 38, 64, 96, 128, 255] {
            let name = format!("end{label}{count}");
            for phase in 0..4 {
                let mut tx = db.get_transaction()?;
                {
                    let draft = phase == 0 || phase == 2;
                    enum View<'t, 'a> {
                        Writer(NestedTable<'t>),
                        Reader(dbreeze::NestedRead<'t>),
                        Main(&'t Transaction<'a>),
                    }
                    let data = (1..=if phase == 0 { count } else { 1 })
                        .map(|i| (vec![i as u8], if phase == 0 { i } else { 71 }));
                    let view = if child && draft {
                        let mut t = tx.insert_table(&name, 0, 0)?;
                        for (k, v) in data {
                            t.insert(k, v)?;
                        }
                        View::Writer(t)
                    } else if child {
                        View::Reader(tx.select_table(&name, 0, 0)?)
                    } else {
                        if draft {
                            for (k, v) in data {
                                tx.insert(&name, k, v)?;
                            }
                        }
                        View::Main(&tx)
                    };
                    let found = match &view {
                        View::Writer(t) => t.select_row::<_, i32>(vec![1u8])?,
                        View::Reader(t) => t.select_row::<_, i32>(vec![1u8])?,
                        View::Main(tx) => tx.select::<_, i32>(&name, vec![1u8])?,
                    };
                    let select = |bytes: &[u8]| match &view {
                        View::Writer(t) => t.select_direct_net8::<Vec<u8>, i32>(Some(bytes)),
                        View::Reader(t) => t.select_direct_net8::<Vec<u8>, i32>(Some(bytes)),
                        View::Main(tx) => tx.select_direct_net8::<Vec<u8>, i32>(&name, Some(bytes)),
                    };
                    let link = found.link_to_value().unwrap();
                    let direct = select(&link)?.unwrap();
                    assert_eq!(direct.link_to_value.as_ref(), link);
                    println!(
                        "{label}-end {medium} {count} {phase} current x{} {}",
                        BytesProcessing::to_hex(&direct.row.key),
                        direct.row.value()?.unwrap()
                    );
                    for pos in [
                        0u64,
                        1 << 28,
                        1 << 40,
                        i32::MAX as u64,
                        i64::MAX as u64,
                        1 << 63,
                        u64::MAX,
                    ] {
                        let result = match select(&pos.to_be_bytes()) {
                            Ok(None) => "miss",
                            Ok(Some(_)) => "hit",
                            Err(e) => {
                                if let Some(field) = FieldError::from_io(&e) {
                                    field.exception_name()
                                } else {
                                    return Err(e);
                                }
                            }
                        };
                        println!("{label}-end {medium} {count} {phase} {pos} {result}");
                    }
                }
                if phase == 0 {
                    tx.commit()?;
                }
                if phase == 2 {
                    tx.rollback();
                }
            }
        }
    }
    Ok(())
}
fn direct_links(medium: &str, db: &DBreezeEngine) -> Result<()> {
    for child in [false, true] {
        let label = if child { "child" } else { "main" };
        let name = format!("links{label}");
        let mut links = [[0; 8]; 6];
        {
            let mut tx = db.get_transaction()?;
            for (i, p) in links.iter_mut().enumerate() {
                *p = if child {
                    tx.insert_table(&name, 0, 0)?
                        .insert_or_skip(KEYS[i + 1], VALUES[i], false)?
                } else {
                    tx.insert(&name, KEYS[i + 1], VALUES[i])?
                }
                .pointer;
            }
            tx.commit()?;
        }
        for lazy in [false, true] {
            for draft in [false, true] {
                let mut tx = db.get_transaction()?;
                tx.values_lazy_loading_is_on = lazy;
                if draft && !child {
                    tx.insert(&name, "tail", VALUES[4])?;
                }
                enum LinkSource<'t, 'a> {
                    Writer(NestedTable<'t>),
                    Reader(dbreeze::NestedRead<'t>),
                    Main(&'t Transaction<'a>),
                }
                let view = if child && draft {
                    let mut t = tx.insert_table(&name, 0, 0)?;
                    t.values_lazy_loading_is_on = lazy;
                    t.insert("tail", VALUES[4])?;
                    LinkSource::Writer(t)
                } else if child {
                    let mut t = tx.select_table(&name, 0, 0)?;
                    t.values_lazy_loading_is_on = lazy;
                    LinkSource::Reader(t)
                } else {
                    LinkSource::Main(&tx)
                };
                let header = format!("{medium} {} {}", u8::from(lazy), u8::from(draft));
                let emit = |index: i32, tag: &str, address: Option<&[u8]>| -> Result<()> {
                    let selected = match &view {
                        LinkSource::Writer(t) => t.select_direct_net8::<String, Vec<u8>>(address),
                        LinkSource::Reader(t) => t.select_direct_net8::<String, Vec<u8>>(address),
                        LinkSource::Main(tx) => {
                            tx.select_direct_net8::<String, Vec<u8>>(&name, address)
                        }
                    };
                    let result = match selected {
                        Ok(Some(hit)) => {
                            let link = if hit.link_to_value.as_ref() == links[index as usize] {
                                "canonical"
                            } else if Some(hit.link_to_value.as_ref()) == address {
                                "input"
                            } else {
                                "other"
                            };
                            assert_eq!(hit.row.link_to_value(), Some(links[index as usize]));
                            format!("{link} {}", pair(Some(hit.row))?)
                        }
                        Ok(None) => "- _".into(),
                        Err(e) => {
                            if let Some(field) = FieldError::from_io(&e) {
                                format!("!{}", field.exception_name())
                            } else {
                                return Err(e);
                            }
                        }
                    };
                    println!("{label}-link {header} {index} {tag} {result}");
                    Ok(())
                };
                emit(-1, "null", None)?;
                emit(-1, "empty", Some(&[]))?;
                emit(-1, "zero", Some(&[0; 16]))?;
                for (i, p) in links.iter().enumerate() {
                    let i = i as i32;
                    let trimmed = &p[p.iter().position(|&b| b != 0).unwrap()..];
                    emit(i, "short", Some(trimmed))?;
                    emit(i, "five", Some(&p[3..]))?;
                    emit(i, "eight", Some(p))?;
                    emit(i, "pad", Some(&[&[0; 3][..], p].concat()))?;
                    emit(i, "long", Some(&[&[0; 128][..], trimmed].concat()))?;
                    let mut ext = [0u8; 9];
                    ext[0] = 1;
                    ext[1..].copy_from_slice(&(u64::from_be_bytes(*p) - 1).to_be_bytes());
                    emit(i, "folded", Some(&ext))?;
                }
            }
        }
        let tx = db.get_transaction()?;
        let absent = if child {
            tx.select_table(&name, 3, 7)?
                .select_direct_net8::<String, Vec<u8>>(Some(&links[0]))?
        } else {
            tx.select_direct_net8::<String, Vec<u8>>("missing-links", Some(&links[0]))?
        };
        println!(
            "{label}-link {medium} missing {}",
            pair(absent.map(|a| a.row))?
        );
    }
    Ok(())
}
fn bounds_after_write(medium: &str, db: &DBreezeEngine) -> Result<()> {
    for child in [false, true] {
        let label = if child { "child" } else { "main" };
        for lazy in [false, true] {
            let flag = u8::from(lazy);
            let name = format!("timing{label}{flag}");
            let write = |a: i32, b: i32| -> Result<()> {
                let mut tx = db.get_transaction()?;
                if child {
                    let mut t = tx.insert_table(&name, 0, 0)?;
                    t.insert(1, a)?;
                    t.insert(9, b)?;
                } else {
                    tx.insert(&name, 1, a)?;
                    tx.insert(&name, 9, b)?;
                }
                tx.commit()
            };
            write(11, 99)?;
            let mut tx = db.get_transaction()?;
            tx.values_lazy_loading_is_on = lazy;
            let (lo, hi, point, direct) = if child {
                let mut t = tx.select_table(&name, 0, 0)?;
                t.values_lazy_loading_is_on = lazy;
                let point = t.select_row::<_, i32>(1)?;
                let ptr = point.link_to_value().unwrap();
                let direct = t.select_direct_net8::<i32, i32>(Some(&ptr))?.unwrap().row;
                (
                    t.min::<i32, i32>()?.unwrap(),
                    t.max::<i32, i32>()?.unwrap(),
                    point,
                    direct,
                )
            } else {
                let point = tx.select::<_, i32>(&name, 1)?;
                let direct = tx.select_direct::<i32, i32>(&name, point.link_to_value().unwrap())?;
                (
                    tx.min::<i32, i32>(&name)?.unwrap(),
                    tx.max::<i32, i32>(&name)?.unwrap(),
                    point,
                    direct,
                )
            };
            std::thread::scope(|s| s.spawn(|| write(12, 98)).join().unwrap())?;
            println!(
                "{label}-timing {medium} {flag} {} {} {} {}",
                lo.value()?.unwrap(),
                hi.value()?.unwrap(),
                point.value()?.unwrap(),
                direct.value()?.unwrap()
            );
        }
    }
    Ok(())
}
fn check_null_rename(result: Result<Option<Pointer>>) {
    let err = result.expect_err("null rename accepted");
    assert_eq!(
        DBreezeException::from_io(&err).unwrap().code,
        dbreeze::exceptions::DBreezeErrorCode::NullKey
    );
}

fn states(medium: &str, db: &DBreezeEngine) -> Result<()> {
    for child in [false, true] {
        let label = if child { "child" } else { "main" };
        for lazy in [false, true] {
            let flag = u8::from(lazy);
            let name = format!("range{label}{flag}");
            enum View<'t, 'a> {
                Main(&'t Transaction<'a>),
                Sub(dbreeze::NestedRead<'t>),
            }
            let read = |phase: &str, mut v: View<'_, '_>| -> Result<()> {
                if let View::Sub(t) = &mut v {
                    t.values_lazy_loading_is_on = lazy;
                }
                let (count, lo, hi) = match &v {
                    View::Main(tx) => (tx.count(&name)?, tx.min(&name)?, tx.max(&name)?),
                    View::Sub(t) => (t.try_count()? as u64, t.min()?, t.max()?),
                };
                println!(
                    "{label}-bounds {medium} {flag} {phase} {count} {} {}",
                    pair(lo)?,
                    pair(hi)?
                );
                for (i, key) in KEYS.iter().enumerate() {
                    let get = |scope: bool| -> Result<String> {
                        let k = key.map(str::to_owned);
                        let row = match &v {
                            View::Main(tx) if scope => {
                                tx.select_with_read_visibility_scope::<_, Vec<u8>>(&name, k)?
                            }
                            View::Main(tx) => tx.select::<_, Vec<u8>>(&name, k)?,
                            View::Sub(t) if scope => t.committed()?.select_row::<_, Vec<u8>>(k)?,
                            View::Sub(t) => t.select_row::<_, Vec<u8>>(k)?,
                        };
                        if !row.exists() {
                            return Ok("_".into());
                        }
                        Ok(format!("{i}={}", hex(row.value_bytes()?)))
                    };
                    println!(
                        "{label}-point {medium} {flag} {phase} {i} {} {} {}",
                        get(false)?,
                        get(false)?,
                        get(true)?
                    );
                }
                Ok(())
            };
            let check = |phase: &str| -> Result<()> {
                let mut tx = db.get_transaction()?;
                tx.values_lazy_loading_is_on = lazy;
                if child {
                    read(phase, View::Sub(tx.select_table(&name, 0, 0)?))
                } else {
                    read(phase, View::Main(&tx))
                }
            };
            check("missing")?;
            {
                let mut tx = db.get_transaction()?;
                tx.values_lazy_loading_is_on = lazy;
                if child {
                    let mut t = tx.insert_table(&name, 0, 0)?;
                    for (i, value) in VALUES.iter().enumerate() {
                        t.insert(KEYS[i + 1], *value)?;
                    }
                    read("insert", View::Sub(t.as_read()))?;
                } else {
                    for (i, value) in VALUES.iter().enumerate() {
                        tx.insert(&name, KEYS[i + 1], *value)?;
                    }
                    read("insert", View::Main(&tx))?;
                }
                tx.commit()?;
            }
            check("base")?;
            for clear in [false, true] {
                for commit in [false, true] {
                    let phase = if clear { "clear" } else { "edit" };
                    {
                        let mut tx = db.get_transaction()?;
                        tx.values_lazy_loading_is_on = lazy;
                        if child {
                            let mut t = tx.insert_table(&name, 0, 0)?;
                            if clear {
                                t.remove_all_keys()?;
                            } else {
                                check_null_rename(t.change_key_net8(Some(""), None));
                                t.change_key("a", "a")?;
                                t.change_key("aa", "b")?;
                                t.remove_key("🧊")?;
                                t.insert("lost", VALUES[4])?;
                            }
                            read(phase, View::Sub(t.as_read()))?;
                        } else {
                            if clear {
                                tx.remove_all_keys(&name)?;
                            } else {
                                check_null_rename(tx.change_key_net8(&name, Some(""), None));
                                tx.change_key(&name, "a", "a")?;
                                tx.change_key(&name, "aa", "b")?;
                                tx.remove_key(&name, "🧊")?;
                                tx.insert(&name, "lost", VALUES[4])?;
                            }
                            read(phase, View::Main(&tx))?;
                        }
                        if commit {
                            tx.commit()?;
                        } else {
                            tx.rollback();
                        }
                    }
                    check(match (clear, commit) {
                        (false, false) => "rolled",
                        (false, true) => "committed",
                        (true, false) => "restored",
                        (true, true) => "empty",
                    })?;
                }
            }
        }
    }
    Ok(())
}
fn clear_series(medium: &str, db: &DBreezeEngine) -> Result<()> {
    for recreate in 0..2 {
        {
            let mut tx = db.get_transaction()?;
            let result = match tx.remove_all_keys_net8(None, recreate != 0) {
                Ok(()) => "ok",
                Err(e) => {
                    if let Some(field) = FieldError::from_io(&e) {
                        field.exception_name()
                    } else {
                        return Err(e);
                    }
                }
            };
            println!("main-clear-null {medium} {recreate} {result}");
        }
        for state in 0..4 {
            for repeat in 0..2 {
                for finish in 0..3 {
                    let name = format!("clear{recreate}{state}{repeat}{finish}");
                    let emit = |tx: &mut Transaction<'_>, phase: &str| -> Result<()> {
                        let mut flags = 0;
                        for i in 1..=5 {
                            if tx.select::<i32, i32>(&name, i)?.exists() {
                                flags |= 1 << (i - 1);
                            }
                            match tx.select_with_read_visibility_scope::<i32,i32>(&name,i) {
                                Ok(r)=>if r.exists(){flags|=1<<(i+7);},
                                Err(e) if DBreezeException::from_io(&e).is_some_and(|db|db.code==dbreeze::exceptions::DBreezeErrorCode::StaleTableLinks)=>flags|=1<<(i+15),
                                Err(e)=>return Err(e),
                            }
                            tx.read_visibility_scope_modifier_generate_new_table_for_read = true;
                            if tx
                                .select_with_read_visibility_scope::<i32, i32>(&name, i)?
                                .exists()
                            {
                                flags |= 1 << (i + 23);
                            }
                            tx.read_visibility_scope_modifier_generate_new_table_for_read = false;
                        }
                        let exists = if db.scheme().if_user_table_exists(&name)? {
                            "True"
                        } else {
                            "False"
                        };
                        println!(
                            "main-clear {medium} {name} {phase} {} {flags} {exists}",
                            tx.count(&name)?
                        );
                        Ok(())
                    };
                    if state > 0 {
                        let mut seed = db.get_transaction()?;
                        seed.insert(&name, 1, 11)?;
                        seed.commit()?;
                    }
                    {
                        let mut tx = db.get_transaction()?;
                        if state == 3 {
                            tx.technical_set_table_overwrite_is_not_allowed(&name)?;
                        }
                        if state >= 2 {
                            tx.insert(&name, 2, 22)?;
                        }
                        if state == 3 {
                            tx.insert_random_key_sorter(&name, 3, 33)?;
                        }
                        emit(&mut tx, "before")?;
                        tx.remove_all_keys_net8(Some(&name), recreate != 0)?;
                        emit(&mut tx, "empty")?;
                        if repeat != 0 {
                            tx.insert(&name, 4, 44)?;
                            tx.remove_all_keys_net8(Some(&name), recreate != 0)?;
                            emit(&mut tx, "again")?;
                        }
                        tx.insert(&name, 5, 55)?;
                        emit(&mut tx, "refill")?;
                        if finish == 0 {
                            tx.commit()?;
                        }
                        if finish == 1 {
                            tx.rollback_net8()?;
                        }
                        emit(&mut tx, "done")?;
                    }
                    let mut check = db.get_transaction()?;
                    emit(&mut check, "next")?;
                }
            }
        }
    }
    Ok(())
}
fn series(medium: &str, db: DBreezeEngine) -> Result<()> {
    clear_series(medium, &db)?;
    if medium == "m" {
        direct_history(&db)?;
    }
    direct_limits(medium, &db)?;
    direct_headers(medium, &db)?;
    direct_links(medium, &db)?;
    bounds_after_write(medium, &db)?;
    states(medium, &db)?;
    handle_series(medium, &db)?;
    for child in [false, true] {
        let prefix = if child { "child" } else { "main" };
        for append in [false, true] {
            let flag = u8::from(append);
            let name = format!("{prefix}{flag}");
            {
                let mut seed = db.get_transaction()?;
                if child {
                    let mut t = seed.insert_table(&name, 0, 0)?;
                    for (i, value) in VALUES.iter().enumerate() {
                        t.insert(KEYS[i + 1], *value)?;
                    }
                    if append {
                        t.technical_set_table_overwrite_is_not_allowed();
                    }
                } else {
                    for (i, value) in VALUES.iter().enumerate() {
                        seed.insert(&name, KEYS[i + 1], *value)?;
                    }
                    if append {
                        seed.technical_set_table_overwrite_is_not_allowed(&name)?;
                    }
                }
                seed.commit()?;
            }
            let trial = |op: &str, api: usize, i: usize, j: usize, skip: bool| -> Result<()> {
                let mut tx = db.get_transaction()?;
                let mut w = if child {
                    Child(tx.insert_table(&name, 0, 0)?)
                } else {
                    Main(&mut tx, &name)
                };
                if append {
                    match &mut w {
                        Main(tx, n) => tx.technical_set_table_overwrite_is_not_allowed(n)?,
                        Child(t) => t.technical_set_table_overwrite_is_not_allowed(),
                    }
                }
                let result = match w.apply(op, api, i, j, skip) {
                    Ok(result) => result,
                    Err(e) => {
                        if let Some(field) = FieldError::from_io(&e) {
                            format!("!{}", field.exception_name())
                        } else if let Some(ex) = DBreezeException::from_io(&e) {
                            format!("!{ex}")
                        } else {
                            return Err(e);
                        }
                    }
                };
                println!(
                    "{prefix}-{op}{api} {medium} {flag} {i} {j} {} {result} {}",
                    u8::from(skip),
                    w.state()?
                );
                Ok(())
            };
            for i in 0..KEYS.len() {
                for api in 0..3 {
                    for j in 0..KEYS.len() {
                        trial("rename", api, i, j, false)?;
                    }
                    trial("remove", api, i, 0, false)?;
                }
                for api in 0..4 {
                    for j in 0..VALUES.len() {
                        trial("add", api, i, j, false)?;
                        if api == 3 {
                            trial("add", api, i, j, true)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
fn root_links(path: &Path) -> Result<()> {
    let db = DBreezeEngine::open(path)?;
    let tx = db.get_transaction()?;
    for n in [1, 8, 16, 24, 32, 33, 37, 64, 128, 255] {
        let name = format!("root{n}");
        assert_eq!(tx.count(&name)?, n);
        for size in [0, 1, 8, 17] {
            let result = match tx.select_direct_net8::<Vec<u8>, i32>(&name, Some(&[0; 17][..size]))
            {
                Ok(None) => "miss",
                Ok(Some(_)) => "hit",
                Err(e) => {
                    if let Some(field) = FieldError::from_io(&e) {
                        field.exception_name()
                    } else {
                        return Err(e);
                    }
                }
            };
            println!("main-root {n} {size} {result}");
        }
    }
    Ok(())
}
fn node_reservations(home: &Path) -> Result<()> {
    for append in [false, true] {
        for n in [
            0, 1, 2, 3, 4, 5, 8, 9, 16, 17, 32, 33, 64, 65, 128, 129, 255, 256,
        ] {
            let dir = home.join(format!("reserve-{append}-{n}"));
            let path = {
                let db = DBreezeEngine::open(&dir)?;
                let mut tx = db.get_transaction()?;
                if append {
                    tx.technical_set_table_overwrite_is_not_allowed("t")?;
                }
                if n == 0 {
                    tx.insert("t", Vec::<u8>::new(), 42u8)?;
                }
                for i in 0..n {
                    tx.insert("t", vec![i as u8], i as u8)?;
                }
                tx.commit()?;
                db.scheme().get_physical_table_path("t")?.unwrap()
            };
            let append = if append { "True" } else { "False" };
            println!(
                "slots {append} {n} {}",
                BytesProcessing::to_hex(&fs::read(path)?)
            );
        }
    }
    Ok(())
}

fn restore_lifetimes(home: &Path) -> Result<()> {
    for phase in ["kept", "before", "after"] {
        for finish in ["commit", "rollback", "dispose"] {
            let dir = home.join(format!("{phase}-{finish}"));
            let mut db = DBreezeEngine::open(&dir)?;
            {
                let mut tx = db.get_transaction()?;
                tx.insert("t", 1, 11)?;
                tx.commit()?;
            }
            let path = db.scheme().get_physical_table_path("t")?.unwrap();
            if phase == "before" {
                drop(db);
                db = DBreezeEngine::open(&dir)?;
                assert_eq!(db.get_transaction()?.count("t")?, 1);
            }
            {
                let mut tx = db.get_transaction()?;
                tx.insert("donor", 2, 22)?;
                tx.insert("donor", 3, 33)?;
                tx.commit()?;
            }
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t", "donor"])?;
                tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
                match finish {
                    "commit" => tx.commit()?,
                    "rollback" => tx.rollback_net8()?,
                    _ => {}
                }
            }
            if phase == "after" {
                drop(db);
                db = DBreezeEngine::open(&dir)?;
            }
            {
                let mut tx = db.get_transaction()?;
                tx.insert("t", 4, 44)?;
                tx.commit()?;
            }
            drop(db);
            let bytes = fs::read(path)?;
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            let mut rows = vec![];
            for key in 1..=4 {
                if let Some(value) = tx.select::<i32, i32>("t", key)?.value()? {
                    rows.push(format!("{key}={value}"));
                }
            }
            println!(
                "restore-life {phase} {finish} {} {} {}",
                tx.count("t")?,
                rows.join(","),
                BytesProcessing::to_hex(&bytes)
            );
        }
    }
    Ok(())
}

fn restore_paths(home: &Path) -> Result<()> {
    for (group, reverse) in [("restore-path", false), ("restore-reverse", true)] {
        for width in [1, 2, 4, 8, 32] {
            for extra in [0, 1] {
                let dir = home.join(format!("{group}-{width}-{extra}"));
                let key = |n: u8| {
                    let mut bytes = vec![0u8; width];
                    bytes[width - 1] = n;
                    bytes
                };
                let db = DBreezeEngine::open(&dir)?;
                for (name, first) in [("t", 1u8), ("donor", 3u8)] {
                    let mut tx = db.get_transaction()?;
                    let mut labels = [first, first + 1];
                    if reverse && name == "donor" {
                        labels.reverse();
                    }
                    for label in labels {
                        tx.insert(name, key(label), label)?;
                    }
                    if extra == 1 {
                        tx.insert(name, vec![200u8], 200u8)?;
                    }
                    tx.commit()?;
                }
                let path = db.scheme().get_physical_table_path("t")?.unwrap();
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["t", "donor"])?;
                    tx.restore_table_from_the_other_file_replay_net8(
                        Some("t"),
                        Some("donor"),
                        true,
                    )?;
                    tx.commit()?;
                }
                {
                    let mut tx = db.get_transaction()?;
                    tx.insert("t", key(5), 5u8)?;
                    tx.commit()?;
                }
                drop(db);
                let bytes = fs::read(path)?;
                let next = DBreezeEngine::open(&dir)?;
                let tx = next.get_transaction()?;
                assert_eq!(tx.count("t")?, 3 + extra);
                for label in 3..=4 {
                    assert!(!tx.select::<_, u8>("t", key(label))?.exists());
                }
                assert_eq!(tx.select::<_, u8>("t", key(5))?.value()?, Some(5));
                assert!(tx.verify_table("t").is_err());
                println!(
                    "{group} {width} {extra} {}",
                    BytesProcessing::to_hex(&bytes)
                );
            }
        }
    }
    Ok(())
}

fn restore_widths(home: &Path) -> Result<()> {
    for depth in [0, 1, 7, 31] {
        for (before, after) in [(0, 5), (5, 0), (2, 6)] {
            for order in [0, 1] {
                for mode in ["once", "same", "next"] {
                    let dir = home.join(format!("width-{depth}-{before}-{after}-{order}-{mode}"));
                    let key = |n: u8, suffix: usize| {
                        let mut bytes = vec![0u8; depth + 1];
                        bytes[depth] = n;
                        bytes.resize(bytes.len() + suffix, n + 32);
                        bytes
                    };
                    let db = DBreezeEngine::open(&dir)?;
                    let labels = if order == 0 { [3, 4] } else { [4, 3] };
                    let old = if order == 0 { [1, 2] } else { [10, 20] };
                    for (name, suffix, names) in [
                        ("t", before, &old[..]),
                        ("mid", after, &[9][..]),
                        ("donor", after, &labels[..]),
                    ] {
                        let mut tx = db.get_transaction()?;
                        for &n in names {
                            tx.insert(name, key(n, suffix), vec![n; 7 - suffix])?;
                        }
                        tx.commit()?;
                    }
                    let path = db.scheme().get_physical_table_path("t")?.unwrap();
                    let mut counts = vec![];
                    let replace = |tx: &mut Transaction<'_>, name: &str| -> Result<String> {
                        tx.restore_table_from_the_other_file_replay_net8(
                            Some("t"),
                            Some(name),
                            true,
                        )?;
                        Ok(tx.count("t")?.to_string())
                    };
                    if mode == "next" {
                        let mut tx = db.get_transaction()?;
                        tx.synchronize_tables(&["t", "mid"])?;
                        counts.push(replace(&mut tx, "mid")?);
                        tx.commit()?;
                    }
                    if mode == "next" {
                        counts.push(db.get_transaction()?.count("t")?.to_string());
                    }
                    {
                        let mut tx = db.get_transaction()?;
                        tx.synchronize_tables(&["t", "mid", "donor"])?;
                        if mode == "next" {
                            counts.push(tx.count("t")?.to_string());
                        }
                        if mode == "same" {
                            counts.push(replace(&mut tx, "mid")?);
                        }
                        counts.push(replace(&mut tx, "donor")?);
                        tx.commit()?;
                    }
                    {
                        let mut tx = db.get_transaction()?;
                        tx.insert("t", key(5, after), 5u8)?;
                        tx.commit()?;
                    }
                    drop(db);
                    println!(
                        "restore-widths {depth} {before} {after} {order} {mode} {} {}",
                        counts.join(","),
                        BytesProcessing::to_hex(&fs::read(path)?)
                    );
                }
            }
        }
    }
    Ok(())
}

fn edit_before_restore(tx: &mut Transaction<'_>, name: &str, key: u8, edit: &str) -> Result<()> {
    match edit {
        "update" => {
            tx.insert(name, key, 99u8)?;
        }
        "insert" => {
            tx.insert(name, 5u8, 55u8)?;
        }
        "delete" => {
            tx.remove_key(name, key)?;
        }
        "partial" => {
            tx.insert_part(name, key, [99u8], 0)?;
        }
        "clear" => tx.remove_all_keys_net8(Some(name), false)?,
        "skip" => {
            tx.insert_or_skip(name, key, 99u8, true)?;
        }
        "missing" => {
            tx.remove_key(name, 8u8)?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn restore_counts(home: &Path) -> Result<()> {
    for size in [1, 17] {
        for edit in [
            "update", "insert", "delete", "partial", "clear", "skip", "missing",
        ] {
            for end in ["rollback", "close"] {
                let db = DBreezeEngine::open(home.join(format!("count-{size}-{edit}-{end}")))?;
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["t", "donor"])?;
                    tx.insert("t", 1u8, 11u8)?;
                    tx.insert("t", 2u8, 22u8)?;
                    tx.insert("donor", 3u8, vec![0u8; size])?;
                    tx.commit()?;
                }
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t", "donor"])?;
                edit_before_restore(&mut tx, "t", 1, edit)?;
                tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
                let first = match tx.count("t") {
                    Ok(n) => n.to_string(),
                    Err(e)
                        if e.to_string()
                            == "FSR.WriteByOffset: offset < _fsData.Length && offset + data.Length > _fsData.Length" =>
                    {
                        "overlap".into()
                    }
                    Err(e) => return Err(e),
                };
                let retry = tx.count("t")?;
                let after = if end == "rollback" {
                    tx.rollback_net8()?;
                    tx.count("t")?.to_string()
                } else {
                    "-".into()
                };
                tx.dispose_net8()?;
                {
                    let tx = db.get_transaction()?;
                    assert_eq!(tx.count("t")?, 1);
                    assert_eq!(
                        tx.select::<_, Vec<u8>>("t", 3u8)?.value()?,
                        Some(vec![0; size])
                    );
                }
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t"])?;
                let count = tx.count("t")?;
                let error = tx.select::<_, Vec<u8>>("t", 3u8).err().unwrap();
                assert_eq!(
                    DBreezeException::from_io(&error).unwrap().code,
                    dbreeze::exceptions::DBreezeErrorCode::StaleTableLinks
                );
                println!(
                    "restore-counts {size} {edit} {end} {first} {retry} {after} {count} stale"
                );
            }
        }
    }
    Ok(())
}

fn restore_live(home: &Path) -> Result<()> {
    fn status(result: Result<()>) -> Result<&'static str> {
        use dbreeze::exceptions::TableNotOperableException;
        use std::error::Error;
        let Err(error) = result else { return Ok("ok") };
        if let Some(outer) = error
            .get_ref()
            .and_then(|e| e.downcast_ref::<TableNotOperableException>())
        {
            assert_eq!(outer.to_string(), "donor");
            let inner = outer
                .source()
                .unwrap()
                .downcast_ref::<DBreezeException>()
                .unwrap();
            assert_eq!(inner.to_string(), "Rollback of the table \"donor\" failed!");
            return Ok("TableNotOperableException");
        }
        if error.to_string()
            == "Transaction commit failed on table \"donor\"! --> Transaction rollback failed on the table \"donor\"!"
        {
            return Ok("Exception");
        }
        Err(error)
    }
    fn snapshot(tx: &Transaction<'_>, name: &str) -> Result<String> {
        let view = tx.read_replaced_table_net8(name)?;
        let mut pairs = vec![];
        for key in 1..=7u8 {
            if let Some(value) = view.select::<_, u8>(key)?.value()? {
                pairs.push(format!("{key}={value}"));
            }
        }
        Ok(format!("{}:{}", view.count(), pairs.join(",")))
    }
    for (name, key) in [("other", 7u8), ("t", 1), ("donor", 3)] {
        for edit in [
            "update", "insert", "delete", "partial", "clear", "skip", "missing",
        ] {
            for end in ["commit", "rollback", "close"] {
                let dir = home.join(format!("live-{name}-{edit}-{end}"));
                let db = DBreezeEngine::open(&dir)?;
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["t", "donor", "other"])?;
                    for (table, k) in [
                        ("t", 1u8),
                        ("t", 2),
                        ("donor", 3),
                        ("donor", 4),
                        ("other", 7),
                    ] {
                        tx.insert(table, k, k * 11)?;
                    }
                    tx.commit()?;
                }
                let path = db.scheme().get_physical_table_path("t")?.unwrap();
                let donor = db.scheme().get_physical_table_path("donor")?.unwrap();
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t", "donor", "other"])?;
                edit_before_restore(&mut tx, name, key, edit)?;
                tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
                assert!(!donor.exists());
                let count = tx.count("t")?;
                let finish = match end {
                    "commit" => status(tx.commit())?,
                    "rollback" => status(tx.rollback_net8())?,
                    _ => "-",
                };
                let dispose = status(tx.dispose_net8())?;
                let reason = if db.is_operable() {
                    "-"
                } else {
                    db.db_is_operable_reason()
                };
                drop(db);
                let data = fs::read(path)?;
                let next = DBreezeEngine::open(&dir)?;
                let tx = next.get_transaction()?;
                println!(
                    "restore-live {name} {edit} {end} {count} {finish} {dispose} {reason} {} {} {}",
                    snapshot(&tx, "t")?,
                    snapshot(&tx, "other")?,
                    BytesProcessing::to_hex(&data)
                );
            }
        }
    }
    Ok(())
}

fn restore_reads(home: &Path) -> Result<()> {
    type Raw<'a> = Row<'a, Vec<u8>, Vec<u8>>;
    fn item(row: Option<Raw<'_>>) -> Result<String> {
        if let Some(row) = row.filter(|r| r.exists()) {
            Ok(format!(
                "{}={}",
                hex(Some(&row.key)),
                hex(row.value_bytes()?)
            ))
        } else {
            Ok("_".into())
        }
    }
    fn rows<'a>(scan: impl Iterator<Item = Result<Raw<'a>>>) -> Result<String> {
        Ok(scan
            .map(|r| item(Some(r?)))
            .collect::<Result<Vec<_>>>()?
            .join(","))
    }
    for (i, line) in std::io::stdin().lines().enumerate() {
        let line = line?;
        let mut fields = line.split_whitespace();
        let data = BytesProcessing::from_hex(fields.next().unwrap())?.unwrap();
        let dir = home.join(i.to_string());
        let path = {
            let db = DBreezeEngine::open(&dir)?;
            let mut tx = db.get_transaction()?;
            tx.insert("t", 1, 1)?;
            tx.commit()?;
            db.scheme().get_physical_table_path("t")?.unwrap()
        };
        fs::write(&path, &data)?;
        {
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            let view = tx.read_replaced_table_net8("t")?;
            let mut hits = vec![];
            for key in fields {
                hits.push(item(Some(
                    view.select(BytesProcessing::from_hex(key)?.unwrap())?,
                ))?);
            }
            println!(
                "restore-read {i} {} {} {} {} {} {}",
                view.count(),
                hits.join(","),
                rows(view.select_forward())?,
                rows(view.select_backward())?,
                item(view.min()?)?,
                item(view.max()?)?
            );
        }
        assert_eq!(fs::read(path)?, data);
    }
    Ok(())
}

fn restore_branches(home: &Path) -> Result<()> {
    for width in [2, 8] {
        let key = |first: u8, last: u8| {
            let mut k = vec![0; width];
            k[0] = first;
            k[width - 1] = last;
            k
        };
        for edit in [
            "none", "read", "skip", "update", "partial", "twice", "rollback",
        ] {
            for branch in [10, 20] {
                let dir = home.join(format!("branches-{width}-{edit}-{branch}"));
                let db = DBreezeEngine::open(&dir)?;
                for (name, a) in [("t", 1u8), ("donor", 3u8)] {
                    for first in [10, 20] {
                        let mut tx = db.get_transaction()?;
                        tx.insert(name, key(first, a), a)?;
                        tx.insert(name, key(first, a + 1), a + 1)?;
                        tx.commit()?;
                    }
                }
                let path = db.scheme().get_physical_table_path("t")?.unwrap();
                {
                    let mut tx = db.get_transaction()?;
                    let k = key(10, 1);
                    match edit {
                        "read" => assert_eq!(tx.select::<_, u8>("t", k)?.value()?, Some(1)),
                        "skip" => {
                            tx.insert_or_skip("t", k, 9u8, true)?;
                        }
                        "update" | "rollback" => {
                            tx.insert("t", k, 9u8)?;
                        }
                        "partial" => {
                            tx.insert_part("t", k, [9u8], 0)?;
                        }
                        "twice" => {
                            tx.insert("t", k, 9u8)?;
                            tx.insert("t", key(20, 1), 9u8)?;
                        }
                        "none" => {}
                        _ => unreachable!(),
                    }
                    if edit == "rollback" {
                        tx.rollback_net8()?;
                    } else {
                        tx.commit()?;
                    }
                }
                {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["t", "donor"])?;
                    tx.restore_table_from_the_other_file_replay_net8(
                        Some("t"),
                        Some("donor"),
                        true,
                    )?;
                    tx.commit()?;
                }
                {
                    let mut tx = db.get_transaction()?;
                    tx.insert("t", key(branch, 5), 5u8)?;
                    tx.commit()?;
                }
                drop(db);
                let data = fs::read(path)?;
                let db = DBreezeEngine::open(&dir)?;
                let tx = db.get_transaction()?;
                let view = tx.read_replaced_table_net8("t")?;
                let mut found = vec![];
                for first in [10, 20] {
                    for last in 3..=5 {
                        if let Some(value) = view.select::<_, u8>(key(first, last))?.value()? {
                            found.push(format!("{first}.{last}={value}"));
                        }
                    }
                }
                let mut rows = vec![];
                for row in view.select_forward::<Vec<u8>, u8>() {
                    let row = row?;
                    rows.push(format!(
                        "{}.{}={}",
                        row.key[0],
                        row.key[width - 1],
                        row.value()?.unwrap()
                    ));
                }
                println!(
                    "restore-branches {width} {edit} {branch} {} {} {} {}",
                    view.count(),
                    found.join(","),
                    rows.join(","),
                    BytesProcessing::to_hex(&data)
                );
            }
        }
    }
    Ok(())
}

fn restore_cases(home: &Path, replay: bool) -> Result<()> {
    use std::io::ErrorKind;
    let replace =
        |tx: &mut Transaction<'_>, target: Option<&str>, source: Option<&str>, internal| {
            if replay {
                tx.restore_table_from_the_other_file_replay_net8(target, source, internal)
            } else {
                tx.restore_table_from_the_other_file_net8(target, source, internal)
            }
        };
    fn bit(value: bool) -> &'static str {
        if value { "True" } else { "False" }
    }
    fn status<T>(r: Result<T>) -> Result<&'static str> {
        match r {
            Ok(_) => Ok("ok"),
            Err(e) => {
                if let Some(field) = FieldError::from_io(&e) {
                    Ok(field.exception_name())
                } else if DBreezeException::from_io(&e).is_some() {
                    Ok("DBreezeException")
                } else if e.kind() == ErrorKind::Unsupported {
                    Ok("NotSupportedException")
                } else if e.kind() == ErrorKind::NotFound {
                    Ok("FileNotFoundException")
                } else if e.kind() == ErrorKind::Other
                    && e.to_string()
                        == "RestoreTableFromTheOtherTable currently not available in RISR mode"
                {
                    Ok("Exception")
                } else {
                    Err(e)
                }
            }
        }
    }
    fn snapshot(tx: &Transaction<'_>) -> Result<String> {
        let mut state = tx.count("t")?.to_string();
        for i in 1..=4 {
            match tx.select::<i32, i32>("t", i) {
                Ok(row) => state.push_str(
                    &row.value()?
                        .map_or_else(|| " _".to_owned(), |v| format!(" {v}")),
                ),
                Err(e)
                    if DBreezeException::from_io(&e).is_some_and(|db| {
                        db.code == dbreeze::exceptions::DBreezeErrorCode::StaleTableLinks
                    }) =>
                {
                    return Ok("DBreezeException".to_owned());
                }
                Err(e) => return Err(e),
            }
        }
        Ok(state)
    }
    fn read(db: &DBreezeEngine) -> Result<String> {
        snapshot(&db.get_transaction()?)
    }
    fn seed(db: &DBreezeEngine) -> Result<std::path::PathBuf> {
        let mut tx = db.get_transaction()?;
        tx.insert("donor", 2, 22)?;
        tx.insert("donor", 3, 33)?;
        tx.commit()?;
        Ok(db.scheme().get_physical_table_path("donor")?.unwrap())
    }
    fn append(db: &DBreezeEngine, label: &str) -> Result<()> {
        let mut t = db.get_transaction()?;
        t.insert("t", 4, 44)?;
        let result = status(t.commit())?;
        println!("write-restore {label} {result} {}", bit(db.is_operable()));
        Ok(())
    }
    for exists in 0..2 {
        for peer in 0..4 {
            for finish in 0..3 {
                let label = format!("{exists}{peer}{finish}");
                let path = home.join(format!("parallel{label}"));
                let (result, during) = {
                    let db = DBreezeEngine::open(&path)?;
                    {
                        let mut tx = db.get_transaction()?;
                        tx.synchronize_tables(&["t", "donor", "other"])?;
                        if exists == 1 {
                            tx.insert("t", 1, 11)?;
                        }
                        tx.insert("donor", 2, 22)?;
                        tx.insert("donor", 3, 33)?;
                        tx.insert("other", 7, 70)?;
                        tx.commit()?;
                    }
                    let mut other = db.get_transaction()?;
                    assert_eq!(other.select::<_, i32>("other", 7)?.value()?, Some(70));
                    if peer != 0 {
                        other.insert("other", 7, 71)?;
                    }
                    let result = std::thread::scope(|s| {
                        s.spawn(|| -> Result<()> {
                            let mut tx = db.get_transaction()?;
                            tx.synchronize_tables(&["t", "donor"])?;
                            replace(&mut tx, Some("t"), Some("donor"), true)?;
                            match finish {
                                0 => tx.commit()?,
                                1 => tx.rollback(),
                                _ => {}
                            }
                            Ok(())
                        })
                        .join()
                        .unwrap()
                    });
                    let during = other.select::<_, i32>("other", 7)?.value()?.unwrap();
                    match peer {
                        1 => other.commit()?,
                        2 => other.rollback(),
                        _ => {}
                    }
                    (status(result)?, during)
                };
                let reopened = DBreezeEngine::open(path)?;
                let tx = reopened.get_transaction()?;
                let after = tx.select::<_, i32>("other", 7)?.value()?.unwrap();
                println!(
                    "restore-parallel {label} {result} {during} {after} {}",
                    snapshot(&tx)?
                );
            }
        }
    }
    for medium in ["m", "d", "r"] {
        for variant in 0..9 {
            let path = home.join(format!("{medium}{variant}"));
            let db = match medium {
                "m" => DBreezeEngine::memory()?,
                "r" => DBreezeEngine::with_config(Configuration {
                    remote: Some(Remote(Arc::new(RemoteTablesHandler::new(path)?))),
                    folder: Some("restore".into()),
                    ..Configuration::default()
                })?,
                _ => DBreezeEngine::open(path)?,
            };
            let target = (variant != 0).then_some("t");
            if matches!(variant, 4 | 7 | 8) {
                let mut tx = db.get_transaction()?;
                tx.insert("t", 1, 11)?;
                tx.commit()?;
            }
            let missing = home.join("missing");
            let local = db.scheme().get_table_path_from_table_name("t")?;
            let source = match variant {
                0 | 1 | 5 => None,
                2 | 6 => Some(""),
                3 => missing.to_str(),
                4 => local.as_deref().and_then(Path::to_str),
                7 => Some("t"),
                _ => Some("absent"),
            };
            {
                let mut tx = db.get_transaction()?;
                tx.synchronize_tables(&["t", "absent"])?;
                let result = status(replace(&mut tx, target, source, variant >= 5))?;
                println!(
                    "restore-input {medium} {variant} {result} {} {} {}",
                    bit(db.scheme().if_user_table_exists("t")?),
                    bit(db.scheme().if_user_table_exists("absent")?),
                    bit(db.is_operable())
                );
            }
            if variant == 8 && medium == "d" {
                let t = db.get_transaction()?;
                println!(
                    "missing-donor {} {}",
                    t.count("t")?,
                    bit(t.select::<i32, i32>("t", 1)?.exists())
                );
            }
        }
    }
    for restart in 0..2 {
        for internal in 0..2 {
            for exists in 0..2 {
                for finish in 0..3 {
                    let label = format!("{restart}{internal}{exists}{finish}");
                    let dest = home.join(format!("dest{label}"));
                    let db = DBreezeEngine::open(&dest)?;
                    if exists == 1 {
                        let mut t = db.get_transaction()?;
                        t.insert("t", 1, 11)?;
                        t.commit()?;
                    }
                    let file = if internal == 0 {
                        let other = DBreezeEngine::open(home.join(format!("other{label}")))?;
                        seed(&other)?
                    } else {
                        seed(&db)?
                    };
                    let source = if internal == 1 {
                        Some("donor")
                    } else {
                        file.to_str()
                    };
                    {
                        let mut tx = db.get_transaction()?;
                        tx.synchronize_tables(&["t", "donor"])?;
                        let result = status(replace(&mut tx, Some("t"), source, internal == 1))?;
                        println!(
                            "main-restore {label} result {result} {} {} {}",
                            bit(file.exists()),
                            bit(db.scheme().if_user_table_exists("t")?),
                            bit(db.scheme().if_user_table_exists("donor")?)
                        );
                        println!("restore-view {label} local {}", snapshot(&tx)?);
                        println!("restore-check {label} {}", tx.count("t")?);
                        let point = status(tx.select::<i32, i32>("t", 2))?;
                        println!(
                            "restore-probe {label} {point} {}",
                            bit(tx
                                .select_with_read_visibility_scope::<i32, i32>("t", 2)?
                                .exists())
                        );
                        let ended = match finish {
                            0 => status(tx.commit())?,
                            1 => status(tx.rollback_net8())?,
                            _ => "drop",
                        };
                        println!("main-restore {label} end {ended} {}", bit(db.is_operable()));
                        println!("restore-ended {label} {}", snapshot(&tx)?);
                    }
                    println!("restore-view {label} next {}", read(&db)?);
                    if restart == 0 {
                        append(&db, &label)?;
                    }
                    drop(db);
                    if restart == 1 {
                        let second = DBreezeEngine::open(&dest)?;
                        append(&second, &label)?;
                    }
                    let reopened = DBreezeEngine::open(&dest)?;
                    println!(
                        "main-restore {label} reopen {} {}",
                        read(&reopened)?,
                        bit(file.exists())
                    );
                }
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("long-batches") {
        return long_batches();
    }
    if std::env::args().nth(1).as_deref() == Some("--runs") {
        return removal_runs();
    }
    if std::env::args().nth(1).as_deref() == Some("--siblings") {
        return sibling_slots();
    }
    if std::env::args().nth(1).as_deref() == Some("--sibling-edits") {
        return sibling_edits();
    }
    if std::env::args().nth(1).as_deref() == Some("--reservations") {
        return direct_reservations(Path::new(&std::env::args_os().nth(2).unwrap()));
    }
    if std::env::args().nth(1).as_deref() == Some("--prefixes") {
        return deep_prefixes(std::env::args().nth(2).unwrap().parse().unwrap());
    }
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "mutation-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("--clear") {
        clear_series("m", &DBreezeEngine::memory()?)?;
        clear_series("d", &DBreezeEngine::open(dir.join("disk"))?)?;
        clear_series(
            "r",
            &DBreezeEngine::with_config(Configuration {
                remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                    dir.join("remote"),
                )?))),
                folder: Some("mutatedb".into()),
                ..Configuration::default()
            })?,
        )?;
        return clear_series(
            "a",
            &DBreezeEngine::with_config(Configuration {
                folder: Some(dir.join("home")),
                alternative_locations: vec![("clear*".into(), Some(dir.join("alternative")))],
                ..Configuration::default()
            })?,
        );
    }
    if mode.as_deref() == Some("--slots") {
        return node_reservations(&dir);
    }
    if mode.as_deref() == Some("--restore-reads") {
        return restore_reads(&dir);
    }
    if mode.as_deref() == Some("--restore-branches") {
        return restore_branches(&dir);
    }
    if mode.as_deref() == Some("--restore-widths") {
        return restore_widths(&dir);
    }
    if mode.as_deref() == Some("--restore-live") {
        return restore_live(&dir);
    }
    if mode.as_deref() == Some("--restore-counts") {
        return restore_counts(&dir);
    }
    if mode.as_deref() == Some("--restore-replay") {
        restore_lifetimes(&dir.join("lifetimes"))?;
        restore_cases(&dir.join("restore"), true)?;
        return restore_paths(&dir);
    }
    restore_cases(&dir.join("restore"), false)?;
    if mode.as_deref() == Some("--restore") {
        return Ok(());
    }
    if let Some(folder) = std::env::args_os().nth(1) {
        root_links(Path::new(&folder))?;
        let mut file = folder.clone();
        file.push("-splits.txt");
        let splits: Vec<Vec<Vec<u8>>> = fs::read_to_string(file)?
            .lines()
            .map(|line| {
                line.split(' ')
                    .map(|key| {
                        (0..key.len())
                            .step_by(2)
                            .map(|i| u8::from_str_radix(&key[i..i + 2], 16).unwrap())
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let mut sibling = folder;
        sibling.push("-interior");
        interior_links(Some(Path::new(&sibling)), &[])?;
        interior_links(None, &splits)?;
    }
    series("m", DBreezeEngine::memory()?)?;
    series("d", DBreezeEngine::open(dir.join("disk"))?)?;
    series(
        "r",
        DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                dir.join("remote"),
            )?))),
            folder: Some("mutatedb".into()),
            ..Configuration::default()
        })?,
    )
}
