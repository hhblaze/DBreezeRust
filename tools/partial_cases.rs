use dbreeze::{DBreezeEngine, Result};

use dbreeze::{
    Configuration,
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
fn hex(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(
        || "-".into(),
        |data| format!("x{}", BytesProcessing::to_hex(data)),
    )
}

fn samples() -> Result<()> {
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "partial-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    series("m", DBreezeEngine::memory()?)?;
    series("d", DBreezeEngine::open(dir.join("disk"))?)?;
    series(
        "r",
        DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                dir.join("remote"),
            )?))),
            folder: Some("partialdb".into()),
            ..Configuration::default()
        })?,
    )
}

fn check_committed(medium: &str, db: &DBreezeEngine, child: bool, append: bool) -> Result<()> {
    let prefix = if child { "child" } else { "main" };
    let flag = u8::from(append);
    let name = format!("ctrl{prefix}{flag}");
    let mut before = [[0; 8]; 3];
    let mut after = [[0; 8]; 3];
    {
        let mut tx = db.get_transaction()?;
        for (i, p) in before.iter_mut().enumerate() {
            let i = i as i32;
            let data = &[0u8, 1, 2, 3][..];
            *p = if child {
                let mut t = tx.insert_table(&name, 0, 0)?;
                if i == 2 {
                    t.insert(i, vec![0u8; 24])?;
                }
                t.insert_or_skip(i, data, false)?
            } else {
                if i == 2 {
                    tx.insert(&name, i, vec![0u8; 24])?;
                }
                tx.insert(&name, i, data)?
            }
            .pointer;
        }
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        let part = &[83u8][..];
        let full = &[0u8, 83, 2, 3][..];
        if child {
            let mut t = tx.insert_table(&name, 0, 0)?;
            if append {
                t.technical_set_table_overwrite_is_not_allowed();
            }
            after[0] = t.insert_part(0, part, 1)?.pointer;
            after[1] = t.insert_or_skip(1, full, false)?.pointer;
            after[2] = t.insert_part(2, part, 9)?.pointer;
        } else {
            if append {
                tx.technical_set_table_overwrite_is_not_allowed(&name)?;
            }
            after[0] = tx.insert_part(&name, 0, part, 1)?.pointer;
            after[1] = tx.insert(&name, 1, full)?.pointer;
            after[2] = tx.insert_part(&name, 2, part, 9)?.pointer;
        }
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    for (i, (&ptr, &new)) in before.iter().zip(&after).enumerate() {
        let i = i as i32;
        let (row, prior) = if child {
            let t = tx.select_table(&name, 0, 0)?;
            (
                t.select_row::<_, Vec<u8>>(i)?,
                t.select_direct::<i32, Vec<u8>>(ptr)?,
            )
        } else {
            (
                tx.select::<_, Vec<u8>>(&name, i)?,
                tx.select_direct::<i32, Vec<u8>>(&name, ptr)?,
            )
        };
        assert_eq!(row.link_to_value(), Some(new));
        println!(
            "commit-{prefix} {medium} {flag} {i} {} {} {}",
            u8::from(ptr == new),
            hex(row.value_bytes()?),
            hex(prior.value_bytes()?)
        );
    }
    Ok(())
}
fn series(medium: &str, db: DBreezeEngine) -> Result<()> {
    for child in [false, true] {
        let prefix = if child { "child" } else { "main" };
        for append in [false, true] {
            check_committed(medium, &db, child, append)?;
            let flag = u8::from(append);
            let name = format!("{prefix}{flag}");
            {
                let mut seed = db.get_transaction()?;
                if child {
                    let mut t = seed.insert_table(&name, 0, 0)?;
                    t.insert(1, None::<i32>)?;
                    t.insert(2, Vec::<u8>::new())?;
                    t.insert(3, vec![0u8, 1, 2, 3, 4, 5, 6, 7])?;
                    t.insert(4, vec![0u8; 24])?;
                    t.insert(4, vec![8u8, 7, 6, 5])?;
                    if append {
                        t.technical_set_table_overwrite_is_not_allowed();
                    }
                } else {
                    seed.insert_null(&name, 1)?;
                    seed.insert(&name, 2, Vec::<u8>::new())?;
                    seed.insert(&name, 3, vec![0u8, 1, 2, 3, 4, 5, 6, 7])?;
                    seed.insert(&name, 4, vec![0u8; 24])?;
                    seed.insert(&name, 4, vec![8u8, 7, 6, 5])?;
                    if append {
                        seed.technical_set_table_overwrite_is_not_allowed(&name)?;
                    }
                }
                seed.commit()?;
            }
            let values: &[Option<&[u8]>] =
                &[Some(&[]), Some(&[83]), Some(&[97, 98, 99, 100, 101]), None];
            for key in 1..=5 {
                for &data in values {
                    for pos in [0, 2, 4, 8, 13, u32::MAX] {
                        for api in 0..3 {
                            let mut tx = db.get_transaction()?;
                            let (old, result, now) = if child {
                                let mut t = tx.insert_table(&name, 0, 0)?;
                                if append {
                                    t.technical_set_table_overwrite_is_not_allowed();
                                }
                                let old = t.select_row::<_, Vec<u8>>(key)?.link_to_value();
                                let r = match data {
                                    None => t.insert_part(key, None::<i32>, pos),
                                    Some(b) => t.insert_part(key, b, pos),
                                };
                                let now = if r.is_ok() {
                                    Some(t.select_row::<_, Vec<u8>>(key)?.value()?)
                                } else {
                                    None
                                };
                                if let Ok(ok) = &r {
                                    assert_eq!(
                                        t.select_row::<_, Vec<u8>>(key)?.link_to_value(),
                                        Some(ok.pointer)
                                    );
                                }
                                (old, r, now)
                            } else {
                                if append {
                                    tx.technical_set_table_overwrite_is_not_allowed(&name)?;
                                }
                                let old = tx.select::<_, Vec<u8>>(&name, key)?.link_to_value();
                                let r = match data {
                                    None => tx.insert_part(&name, key, None::<i32>, pos),
                                    Some(b) => tx.insert_part(&name, key, b, pos),
                                };
                                let now = if r.is_ok() {
                                    Some(tx.select::<_, Vec<u8>>(&name, key)?.value()?)
                                } else {
                                    None
                                };
                                if let Ok(ok) = &r {
                                    assert_eq!(
                                        tx.select::<_, Vec<u8>>(&name, key)?.link_to_value(),
                                        Some(ok.pointer)
                                    );
                                }
                                (old, r, now)
                            };
                            let out = match result {
                                Ok(ok) => {
                                    assert_ne!(ok.pointer, [0; 8]);
                                    format!(
                                        "{}:{}:{}",
                                        u8::from(api == 2 && ok.was_updated),
                                        u8::from(old == Some(ok.pointer)),
                                        hex(now.unwrap().as_deref())
                                    )
                                }
                                Err(e)
                                    if FieldError::from_io(&e)
                                        == Some(FieldError::ArgumentOutOfRange) =>
                                {
                                    "!range".into()
                                }
                                Err(e) => {
                                    if let Some(ex) = DBreezeException::from_io(&e) {
                                        format!("!{ex}")
                                    } else {
                                        return Err(e);
                                    }
                                }
                            };
                            println!(
                                "{prefix}{api} {medium} {flag} {key} {} {pos} {out}",
                                hex(data)
                            );
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args_os().len() == 1 {
        return samples();
    }
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap();
    let path = args.next().unwrap();
    assert!(matches!(
        mode.as_str(),
        "pair-create" | "pair-base" | "pair-edit" | "pair-verify"
    ));
    const N: usize = 131072;
    let edit = mode == "pair-edit";
    let changed = edit || mode == "pair-verify";
    let mut main = vec![7u8; N];
    let mut child = vec![55u8; N];
    let db = DBreezeEngine::open(path)?;
    if mode == "pair-create" {
        let mut seed = db.get_transaction()?;
        seed.synchronize_tables(&["t", "n"])?;
        seed.insert("t", 3, main.as_slice())?;
        seed.insert("t", 4, 123)?;
        {
            let mut sub = seed.insert_table("n", 5, 0)?;
            sub.insert(6, child.as_slice())?;
            sub.insert(7, 456)?;
        }
        seed.commit()?;
    }
    if changed {
        let mut tx = db.get_transaction()?;
        if edit {
            tx.synchronize_tables(&["t", "n"])?;
        }
        for (i, (pos, n)) in [
            (4090, 12),
            (4108, 9),
            (4080, 60),
            (4094, 4),
            (4103, 20),
            (65529, 8200),
            (70201, 4300),
            (0, 1),
            (N - 1, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let data = vec![90 + i as u8; n];
            main[pos..pos + n].copy_from_slice(&data);
            child[pos..pos + n].copy_from_slice(&data);
            if edit {
                tx.insert_part("t", 3, data.as_slice(), pos as u32)?;
                tx.insert_table("n", 5, 0)?
                    .insert_part(6, data.as_slice(), pos as u32)?;
            }
        }
        if edit {
            tx.commit()?;
        }
    }
    let reader = db.get_transaction()?;
    let sub = reader.select_table("n", 5, 0)?;
    assert_eq!(
        reader.select::<_, Vec<u8>>("t", 3)?.value_bytes()?,
        Some(main.as_slice())
    );
    assert_eq!(sub.select::<Vec<u8>>(6)?, Some(child));
    assert_eq!(reader.select::<_, i32>("t", 4)?.value()?, Some(123));
    assert_eq!(sub.select::<i32>(7)?, Some(456));
    println!("partial {N} {}", if changed { "edited" } else { "base" });
    Ok(())
}
