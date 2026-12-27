use dbreeze::{
    Configuration, Result,
    remote::{Remote, RemoteTablesHandler},
    storage::{Net8StorageLayer as Layer, Net8StorageOffset::Bytes, StorageBuffer, TrieSettings},
    utils::FieldError,
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn read(value: Result<Vec<u8>>) -> String {
    use std::fmt::Write;
    match value {
        Ok(v) => {
            let mut out = String::with_capacity(v.len() * 2 + 1);
            out.push('x');
            for b in v {
                write!(out, "{b:02X}").unwrap()
            }
            out
        }
        Err(e) => {
            if let Some(field) = FieldError::from_io(&e) {
                field.exception_name().into()
            } else if e.to_string().starts_with("FSR.WriteByOffset:")
                || e.to_string().starts_with("RISR.WriteByOffset:")
            {
                "Exception".into()
            } else {
                panic!("{e:?}")
            }
        }
    }
}
fn act(value: Result<()>) -> String {
    read(value.map(|_| vec![]))
}

fn main() -> Result<()> {
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "direct-storage-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    let path = dir.join("invalid");
    println!(
        "settings default {}",
        TrieSettings::default().pointer_length
    );
    let open = |settings, cfg| act(Layer::new(&path, settings, cfg).map(Layer::table_dispose));
    for pointer_length in [0, 9, 65535] {
        println!(
            "settings {pointer_length} {}",
            open(
                Some(TrieSettings { pointer_length }),
                Some(Configuration::default())
            )
        );
    }
    println!(
        "settings null {} {}",
        open(None, Some(Configuration::default())),
        open(Some(TrieSettings::default()), None)
    );
    let mut number = 0;
    for name in [
        "d1",
        "0",
        "007",
        " 12",
        "12 .bin",
        "+003",
        "-0",
        "-000",
        "-3",
        "1.2",
        "1.2.3",
        "1.data.bin",
        ".7",
        "+",
        "1e5",
        "1,0",
        "_DBreezeSchema",
        "_DBreezeSchema.bin",
        "_DBreezeTranJrnl",
        "_DBreezeTextIndexer",
        "_DBreezeResources",
        "_DBreezeResources.db",
        "_dbreezeschema",
        "18446744073709551615",
        "18446744073709551616",
        "999999999999999999999999a",
        "  -1 .db",
        "٠١٢٣",
        "１２３",
        "тест",
        "a.bin",
        "01 2",
        "123 +.db",
    ] {
        for disk in [false, true] {
            let folder = dir.join(format!("f{number}"));
            fs::create_dir(&folder)?;
            let file = folder.join(name);
            let config = Configuration {
                folder: disk.then_some(folder),
                ..Configuration::default()
            };
            let result = act(
                Layer::new(&file, Some(TrieSettings::default()), Some(config))
                    .map(Layer::table_dispose),
            );
            println!("names {number} {result} {}", u8::from(file.exists()));
            number += 1;
        }
    }
    for medium in ["m", "d", "r"] {
        for width in 1..=8 {
            exercise(&dir, medium, width)?;
            lifetimes(&dir, medium, width)?
        }
    }
    Ok(())
}

fn outcome<T>(r: Result<T>, success: impl FnOnce(T) -> String) -> String {
    use std::io::ErrorKind;
    match r {
        Ok(v) => success(v),
        Err(e) if dbreeze::exceptions::DBreezeException::from_io(&e).is_some() => {
            "DBreezeException".into()
        }
        Err(e) if e.kind() == ErrorKind::NotFound => "FileNotFoundException".into(),
        Err(e) if e.kind() == ErrorKind::Unsupported => "NotSupportedException".into(),
        Err(e)
            if e.kind() == ErrorKind::Other
                && e.to_string()
                    == "RestoreTableFromTheOtherTable currently not available in RISR mode" =>
        {
            "Exception".into()
        }
        Err(e) => FieldError::from_io(&e)
            .unwrap_or_else(|| panic!("{e:?}"))
            .exception_name()
            .into(),
    }
}
fn lifetimes(dir: &Path, medium: &str, width: u16) -> Result<()> {
    use dbreeze::storage::Storage;
    let id = format!("{medium}{width}");
    let folder = dir.join(format!("life-{id}"));
    fs::create_dir(&folder)?;
    let remote = medium == "r";
    let path = if remote {
        "db/10000001".into()
    } else {
        folder.join("10000001")
    };
    let mut cfg = Configuration {
        remote: if remote {
            Some(Remote(Arc::new(RemoteTablesHandler::new(&folder)?)))
        } else {
            None
        },
        folder: (medium == "d").then(|| folder.clone()),
        notify_ahead_when_write_table_possible_deadlock: false,
        ..Configuration::default()
    };
    cfg.set_database_folder(&folder);
    let settings = TrieSettings {
        pointer_length: width,
    };
    let open = |file: Option<&Path>, mode: Option<i32>| {
        outcome(
            Layer::new_net8(file, Some(settings), Some(cfg.clone()), mode),
            |t| {
                format!(
                    "{}/{}",
                    u8::from(t.table_file_name_net8() == file),
                    t.length()
                )
            },
        )
    };
    for file in [
        None,
        Some(""),
        Some("invalid"),
        Some("1.2.3"),
        Some("-1"),
        Some("bad.file"),
    ] {
        let input = file.map(|name| {
            if name.is_empty() {
                Path::new("").to_owned()
            } else if remote {
                Path::new("db").join(name)
            } else {
                folder.join(name)
            }
        });
        println!(
            "constructor {id} {} {}",
            file.unwrap_or("-"),
            open(input.as_deref(), None)
        );
    }
    for invalid in [-1, 3, 255, 65536] {
        println!(
            "constructor {id} {invalid} {}",
            open(Some(&path), Some(invalid))
        );
    }
    let mut s = Layer::new(&path, Some(settings), Some(cfg.clone()))?;
    let mut stamp = s.storage_fix_time();
    let mut props = |s: &Layer| {
        let now = Storage::storage_fix_time(s);
        assert!(now.0 > 0);
        assert_eq!(s.storage_fix_time(), now);
        let same = u8::from(stamp == now);
        stamp = now;
        format!(
            "{same} {} {} {} {} {} {}",
            Storage::length(s),
            u8::from(Storage::table_file_name(s) == path),
            u8::from(std::ptr::eq(
                Storage::dbreeze_configuration(s),
                s.dbreeze_configuration()
            )),
            u8::from(std::ptr::eq(Storage::trie_settings(s), s.trie_settings())),
            u8::from(
                s.dbreeze_configuration()
                    .notify_ahead_when_write_table_possible_deadlock
            ),
            u8::from(s.dbreeze_configuration().database_folder() == folder)
        )
    };
    macro_rules! show {
        ($name:literal) => {
            println!("life {id} {} {}", $name, props(&s))
        };
    }
    show!("open");
    s.dbreeze_configuration_mut()
        .notify_ahead_when_write_table_possible_deadlock = true;
    s.dbreeze_configuration_mut()
        .set_database_folder(folder.with_extension("second"));
    show!("mutated");
    s.table_write_to_the_end(Some(&[4, 3, 2, 1]))?;
    show!("append");
    s.commit()?;
    show!("commit");
    s.table_write_by_offset(65, Some(&[44]))?;
    s.transactional_commit()?;
    show!("prepare");
    s.transactional_rollback()?;
    show!("rollback");
    s.recreate_files()?;
    show!("recreate");
    s.table_write_to_the_end(Some(&[1, 2, 3]))?;
    s.commit()?;
    let mut restore = |phase: &str, source: Option<&Path>, direct: bool| -> Result<()> {
        let r = if direct {
            s.restore_table_from_the_other_table(source.unwrap())
        } else {
            s.restore_table_from_the_other_table_net8(source)
        };
        let result = outcome(r, |()| "ok".into());
        println!(
            "restore {id} {phase} {result} {} {} {}",
            props(&s),
            read(s.table_read(true, 64, 6)),
            u8::from(source.is_some_and(Path::is_file))
        );
        Ok(())
    };
    restore("null", None, false)?;
    restore("empty", Some(Path::new("")), true)?;
    restore("self", Some(&path), false)?;
    restore("missing", Some(&folder.join("10000002")), true)?;
    let other = folder.join("10000003");
    if medium == "d" {
        let mut donor = Layer::new(&other, Some(settings), Some(cfg.clone()))?;
        donor.table_write_to_the_end(Some(&[7, 6, 5, 4]))?;
        donor.commit()?;
        donor.table_dispose();
    }
    restore("donor", Some(&other), false)?;
    if medium == "d" {
        let mut bytes = vec![0; 64];
        bytes.extend([8, 9]);
        fs::write(&other, bytes)?;
        restore("data", Some(&other), true)?;
    }
    s.table_write_by_offset(64, Some(&[42]))?;
    s.transactional_commit()?;
    show!("pending");
    s.table_dispose_net8();
    show!("close");
    s.table_dispose_net8();
    show!("closed");
    for cache in [false, true] {
        for p in [-1, 0, 1, 63, 64, 65, 66, 67, 68, 100, i64::MAX] {
            for n in [-1, 0, 1, 8] {
                let data = read(s.table_read(cache, p, n));
                println!("closed {id} ok {} {p} {n} {data}", u8::from(cache));
            }
        }
    }
    let next = Layer::new(&path, Some(settings), Some(cfg))?;
    println!(
        "life {id} reopen {} {} {}",
        next.length(),
        read(next.table_read(true, 64, 6)),
        u8::from(stamp == next.storage_fix_time())
    );
    Ok(())
}
fn exercise(dir: &Path, medium: &str, width: u16) -> Result<()> {
    let id = format!("{medium}{width}");
    let folder = dir.join(&id);
    fs::create_dir(&folder)?;
    let remote = if medium == "r" {
        Some(Remote(Arc::new(RemoteTablesHandler::new(&folder)?)))
    } else {
        None
    };
    let path = if remote.is_some() {
        "db/10000001".into()
    } else {
        folder.join("10000001")
    };
    let cfg = Configuration {
        remote,
        folder: (medium == "d").then_some(folder),
        ..Configuration::default()
    };
    let settings = TrieSettings {
        pointer_length: width,
    };
    let mut s = Layer::new(&path, Some(settings), Some(cfg.clone()))?;
    assert_eq!(s.table_file_name(), path);
    assert_eq!(s.dbreeze_configuration().folder, cfg.folder);
    assert_eq!(s.trie_settings(), &settings);
    let stamp = s.storage_fix_time();
    assert_ne!(stamp.0, 0);
    s.trie_settings_mut().pointer_length = 0;
    let ptr = read(s.table_write_to_the_end(Some(&[])));
    println!(
        "settings {id} {} {} {ptr}",
        s.length(),
        s.trie_settings().pointer_length
    );
    s.trie_settings_mut().pointer_length = width;
    macro_rules! view {
        ($group:expr,$phase:expr) => {
            view!($group, $phase, 64, 5)
        };
        ($group:expr,$phase:expr,$p:expr) => {
            view!($group, $phase, $p, 5)
        };
        ($group:expr,$phase:expr,$p:expr,$n:expr) => {
            println!(
                "{} {id} {} {} {} {}",
                $group,
                $phase,
                s.length(),
                read(s.table_read(false, $p, $n)),
                read(s.table_read(true, $p, $n))
            )
        };
    }

    let mut x = [1, 2, 3, 4, 5];
    let pointer = s.table_write_to_the_end(Some(&x))?;
    x[0] = 6;
    assert_eq!(x[0], 6);
    let y = StorageBuffer::new(vec![7, 8, 9]);
    s.table_write_shared(65, &y)?;
    y.overwrite(1, &[0xAA])?;
    view!("alias", "tail");
    s.commit()?;
    view!("alias", "committed");
    s.table_write_shared(&pointer[..], &y)?;
    s.table_write_by_offset(65, Some(&[0xBB]))?;
    y.overwrite(0, &[0xCC, 0xDD, 0xEE])?;
    view!("alias", "pending");
    s.transactional_commit()?;
    y.overwrite(0, &[0])?;
    view!("alias", "prepared");
    s.transactional_commit_is_finished()?;
    view!("alias", "finished");

    for cache in [false, true] {
        let flag = u8::from(cache);
        for p in [
            i64::MIN,
            -1,
            0,
            1,
            62,
            63,
            64,
            65,
            68,
            69,
            70,
            i32::MAX as i64,
            i64::MAX,
        ] {
            for n in [i32::MIN, -1, 0, 1, 2, 5, 11, 71, i32::MAX] {
                let bytes = s.table_read(cache, p, n);
                if let Ok(expected) = &bytes {
                    let mut buffer = [0xDE; 80];
                    let count = s.table_read_into(cache, p, &mut buffer[..(n as usize).min(80)])?;
                    assert_eq!(&buffer[..count], expected);
                    assert!(buffer[count..].iter().all(|&b| b == 0xDE));
                }
                println!("reads {id} {flag} {p} {n} {}", read(bytes));
            }
        }
        for len in 0..=24 {
            for k in [0, 1, 63, 64, 68, 128, 255] {
                let mut addr = vec![0; len];
                if len > 0 {
                    addr[0] = 1;
                    addr[len - 1] = k;
                }
                println!(
                    "pointers {id} {flag} {len} {k} {}",
                    read(s.table_read(cache, &addr[..], 6))
                );
            }
        }
        println!(
            "pointers {id} {flag} null {}",
            read(s.table_read(cache, Bytes(None), 1))
        );
    }
    println!("input {id} append {}", read(s.table_write_to_the_end(None)));
    for p in [-1, 0, 65, 68, 69, 70, i32::MAX as i64, i64::MAX] {
        for data in [None, Some(&[][..]), Some(&[1]), Some(&[1, 2])] {
            println!(
                "input {id} {p} {} {}",
                data.map_or(-1, |b| b.len() as i32),
                act(s.table_write_by_offset(p, data))
            );
        }
    }
    for addr in [
        None,
        Some(&[][..]),
        Some(&[0]),
        Some(&[1, 0, 0, 0, 0, 0, 0, 0, 63]),
        Some(&[255; 8]),
    ] {
        println!(
            "input {id} ptr {}",
            act(s.table_write_by_offset(Bytes(addr), Some(&[99])))
        );
    }
    view!("input", "after");
    s.rollback()?;
    view!("input", "before");

    s.table_write_to_the_end(Some(&[77, 78, 79]))?;
    s.table_write_by_offset(&pointer[..], Some(&[88]))?;
    s.transactional_commit()?;
    view!("phases", "prepare");
    s.rollback()?;
    view!("phases", "eof", 69);
    view!("phases", "beyond", 70);
    s.transactional_rollback()?;
    view!("phases", "reset", 70);
    s.table_write_by_offset(64, Some(&[1]))?;
    s.transactional_commit()?;
    s.table_write_by_offset(64, Some(&[2]))?;
    s.transactional_commit_is_finished()?;
    view!("phases", "late");
    s.rollback()?;
    view!("phases", "discard");
    s.transactional_commit_is_finished()?;
    view!("phases", "empty", 69);
    s.commit()?;

    let edit = StorageBuffer::new(vec![0]);
    s.table_write_shared(64, &edit)?;
    for i in 1..=502 {
        if i > 1 {
            s.table_write_by_offset(1, Some(&[i as u8]))?
        }
        edit.overwrite(0, &[i as u8])?;
        if i >= 499 {
            view!("flush", i)
        }
    }
    s.rollback()?;
    view!("flush", "rollback");
    for i in 0..1100_i64 {
        let p = (i * 313) % 63;
        let data = StorageBuffer::new((0..=i % 9).map(|j| (i + 17 * j) as u8).collect::<Vec<_>>());
        if i % 2 == 0 {
            s.table_write_shared(p, &data)?
        } else {
            s.table_write_shared(&[p as u8], &data)?
        }
        data.overwrite((i % 9) as usize, &[((i + 17 * (i % 9)) as u8) ^ 85])?;
        if i % 5 == 0 {
            view!("overlay", i, (p - 1).max(0), 12)
        }
    }
    s.transactional_commit()?;
    view!("overlay", "staged", 0, 72);
    s.transactional_rollback()?;
    view!("overlay", "undone", 0, 72);
    assert_eq!(s.storage_fix_time(), stamp);
    s.recreate_files()?;
    view!("reset", "clean", 0, 72);
    if width == 1 {
        s.table_write_to_the_end(Some(&[0; 191]))?;
        println!(
            "limit {id} {} {}",
            read(s.table_write_to_the_end(Some(&[42]))),
            read(s.table_write_to_the_end(Some(&[])))
        );
        view!("limit", "end", 255);
    }
    s.recreate_files()?;
    s.table_write_to_the_end(Some(&[1, 2, 3]))?;
    s.commit()?;
    s.table_write_by_offset(65, Some(&[9]))?;
    s.transactional_commit()?;
    s.table_dispose();
    let reopened = Layer::new(&path, Some(settings), Some(cfg))?;
    println!(
        "reset {id} reopen {} {}",
        reopened.length(),
        read(reopened.table_read(false, 64, 3))
    );
    reopened.table_dispose();
    Ok(())
}
