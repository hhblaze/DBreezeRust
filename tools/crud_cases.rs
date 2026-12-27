use dbreeze::{
    Configuration, Result, Scan,
    exceptions::DBreezeException,
    liana_trie::{LTrie, LTrieRow},
    storage::{Storage, StorageLayer, TrieSettings},
    utils::{BytesProcessing, FieldError},
};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
fn hex(value: Option<&[u8]>) -> String {
    match value {
        None => "-".into(),
        Some(v) if v.len() > 32 => format!("#{}", v.len()),
        Some(v) => format!("x{}", BytesProcessing::to_hex(v)),
    }
}
fn size(p: &[u8]) -> String {
    format!("{}.{}", p.len(), u8::from(p.iter().any(|b| *b != 0)))
}
fn seed(tree: &mut LTrie) -> Result<()> {
    tree.add(&[], Some(&[10]), false)?;
    tree.add(&[1], Some(&[20, 21, 22]), false)?;
    tree.add(&[1, 2], Some(&[30, 31]), false)?;
    tree.add(&[2], None, false)?;
    tree.add(&[3], Some(&[]), false)?;
    tree.commit()
}
fn rows(tree: &LTrie, cache: bool) -> Result<String> {
    let mut scan = Scan::default();
    if cache {
        scan = scan.committed()
    }
    let mut fields = Vec::new();
    for row in tree.iterate(scan) {
        let row = row?;
        fields.push(format!(
            "{}={}",
            hex(row.key_bytes()),
            hex(row.get_full_value(cache)?.as_deref())
        ));
    }
    Ok(fields.join(","))
}
fn state(mut r: LTrieRow<'_>, cache: bool) -> Result<String> {
    let initial = format!(
        "{}/{}/{}/{}/{}/{}",
        hex(r.key_bytes()),
        u8::from(r.exists()),
        u8::from(r.value_is_read_out),
        hex(r.value.as_deref()),
        r.value_start_pointer.signum(),
        r.value_full_length
    );
    let value = r.read_full_value(cache)?;
    Ok(format!(
        "{initial}/{}/{}/{}",
        hex(value.as_deref()),
        r.value_start_pointer.signum(),
        r.value_full_length
    ))
}
fn apply(
    tree: &mut LTrie,
    op: &str,
    key: Option<&[u8]>,
    bytes: Option<&[u8]>,
    start: u32,
    flag: bool,
) -> Result<String> {
    Ok(match op {
        "add0" | "add1" | "add2" | "add3" => {
            let (p, updated) = tree.add_net8(key, bytes, flag)?;
            if op == "add0" || op == "add1" {
                size(&p)
            } else {
                format!("{}.{}", size(&p), u8::from(updated))
            }
        }
        "part0" | "part1" | "part2" => {
            let (p, offset, updated) = tree.add_partially_net8(key, bytes, start)?;
            let info = format!("{}.{}", size(&p), u8::from(offset > 0));
            if op == "part2" {
                format!("{info}.{}", u8::from(updated))
            } else {
                info
            }
        }
        "remove0" | "remove1" => {
            let (removed, value) = tree.remove_net8(key, flag)?;
            if op == "remove0" {
                "ok".into()
            } else {
                format!("{}.{}", u8::from(removed), hex(value.as_deref()))
            }
        }
        "rename0" | "rename1" => {
            let p = tree.change_key_net8(key, bytes)?;
            if op == "rename0" {
                "ok".into()
            } else {
                format!(
                    "{}.{}",
                    p.map_or_else(|| "-".into(), |v| size(&v)),
                    u8::from(p.is_some())
                )
            }
        }
        "clear" => {
            tree.remove_all(flag)?;
            "ok".into()
        }
        _ => unreachable!(),
    })
}

fn tiny(tree: &LTrie, tag: &str, phase: &str, cache: bool) -> Result<()> {
    let mut desc = Vec::new();
    for lazy in [false, true] {
        let mut scan = Scan::default();
        if cache {
            scan = scan.committed()
        }
        if !lazy {
            scan = scan.eager()
        }
        desc.push(hex(tree.get_key_net8(Some(&[]), cache, lazy)?.key_bytes()));
        desc.push(hex(tree.iterate(scan.clone()).next().unwrap()?.key_bytes()));
        desc.push(hex(tree
            .iterate(scan.backward())
            .last()
            .unwrap()?
            .key_bytes()));
    }
    println!("tiny {tag} {phase} {}", desc.join(" "));
    Ok(())
}

