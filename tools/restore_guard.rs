//! Compare clean and modified writers before a donor transfer and after a rejected attempt.
use dbreeze::{DBreezeEngine, Result, utils::FieldError};

fn retry(phase: &str, path: &std::path::Path) -> Result<()> {
    use std::{fs, io::ErrorKind};
    let read = phase == "retry-read";
    let template = if read {
        None
    } else {
        let db = DBreezeEngine::open(path.join("template"))?;
        let mut writer = db.get_transaction()?;
        writer.insert("t", 88u8, 42i32)?;
        writer.commit()?;
        db.scheme().get_physical_table_path("t")?
    };
    let db = DBreezeEngine::open(path.join("db"))?;
    for i in 0..16 {
        let target = &*format!("a{i}");
        let donor = &*format!("b{i}");
        let other = &*format!("c{i}");
        let file = std::path::absolute(path.join(format!("source{i}")))?;
        let external = i & 1 != 0;
        let empty = i & 2 != 0;
        if read {
            let tx = db.get_transaction()?;
            let get = |table| {
                tx.select::<u8, i32>(table, 88)?
                    .value()
                    .map(|v| v.unwrap_or(-1))
            };
            println!("{i} {} {} {}", get(target)?, get(donor)?, get(other)?);
            continue;
        }
        {
            let mut seed = db.get_transaction()?;
            seed.synchronize_tables(&[target, donor, other])?;
            seed.insert(target, 88u8, 8i32)?;
            seed.insert(donor, 88u8, 42i32)?;
            seed.insert(other, 88u8, 70i32)?;
            seed.commit()?;
        }
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&[target, donor, other])?;
        tx.insert(other, 88u8, 71i32)?;
        if phase == "retry-clean" {
            tx.remove_key(target, 99u8)?;
            tx.insert_or_skip(donor, 88u8, 77i32, true)?;
        }
        if empty {
            fs::write(&file, [])?;
        }
        let filename = file.to_str().unwrap();
        let err = tx
            .restore_table_from_the_other_file_net8(Some(target), Some(filename), false)
            .expect_err("missing or empty source accepted");
        assert_eq!(err.kind(), ErrorKind::NotFound, "case {i}: {err}");
        assert_eq!(file.try_exists()?, empty);
        if empty {
            assert_eq!(fs::metadata(&file)?.len(), 0);
        }
        for (table, value) in [(target, 8), (donor, 42), (other, 71)] {
            assert_eq!(
                tx.select::<u8, i32>(table, 88)?.value()?,
                Some(value),
                "rejection changed {table}"
            );
        }
        if external {
            fs::copy(template.as_ref().unwrap(), &file)?;
        }
        let from = if external { filename } else { donor };
        tx.restore_table_from_the_other_file_net8(Some(target), Some(from), !external)?;
        assert_eq!(file.try_exists()?, !external && empty);
        assert_eq!(tx.select::<u8, i32>(target, 88)?.value()?, Some(42));
        if i & 8 != 0 {
            tx.insert(target, 88u8, 43i32)?;
            tx.insert(donor, 88u8, 77i32)?;
        }
        if i & 4 == 0 {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        println!("{i} ok");
    }
    Ok(())
}

fn blocks(phase: &str, path: &std::path::Path) -> Result<()> {
    use dbreeze::BlockAddress;
    let db = DBreezeEngine::open(path)?;
    let hex = |ptr: BlockAddress| ptr.iter().map(|b| format!("{b:02X}")).collect::<String>();
    for i in 0..16 {
        let target = &*format!("a{i}");
        let donor = &*format!("b{i}");
        let name = if i & 1 == 0 { target } else { donor };
        if phase == "block-read" {
            let tx = db.get_transaction()?;
            let a = tx.select::<i32, i32>(target, 1)?.value()?.unwrap();
            let b = tx.select::<i32, i32>(donor, 1)?.value()?.unwrap();
            let pointer = tx.select::<i32, BlockAddress>(name, 5)?.value()?.unwrap();
            let value = tx.select_data_block_with_fixed_address::<String>(name, pointer)?;
            println!("{i} {a} {b} {} {value}", hex(pointer));
            continue;
        }
        let pointer = {
            let mut seed = db.get_transaction()?;
            seed.synchronize_tables(&[target, donor])?;
            seed.insert(target, 1, 11)?;
            seed.insert(donor, 1, 22)?;
            let ptr = seed.insert_data_block_with_fixed_address(name, None, "before")?;
            seed.insert(name, 5, ptr)?;
            seed.commit()?;
            ptr
        };
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&[target, donor])?;
        if i & 2 != 0 {
            tx.technical_set_table_overwrite_is_not_allowed(name)?;
        }
        let next = if i & 8 == 0 {
            "changed-payload"
        } else {
            "before"
        };
        let returned = tx.insert_data_block_with_fixed_address(name, Some(pointer), next)?;
        assert_eq!(returned, pointer);
        assert!(!tx.remove_key(name, 99)?);
        assert_eq!(tx.remove_returning(name, 99)?, None);
        assert!(tx.change_key(name, 99, 98)?.is_none());
        assert!(tx.insert_or_skip(name, 5, 0, true)?.was_updated);
        let err = tx
            .restore_table_from_the_other_file_net8(Some(target), Some(donor), true)
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::InvalidOperation)
        );
        assert_eq!(
            tx.select_data_block_with_fixed_address::<String>(name, pointer)?,
            next
        );
        if i & 4 == 0 {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        println!("{i} busy {}", hex(pointer));
    }
    Ok(())
}

