#[path = "support/scan_store.rs"]
mod scan_store;
use dbreeze::{Result, Scan, utils::BytesProcessing};
use std::fmt::Write;

fn decode(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|p| u8::from_str_radix(&s[p..p + 2], 16).unwrap())
        .collect()
}
fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    let e = scan_store::open(&path)?;
    let keys = [
        "00", "0000", "000000", "0001", "00FF", "00FFFF", "01", "0102", "010203", "01020301",
        "01020302", "7F00", "8000", "FF", "FF00", "FFFF", "FFFFFF",
    ]
    .map(decode);
    let bounds = [
        "", "00", "0000", "000001", "00FF", "01", "0102", "010203", "01020303", "02", "80", "FF",
        "FF01", "FFFF", "FFFFFFFF",
    ]
    .map(decode);
    {
        let mut t = e.get_transaction()?;
        t.synchronize_tables(&["keys", "owner", "empty"])?;
        t.insert("empty", 0, 0)?;
        t.remove_key("empty", 0)?;
        for (i, key) in keys.iter().enumerate() {
            t.insert("keys", key, i as i32)?;
            t.insert_table("owner", 1, 0)?.insert(key, i as i32)?;
        }
        t.commit()?;
    }
    scan_store::check_mixed(&e, &path, "keys", "owner")?;
    let t = e.get_transaction()?;
    let sub = t.select_table("owner", 1, 0)?;
    let mut log = String::new();
    let mut emit = |tag: String, q: Scan, table: Option<&str>| -> Result<()> {
        write!(log, "{tag} ").unwrap();
        let mut it = match table {
            Some(name) => t.scan::<Vec<u8>, i32>(name, q)?,
            None => sub.scan(q),
        };
        while let Some(r) = it.next() {
            let row = match r {
                Err(e)
                    if e.kind() == std::io::ErrorKind::InvalidInput
                        && e.to_string() == "empty start key" =>
                {
                    assert!(it.next().is_none());
                    log.push_str("!empty-start");
                    break;
                }
                other => other?,
            };
            let id = row.value()?.unwrap() as usize;
            assert_eq!(row.key, keys[id]);
            log.push(char::from(b'a' + id as u8));
        }
        log.push('\n');
        Ok(())
    };
    for (dir, q) in [("F", Scan::default()), ("B", Scan::default().backward())] {
        for a in &bounds {
            let prefix = format!("{dir}{}-", BytesProcessing::to_hex(a));
            emit(
                format!("{prefix}prefix"),
                q.clone().prefix(a)?,
                Some("keys"),
            )?;
            emit(format!("{prefix}child-prefix"), q.clone().prefix(a)?, None)?;
            emit(
                format!("{prefix}closest"),
                q.clone().closest_prefix(a)?,
                Some("keys"),
            )?;
            emit(
                format!("{prefix}child-closest"),
                q.clone().closest_prefix(a)?,
                None,
            )?;
            for include in [false, true] {
                let tag = format!("{prefix}{}", if include { "included" } else { "excluded" });
                let start = q.clone().start(a, include)?;
                emit(tag.clone(), start.clone(), Some("keys"))?;
                emit(format!("{tag}-child"), start, None)?;
            }
            for n in [0, 1, 3, usize::MAX] {
                let skip = q.clone().start(a, false)?.skip(n);
                emit(format!("{prefix}skip{n}"), skip.clone(), Some("keys"))?;
                emit(format!("{prefix}child-skip{n}"), skip, None)?;
            }
            for b in &bounds {
                for bits in 0..4 {
                    let tag = format!("{prefix}{}-{bits}", BytesProcessing::to_hex(b));
                    let range = q.clone().start(a, bits & 1 != 0)?.stop(b, bits & 2 != 0)?;
                    emit(tag.clone(), range.clone(), Some("keys"))?;
                    emit(
                        format!("{tag}-lead"),
                        range.clone().leading(2),
                        Some("keys"),
                    )?;
                    emit(format!("{tag}-child"), range.clone(), None)?;
                    emit(format!("{tag}-child-lead"), range.leading(2), None)?;
                }
            }
        }
    }
    for name in ["empty", "missing", "keys"] {
        let empty = b"".as_slice();
        emit(
            format!("{name}-s"),
            Scan::default().start(empty, true)?,
            Some(name),
        )?;
        emit(
            format!("{name}-f"),
            Scan::default().start(empty, false)?.skip(1),
            Some(name),
        )?;
        emit(
            format!("{name}-b"),
            Scan::default().backward().start(empty, false)?.skip(1),
            Some(name),
        )?;
        emit(
            format!("{name}-l"),
            Scan::default()
                .start(empty, true)?
                .stop([255u8], true)?
                .leading(2),
            Some(name),
        )?;
    }
    print!("{log}");
    Ok(())
}