fn blocks(mut tree: LTrie, id: &str, width: u16) -> Result<()> {
    fn value(tree: &LTrie, addr: Option<&[u8]>, cache: bool) -> Result<String> {
        match tree.select_data_block_net8(addr, cache) {
            Ok(bytes) => Ok(hex(bytes.as_deref())),
            Err(e)
                if FieldError::from_io(&e)
                    .is_some_and(|f| f.exception_name() == "ArgumentOutOfRangeException") =>
            {
                Ok("!range".into())
            }
            Err(e) if FieldError::from_io(&e) == Some(FieldError::Argument) => {
                Ok("!argument".into())
            }
            Err(e) => Err(e),
        }
    }
    let read = |tree: &LTrie, tag: &str, addr: Option<&[u8]>| -> Result<()> {
        println!(
            "select-block {id} {tag} {} {} {}",
            hex(addr),
            value(tree, addr, false)?,
            value(tree, addr, true)?
        );
        Ok(())
    };
    let change = |mut p: [u8; 16], k: usize, b: u8| {
        p[k] = b;
        p.to_vec()
    };
    let original = tree.insert_data_block_net8(None, Some(&[1, 2, 3, 4, 5, 6]))?;
    tree.commit()?;
    println!(
        "block-header {id} {}",
        BytesProcessing::to_hex(&tree.storage().table_read(true, 0, 64)?)
    );
    let mut shapes = vec![
        None,
        Some(vec![0; 16]),
        Some(change([0; 16], 11, 6)),
        Some(original.to_vec()),
        Some(change(original, 11, 0)),
        Some(change(original, 12, 128)),
    ];
    for i in 0..25 {
        if i != 16 {
            shapes.push(Some(vec![7; i]))
        }
    }
    if width < 8 {
        shapes.push(Some(change(original, 7 - width as usize, 1)))
    }
    for addr in &shapes {
        read(&tree, "shape", addr.as_deref())?
    }
    for k in 0..16 {
        for b in [0, 1, 7, 128, 255] {
            if k == 12 && b != 0 && b < 128 || k == 13 && b > 0 || k == 14 && b > 1 {
                continue;
            }
            read(&tree, "field", Some(&change(original, k, b)))?;
        }
    }
    let source = Some(&original[..]);
    let values: &[Option<&[u8]>] = &[
        None,
        Some(&[]),
        Some(&[10, 11]),
        Some(&[7, 8, 9, 10, 11, 12]),
        Some(&[0, 9, 8, 7, 6, 5, 4]),
    ];
    for addr in shapes.iter().map(|x| x.as_deref()) {
        if width == 1 && addr.is_some_and(|p| p.len() > 2 && p.len() != 16) {
            continue;
        }
        for &data in values {
            let version = tree.dt_table_fixed;
            let block = match tree.insert_data_block_net8(addr, data) {
                Ok(p) => Some(p),
                Err(e) if FieldError::from_io(&e) == Some(FieldError::Argument) => None,
                Err(e) => return Err(e),
            };
            let p = block.as_ref().map(|b| &b[..]);
            let result = if p.is_some() {
                hex(p)
            } else {
                "!argument".into()
            };
            println!(
                "insert-block {id} {} {} {result} {} {}",
                hex(addr),
                hex(data),
                value(&tree, source, false)?,
                value(&tree, source, true)?
            );
            read(&tree, "write", p)?;
            tree.rollback()?;
            println!(
                "select-block {id} rollback {} {} {}",
                u8::from(tree.dt_table_fixed != version),
                value(&tree, source, false)?,
                value(&tree, source, true)?
            );
        }
    }
    let mut previous = original;
    let sequence: &[Option<&[u8]>] = &[
        Some(&[7, 8]),
        None,
        Some(&[9]),
        Some(&[10, 11, 12, 13, 14, 15, 16]),
        None,
    ];
    for &data in sequence {
        let p = tree.insert_data_block_net8(Some(&previous), data)?;
        println!(
            "insert-block {id} prepare {} {} {}",
            hex(Some(&previous)),
            hex(data),
            hex(Some(&p))
        );
        tree.itr_commit()?;
        read(&tree, "prepared", Some(&p))?;
        tree.itr_commit_finished()?;
        read(&tree, "fixed", Some(&p))?;
        previous = p;
    }
    Ok(())
}