fn policy(phase: &str, path: &std::path::Path) -> Result<()> {
    let immediate = matches!(phase, "policy-clean" | "policy-clean-read");
    let template = if phase == "policy-write" {
        let seed = DBreezeEngine::open(path.join("template"))?;
        let mut writer = seed.get_transaction()?;
        writer.insert("t", 1, 22)?;
        writer.commit()?;
        seed.scheme().get_physical_table_path("t")?
    } else {
        None
    };
    let db = DBreezeEngine::open(path.join("db"))?;
    for i in 0..if immediate { 16 } else { 48 } {
        let external = i >= 32;
        let target = &*format!("a{i}");
        let donor = &*format!("b{i}");
        let mut tx = db.get_transaction()?;
        if matches!(phase, "policy-read" | "policy-clean-read") {
            let value = tx.select::<i32, i32>(target, 1)?.value()?.unwrap();
            let other = tx.select::<i32, i32>(donor, 1)?.value()?.unwrap_or(-1);
            println!("{i} {value} {other}");
            continue;
        }
        tx.synchronize_tables(&[target, donor])?;
        tx.insert(target, 1, 11)?;
        tx.insert(donor, 1, 22)?;
        tx.commit()?;
        if i & 1 != 0 {
            tx.technical_set_table_overwrite_is_not_allowed(target)?;
        }
        let file = std::path::absolute(path.join(format!("source{i}")))?;
        let source = if external {
            std::fs::copy(template.as_ref().unwrap(), &file)?;
            file.to_str().unwrap()
        } else {
            if i & 2 != 0 {
                tx.technical_set_table_overwrite_is_not_allowed(donor)?;
            }
            donor
        };
        if !immediate {
            let rollback_bit = if external { 2 } else { 16 };
            if i & rollback_bit == 0 {
                tx.commit()?;
            } else {
                tx.rollback();
            }
        }
        if i & 8 != 0 {
            tx.insert(target, 1, 33)?;
            tx.remove_key(target, 99)?;
        }
        let result = match tx.restore_table_from_the_other_file_net8(
            Some(target),
            Some(source),
            !external,
        ) {
            Ok(()) => "ok",
            Err(e) if matches!(FieldError::from_io(&e), Some(FieldError::InvalidOperation)) => {
                "busy"
            }
            Err(e) => return Err(e),
        };
        if external {
            assert_eq!(file.try_exists()?, result == "busy");
            if result == "busy" {
                assert_eq!(
                    std::fs::read(template.as_ref().unwrap())?,
                    std::fs::read(file)?
                );
            }
        }
        let row = tx.select::<i32, i32>(target, 1)?;
        let before = row.value()?.unwrap();
        let link = row.link_to_value().unwrap();
        let after = tx.insert(target, 1, 44)?.pointer;
        let original = tx
            .select_direct::<i32, i32>(target, link)?
            .value()?
            .unwrap();
        if i & 4 == 0 {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        println!(
            "{i} {result} {before} {} {original}",
            u8::from(link == after)
        );
    }
    Ok(())
}

// Use the very same rejected calls for the file checks and the immediate
// replacement checks. A refusal must preserve an earlier modification.
fn writer_action(tx: &mut dbreeze::Transaction<'_>, action: usize, oversized: &[u8]) -> Result<()> {
    match action {
        0 => assert!(!tx.remove_key("records", 99)?),
        1 => assert!(tx.remove_returning("records", 99)?.is_none()),
        2 => assert!(tx.change_key("records", 99, 98)?.is_none()),
        3 => assert!(tx.insert_or_skip("records", 1, 44, true)?.was_updated),
        4 => tx.technical_set_table_overwrite_is_not_allowed("records")?,
        5 => {}
        6 => assert!(tx.insert_part("records", 1, None::<i32>, 1).is_err()),
        7 => assert!(tx.insert_part("records", 1, 2, u32::MAX).is_err()),
        8 => assert!(tx.insert_part("records", oversized, 1, 0).is_err()),
        9 => assert!(tx.insert("records", oversized, 4).is_err()),
        10 => assert!(tx.remove_key("records", oversized).is_err()),
        11 => assert!(
            tx.change_key("records", &[128u8, 0, 0, 1][..], oversized)
                .is_err()
        ),
        action @ 12..=17 => {
            let mut bad = [0u8; 16];
            bad[7] = 64;
            if action >= 15 {
                bad[11] = 16;
                bad[15] = 16;
            }
            match action % 3 {
                0 => bad[0] = 1,
                1 => bad[7] = 1,
                _ => bad[15] = 1,
            }
            let result = if action < 15 {
                tx.update_data_block("records", bad, vec![3u8])
            } else {
                tx.insert_data_block_with_fixed_address("records", Some(bad), vec![3u8])
            };
            assert_eq!(
                FieldError::from_io(&result.unwrap_err()),
                Some(FieldError::Argument)
            );
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn after_rejection(phase: &str, path: &std::path::Path) -> Result<()> {
    let oversized = vec![0u8; 65536];
    for i in 0..48 {
        let db = DBreezeEngine::open(path.join(i.to_string()))?;
        if phase == "rejected-read" {
            let tx = db.get_transaction()?;
            let a = tx.select::<i32, i32>("records", 1)?.value()?.unwrap_or(-1);
            let b = tx.select::<i32, i32>("records", 3)?.value()?.unwrap_or(-1);
            let c = tx.select::<i32, i32>("other", 3)?.value()?.unwrap_or(-1);
            println!("{i} {a} {b} {c}");
            continue;
        }
        {
            let mut seed = db.get_transaction()?;
            seed.synchronize_tables(&["records", "other"])?;
            seed.insert("records", 1, 11)?;
            seed.insert("other", 3, 33)?;
            seed.commit()?;
        }
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["records", "other"])?;
        if (i / 12) % 2 == 1 {
            tx.insert("records", 1, 55)?;
        }
        writer_action(&mut tx, 6 + i % 12, &oversized)?;
        let result = match tx
            .restore_table_from_the_other_file("records", dbreeze::TableSource::Table("other"))
        {
            Ok(()) => "ok",
            Err(e) if matches!(FieldError::from_io(&e), Some(FieldError::InvalidOperation)) => {
                "busy"
            }
            Err(e) => return Err(e),
        };
        if i < 24 {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        println!("{i} {result}");
    }
    Ok(())
}

fn commit_files(phase: &str, path: &std::path::Path) -> Result<()> {
    use std::{
        fs,
        time::{Duration, SystemTime},
    };
    const WIDTH: usize = 18;
    let oversized = vec![0u8; 65536];
    for i in 0..6 * WIDTH {
        let home = path.join(i.to_string());
        if phase == "commit-read" {
            let db = DBreezeEngine::open(&home)?;
            let tx = db.get_transaction()?;
            let a = tx.select::<i32, i32>("records", 1)?.value()?.unwrap();
            let b = tx.select::<i32, i32>("other", 3)?.value()?.unwrap();
            println!("{i} {a} {b}");
            continue;
        }
        let file = {
            let db = DBreezeEngine::open(&home)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["records", "other"])?;
            tx.insert("records", 1, 11)?;
            tx.insert("other", 3, 33)?;
            tx.commit()?;
            db.scheme().get_physical_table_path("records")?.unwrap()
        };
        let files = [
            file.clone(),
            file.with_extension("rol"),
            file.with_extension("rhp"),
        ];
        let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(978_307_200);
        let mut original = Vec::new();
        for path in &files {
            fs::File::options()
                .write(true)
                .open(path)?
                .set_modified(stamp)?;
            original.push(fs::read(path)?);
        }
        {
            let db = DBreezeEngine::open(&home)?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["records", "other"])?;
            let group = i / WIDTH;
            if group % 3 == 2 {
                tx.insert("records", 1, 55)?;
            }
            writer_action(&mut tx, i % WIDTH, &oversized)?;
            if group % 3 != 0 {
                tx.insert("other", 3, 72)?;
            }
            if group < 3 {
                tx.commit()?;
            } else {
                tx.rollback();
            }
        }
        let mut changes = String::new();
        for (file, bytes) in files.iter().zip(original) {
            changes.push(if fs::read(file)? != bytes {
                'W'
            } else if fs::metadata(file)?.modified()? != stamp {
                'T'
            } else {
                '-'
            });
        }
        println!("{i} {changes}");
    }
    Ok(())
}

fn chain(phase: &str, path: &std::path::Path) -> Result<()> {
    let all = matches!(phase, "chain-clean" | "chain-clean-read");
    let db = DBreezeEngine::open(path)?;
    for i in 0..96 {
        if !all && i & 6 != 0 {
            continue;
        }
        let a = &*format!("a{i}");
        let b = &*format!("b{i}");
        let c = &*format!("c{i}");
        let (target, source) = match i / 16 {
            0 => (a, c),
            1 => (b, c),
            2 => (c, a),
            3 => (b, a),
            4 => (c, b),
            _ => (a, b),
        };
        let mut tx = db.get_transaction()?;
        let rows = |tx: &dbreeze::Transaction<'_>| -> Result<String> {
            let read = |name| {
                tx.select::<i32, i32>(name, 1)?
                    .value()
                    .map(|v| v.unwrap_or(-1))
            };
            Ok(format!("{} {} {}", read(a)?, read(b)?, read(c)?))
        };
        if matches!(phase, "chain-read" | "chain-clean-read") {
            println!("{i} {}", rows(&tx)?);
            continue;
        }
        tx.synchronize_tables(&[a, b, c])?;
        tx.insert(a, 1, 11)?;
        tx.insert(b, 1, 22)?;
        tx.insert(c, 1, 33)?;
        tx.commit()?;
        tx.restore_table_from_the_other_file(a, dbreeze::TableSource::Table(b))?;
        if i & 1 != 0 {
            assert_eq!(rows(&tx)?, "22 -1 33");
        }
        if i & 2 != 0 {
            assert!(!tx.remove_key(target, 99)?);
        }
        if i & 4 != 0 {
            assert!(!tx.remove_key(source, 99)?);
        }
        let result = match tx
            .restore_table_from_the_other_file(target, dbreeze::TableSource::Table(source))
        {
            Ok(()) => "ok",
            Err(e) if matches!(FieldError::from_io(&e), Some(FieldError::InvalidOperation)) => {
                "busy"
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "missing",
            Err(e) => return Err(e),
        };
        let before = rows(&tx)?;
        if i & 8 != 0 {
            tx.rollback()
        } else {
            tx.commit()?
        }
        println!("{i} {result} {before} {}", rows(&tx)?);
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let phase = args.next().unwrap();
    if matches!(
        phase.as_str(),
        "clean-create"
            | "clean-edit"
            | "clean-edit-commit"
            | "clean-edit-rollback"
            | "clean-base"
            | "clean-verify"
    ) {
        let db = DBreezeEngine::open(args.next().unwrap())?;
        if phase == "clean-create" {
            let mut first = db.get_transaction()?;
            first.insert("aClean", 1, 11)?;
            first.commit()?;
        }
        let mut tx = db.get_transaction()?;
        if matches!(
            phase.as_str(),
            "clean-create" | "clean-edit" | "clean-edit-commit" | "clean-edit-rollback"
        ) {
            if phase == "clean-create" {
                tx.insert("zDirty", 1, 33)?;
            } else {
                tx.synchronize_tables(&["aClean", "zDirty"])?;
                assert!(!tx.remove_key("aClean", 99)?);
                match phase.as_str() {
                    "clean-edit-commit" => tx.commit()?,
                    "clean-edit-rollback" => tx.rollback(),
                    _ => {}
                }
                tx.insert("zDirty", 1, 77)?;
            }
            tx.commit()?;
        }
        let first = tx.select::<i32, i32>("aClean", 1)?.value()?.unwrap();
        let second = tx.select::<i32, i32>("zDirty", 1)?.value()?.unwrap();
        println!("clean {first} {second}");
        return Ok(());
    }
    if matches!(
        phase.as_str(),
        "chain-write" | "chain-read" | "chain-clean" | "chain-clean-read"
    ) {
        return chain(&phase, std::path::Path::new(&args.next().unwrap()));
    }
    if matches!(phase.as_str(), "rejected-write" | "rejected-read") {
        return after_rejection(&phase, std::path::Path::new(&args.next().unwrap()));
    }
    if matches!(phase.as_str(), "commit-write" | "commit-read") {
        return commit_files(&phase, std::path::Path::new(&args.next().unwrap()));
    }
    if matches!(
        phase.as_str(),
        "policy-write" | "policy-read" | "policy-clean" | "policy-clean-read"
    ) {
        return policy(&phase, std::path::Path::new(&args.next().unwrap()));
    }
    if matches!(phase.as_str(), "block-write" | "block-read") {
        return blocks(&phase, std::path::Path::new(&args.next().unwrap()));
    }
    if matches!(phase.as_str(), "retry-write" | "retry-clean" | "retry-read") {
        return retry(&phase, std::path::Path::new(&args.next().unwrap()));
    }
    assert!(matches!(phase.as_str(), "read" | "write"));
    let db = DBreezeEngine::open(args.next().unwrap())?;
    for i in 0..160 {
        let target = &*format!("a{i}");
        let donor = &*format!("b{i}");
        let name = if i & 1 == 0 { target } else { donor };
        if phase == "read" {
            let source = db.scheme().if_user_table_exists(donor)?;
            let reader = db.get_transaction()?;
            let get = |table| reader.select::<u8, i32>(table, 88)?.value();
            let value = get(target)?.unwrap_or(-1);
            let original = get(donor)?.unwrap_or(-1);
            println!("{i} {value} {original} {}", u8::from(source));
            continue;
        }
        {
            let mut seed = db.get_transaction()?;
            seed.synchronize_tables(&[target, donor])?;
            seed.insert(target, 88u8, 8i32)?;
            seed.insert(donor, 88u8, 42i32)?;
            if i & 2 != 0 {
                seed.text_insert_net8(Some(name), Some(&[1]), Some(""), Some("red"), false, 3)?;
            }
            if i / 8 == 13 {
                seed.insert_table(name, 66u8, 0)?.insert(1i32, 2i32)?;
            }
            seed.commit()?;
        }
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&[target, donor])?;
        match i / 8 {
            0 => {}
            1 => assert!(!tx.remove_key(name, 99u8)?),
            2 => {
                tx.insert(name, 88u8, 55i32)?;
                assert!(!tx.remove_key(name, 99u8)?);
            }
            3 => tx.text_insert_net8(Some(name), Some(&[1]), Some(""), Some("red"), false, 3)?,
            4 => tx.text_remove_all_net8(Some(name), Some(&[3]), false)?,
            5 => tx.text_remove_net8(Some(name), Some(&[1]), Some(""), false, 3)?,
            6 => assert!(tx.remove_returning(name, 99u8)?.is_none()),
            7 => assert!(tx.change_key(name, 99u8, 98u8)?.is_none()),
            8 => {
                tx.insert_or_skip(name, 88u8, 55i32, true)?;
            }
            9 => {
                tx.insert(name, 88u8, if i & 1 == 0 { 8i32 } else { 42i32 })?;
            }
            10 => {
                tx.insert(name, 99u8, 55i32)?;
                tx.remove_key(name, 99u8)?;
            }
            11 => {
                tx.insert_part(name, 88u8, vec![55u8], 3)?;
                tx.change_key(name, 99u8, 98u8)?;
            }
            12 => {
                tx.insert_random_key_sorter(name, 88u8, 55i32)?;
                tx.remove_key(name, 99u8)?;
            }
            13 => {
                drop(tx.insert_table(name, 66u8, 0)?);
            }
            14 => {
                tx.insert_table(name, 66u8, 0)?.insert(1i32, 2i32)?;
                tx.remove_key(name, 99u8)?;
            }
            15 => {
                tx.remove_key(name, 99u8)?;
                tx.change_key(name, 96u8, 98u8)?;
                tx.insert_or_skip(name, 88u8, 55i32, true)?;
            }
            16 => {
                tx.insert(name, 88u8, 55i32)?;
                tx.insert_or_skip(name, 88u8, 66i32, true)?;
            }
            17 => {
                tx.change_key(name, 88u8, 88u8)?;
            }
            18 => {
                tx.remove_all_keys(name)?;
                tx.insert(name, 88u8, 55i32)?;
                tx.change_key(name, 99u8, 98u8)?;
            }
            19 => {
                tx.remove_all_keys_with_recreation(name)?;
                tx.insert(name, 88u8, 55i32)?;
            }
            _ => unreachable!(),
        }
        let result =
            match tx.restore_table_from_the_other_file_net8(Some(target), Some(donor), true) {
                Ok(()) => "ok",
                Err(e) if matches!(FieldError::from_io(&e), Some(FieldError::InvalidOperation)) => {
                    "busy"
                }
                Err(e) => return Err(e),
            };
        if result == "ok" {
            assert_eq!(
                tx.select::<u8, i32>(target, 88)?.value()?,
                Some(42),
                "stale root for case {i}"
            );
        }
        if i & 4 == 0 {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        println!("{i} {result}");
    }
    Ok(())
}