fn root_edits(mut tree: LTrie, id: &str) -> Result<()> {
    use dbreeze::exceptions::DBreezeErrorCode as Code;
    use dbreeze::liana_trie::LTrieRootEditor;
    tree.add(&[1], Some(&[10, 11, 12]), false)?;
    tree.add(&[2], None, false)?;
    tree.commit()?;
    let version = tree.dt_table_fixed;
    let [source, missing, child, target, value, other, empty]: [Option<&[u8]>; 7] = [
        Some(&[1]),
        Some(&[4]),
        Some(&[1, 2]),
        Some(&[3]),
        Some(&[13, 14]),
        Some(&[30]),
        Some(&[]),
    ];
    let long = vec![0; 65536];
    let long_key = Some(long.as_slice());
    let emit = |root: &LTrieRootEditor<'_>, group: &str, tag: &str, result: &str| -> Result<()> {
        let show = |k: Option<&[u8]>| -> Result<String> {
            match root.get_key(k, true) {
                Ok(r) if r.exists() => Ok(hex(r.get_full_value(false)?.as_deref())),
                Ok(_) => Ok("?".into()),
                Err(e)
                    if DBreezeException::from_io(&e)
                        .is_some_and(|db| db.code == Code::StaleTableLinks) =>
                {
                    Ok("!stale".into())
                }
                Err(e) => Err(e),
            }
        };
        println!(
            "root-{group} {id} {tag} {result} {} {} {} {} {} {}",
            u8::from(root.tree().dt_table_fixed != version),
            root.records_count(),
            show(source)?,
            show(child)?,
            show(target)?,
            show(empty)?
        );
        Ok(())
    };
    let ptr = |p: Option<&[u8]>| p.map_or_else(|| "-".into(), size);
    let add = |r: &mut LTrieRootEditor<'_>,
               tag: &str,
               key: Option<&[u8]>,
               v: Option<&[u8]>,
               skip: bool| {
        let (p, u) = r.add_key(key, v, skip)?;
        emit(
            r,
            "add",
            tag,
            &format!("{}.{}", ptr(p.as_deref()), u8::from(u)),
        )
    };
    let part =
        |r: &mut LTrieRootEditor<'_>, tag: &str, key: Option<&[u8]>, v: Option<&[u8]>, at: u32| {
            let (p, start, u) = r.add_key_partially(key, v, at)?;
            emit(
                r,
                "part",
                tag,
                &format!("{}.{}.{}", ptr(p.as_deref()), start.signum(), u8::from(u)),
            )
        };
    let delete = |r: &mut LTrieRootEditor<'_>, tag: &str, key: Option<&[u8]>, get: bool| {
        let (ok, v) = r.remove_key(key, get)?;
        emit(
            r,
            "remove",
            tag,
            &format!("{}.{}", u8::from(ok), hex(v.as_deref())),
        )
    };
    let rename =
        |r: &mut LTrieRootEditor<'_>, tag: &str, from: Option<&[u8]>, to: Option<&[u8]>| {
            let p = match r.change_key(from, to) {
                Ok(p) => p,
                Err(e) => {
                    let Some(reason) = DBreezeException::from_io(&e) else {
                        return Err(e);
                    };
                    return emit(r, "move", tag, &format!("!{reason}"));
                }
            };
            emit(
                r,
                "move",
                tag,
                &format!(
                    "{}.{}",
                    u8::from(p.is_some()),
                    ptr(p.as_ref().map(|b| &b[..]))
                ),
            )
        };
    let reset = |r: &mut LTrieRootEditor<'_>, tag: &str| {
        r.rollback()?;
        emit(r, "rollback", tag, "ok")
    };
    let save = |r: &mut LTrieRootEditor<'_>, n: i32, tag: &str| {
        r.save_gm_nodes_starting_from(n)?;
        emit(r, "save", tag, &size(r.link_to_zero_node()))
    };
    {
        let tree_addr = std::ptr::from_ref(&tree);
        let mut r = LTrieRootEditor::new(&mut tree);
        emit(
            &r,
            "edit",
            "init",
            &format!(
                "{}.{}.{}",
                u8::from(std::ptr::eq(tree_addr, r.tree())),
                size(&r.empty_pointer()),
                size(r.link_to_zero_node())
            ),
        )?;
        add(&mut r, "null", None, value, false)?;
        part(&mut r, "null", None, None, 0)?;
        add(&mut r, "prior", target, other, false)?;
        for tag in ["add", "part", "size", "remove", "change"] {
            let e = match tag {
                "add" => r.add_key(long_key, None, false).unwrap_err(),
                "part" => r.add_key_partially(source, None, 0).unwrap_err(),
                "size" => r.add_key_partially(long_key, None, 0).unwrap_err(),
                "remove" => r.remove_key(long_key, true).unwrap_err(),
                _ => r.change_key(source, long_key).unwrap_err(),
            };
            emit(
                &r,
                "error",
                tag,
                &format!("!{}", DBreezeException::from_io(&e).unwrap()),
            )?;
        }
        reset(&mut r, "errors")?;
        add(&mut r, "skip", source, other, true)?;
        add(&mut r, "update", source, value, false)?;
        add(&mut r, "empty", empty, empty, false)?;
        part(&mut r, "new", target, other, 2)?;
        part(&mut r, "patch", source, other, 1)?;
        delete(&mut r, "null", None, true)?;
        delete(&mut r, "absent", missing, true)?;
        delete(&mut r, "existing", target, true)?;
        delete(&mut r, "empty", empty, false)?;
        reset(&mut r, "edits")?;
        rename(&mut r, "absent", missing, target)?;
        rename(&mut r, "null", None, target)?;
        rename(&mut r, "self", source, source)?;
        rename(&mut r, "present", source, target)?;
        rename(&mut r, "delete", target, None)?;
        reset(&mut r, "rename")?;
        for (tag, k) in [("absent", missing), ("existing", source)] {
            let changed = r.change_key(k, target)?.is_some();
            emit(&r, "rename", tag, &u8::from(changed).to_string())?;
        }
        r.transactional_commit()?;
        emit(&r, "prepare", "moved", "ok")?;
        r.transactional_rollback()?;
        emit(&r, "abort", "moved", "ok")?;
        add(&mut r, "branch", child, other, false)?;
        for (n, tag) in [
            (i32::MAX, "past"),
            (1, "child"),
            (0, "parent"),
            (-1, "negative"),
        ] {
            save(&mut r, n, tag)?;
        }
        r.commit()?;
        emit(&r, "commit", "branch", "ok")?;
        part(&mut r, "branch", child, value, 0)?;
        r.commit()?;
        emit(&r, "commit", "patch", "ok")?;
        delete(&mut r, "terminal", source, true)?;
        reset(&mut r, "terminal")?;
        r.remove_all(false)?;
        emit(&r, "clear", "logical", "ok")?;
        reset(&mut r, "clear")?;
        r.remove_all(true)?;
        emit(&r, "clear", "recreate", "ok")?;
    }
    let mut r = tree.edit_root();
    save(&mut r, 0, "empty")?;
    add(&mut r, "fresh", source, value, false)?;
    r.commit()?;
    emit(&r, "commit", "fresh", "ok")
}

fn main() -> Result<()> {
    let blocks_only = std::env::args().nth(1).as_deref() == Some("--blocks");
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "crud-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    let too_long = vec![0; 65536];
    let keys: &[Option<&[u8]>] = &[
        None,
        Some(&[]),
        Some(&[1]),
        Some(&[1, 2]),
        Some(&[2]),
        Some(&[3]),
        Some(&[4]),
        Some(&[9]),
        Some(&too_long),
    ];
    let values: &[Option<&[u8]>] = &[None, Some(&[]), Some(&[5, 6]), Some(&[9, 8, 7, 6, 5])];
    let mut number = 11000000;
    for disk in [false, true] {
        let cfg = Configuration {
            folder: disk.then_some(dir.clone()),
            ..Configuration::default()
        };
        for width in 1..=8 {
            let id = format!("{}{width}", if disk { "d" } else { "m" });
            let create = |number: i32| {
                let mut tree = LTrie::new(StorageLayer::new(
                    dir.join(number.to_string()),
                    TrieSettings {
                        pointer_length: width,
                    },
                    cfg.clone(),
                )?)?;
                tree.table_name = "crud".into();
                Ok::<_, std::io::Error>(tree)
            };
            number += 1;
            if !blocks_only {
                root_edits(create(number)?, &id)?;
            }
            number += 1;
            blocks(create(number)?, &id, width)?;
            if blocks_only {
                continue;
            }
            let mut open = || {
                number += 1;
                let mut tree = create(number)?;
                seed(&mut tree)?;
                Ok::<_, std::io::Error>(tree)
            };
            {
                let tree = open()?;
                for &key in keys {
                    for cache in [false, true] {
                        for lazy in [false, true] {
                            let root = if cache {
                                tree.get_trie_read_node()
                            } else {
                                tree.draft_root()
                            };
                            let tag =
                                format!("{id} {} {}{}", hex(key), u8::from(cache), u8::from(lazy));
                            println!(
                                "get {tag} {}",
                                state(tree.get_key_net8(key, cache, lazy)?, cache)?
                            );
                            println!(
                                "view {tag} {}",
                                state(root.get_key_net8(key, lazy)?, cache)?
                            );
                            println!(
                                "core {tag} {}",
                                state(root.get_key_core(key, lazy)?, cache)?
                            );
                        }
                    }
                }
            }
            if width == 5 {
                let mut file_id = 12000000;
                for initial in [-1, 0, 1, 2] {
                    for v in [None, Some(&[][..]), Some(&[5][..])] {
                        for tail in [false, true] {
                            file_id += 1;
                            let tag = format!("{id} {initial} {} {}", hex(v), u8::from(tail));
                            {
                                let mut t = create(file_id)?;
                                if initial >= 0 {
                                    t.add(&[], Some(&vec![0; initial as usize]), false)?;
                                    t.add(&[1], Some(&[10]), false)?;
                                    t.commit()?;
                                }
                                t.add_net8(Some(&[]), v, false)?;
                                if tail {
                                    t.add(&[4], Some(&[40]), false)?;
                                }
                                tiny(&t, &tag, "before", false)?;
                                t.commit()?;
                                tiny(&t, &tag, "after", true)?;
                                tiny(&t, &tag, "draft", false)?;
                            }
                            if disk {
                                tiny(&create(file_id)?, &tag, "open", true)?;
                            }
                        }
                    }
                }
            }
            let detailed = !disk && width == 5;
            let mut run =
                |op: &str, k: Option<&[u8]>, v: Option<&[u8]>, n: u32, flag: bool| -> Result<()> {
                    let mut tree = open()?;
                    tree.add(&[8], Some(&[80]), false)?;
                    let version = tree.dt_table_fixed;
                    let result = match apply(&mut tree, op, k, v, n, flag) {
                        Ok(s) => s,
                        Err(e) => {
                            if let Some(field) = FieldError::from_io(&e) {
                                format!("!{}", field.exception_name())
                            } else if let Some(exception) = DBreezeException::from_io(&e) {
                                format!("!{exception}")
                            } else {
                                return Err(e);
                            }
                        }
                    };
                    let before = format!(
                        "{} {} {} {}",
                        u8::from(tree.dt_table_fixed != version),
                        tree.count(false),
                        rows(&tree, false)?,
                        rows(&tree, true)?
                    );
                    tree.commit()?;
                    let after = format!(
                        "{} {} {}",
                        u8::from(tree.dt_table_fixed != version),
                        tree.count(true),
                        rows(&tree, true)?
                    );
                    println!(
                        "{op} {id} {} {} {n} {} {result} {before} {after}",
                        hex(k),
                        hex(v),
                        u8::from(flag)
                    );
                    Ok(())
                };
            for flag in [false, true] {
                run("clear", None, None, 0, flag)?
            }
            let small_keys: &[Option<&[u8]>] = &[Some(&[1]), Some(&[4])];
            let small_new: &[Option<&[u8]>] = &[Some(&[1]), Some(&[7])];
            let small_values: &[Option<&[u8]>] = &[Some(&[5, 6])];
            for &k in if detailed { keys } else { small_keys } {
                run("remove0", k, None, 0, false)?;
                run("remove1", k, None, 0, false)?;
                run("remove1", k, None, 0, true)?;
                for &v in if detailed { keys } else { small_new } {
                    run("rename0", k, v, 0, false)?;
                    run("rename1", k, v, 0, false)?;
                }
                for &v in if detailed { values } else { small_values } {
                    for op in ["add0", "add1", "add2", "add3"] {
                        run(op, k, v, 0, false)?
                    }
                    run("add3", k, v, 0, true)?;
                    let offsets: &[u32] = if detailed {
                        &[0, 1, 3, 5, u32::MAX]
                    } else {
                        &[1]
                    };
                    for &n in offsets {
                        for op in ["part0", "part1", "part2"] {
                            run(op, k, v, n, false)?
                        }
                    }
                }
            }
            if detailed {
                let mut limit = vec![0; 65535];
                limit[0] = 255;
                run("add3", Some(&limit), Some(&[7, 8]), 0, false)?;
                run("part2", Some(&limit), Some(&[7, 8]), 2, false)?;
                run("rename1", Some(&[1]), Some(&limit), 0, false)?;
                run("part2", Some(&[1]), Some(&[2, 3]), i32::MAX as u32, false)?;
            }
        }
    }
    Ok(())
}
