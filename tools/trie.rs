use dbreeze::{
    Configuration, Result, Scan,
    liana_trie::{
        LTrie, LTrieRootNode, LTrieRow, LTrieSetupKidResult, OpenTable, Transactable,
        iterations::{Backward, Forward},
    },
    storage::{StorageLayer, TrieSettings},
};
use std::{env, path::PathBuf};
fn hex(value: Option<&[u8]>) -> String {
    use std::fmt::Write;
    let Some(bytes) = value else {
        return "-".into();
    };
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(&mut s, "{b:02X}").unwrap();
        s
    })
}
fn dump(tree: &LTrie, tag: &str, committed: bool) -> Result<()> {
    let scan = if committed {
        Scan::default().committed()
    } else {
        Scan::default()
    };
    let rows = |s| {
        tree.iterate(s)
            .map(|r| {
                let r = r?;
                Ok(format!(
                    "{}={}",
                    hex(Some(&r.key)),
                    hex(r.get_full_value(committed)?.as_deref())
                ))
            })
            .collect::<Result<Vec<_>>>()
            .map(|v| v.join(","))
    };
    println!("{tag} {} {}", tree.count(committed), rows(scan.clone())?);
    println!("{tag} {}", rows(scan.backward().eager())?);
    Ok(())
}
fn check_row(tree: &LTrie, k: &[u8], value: Option<&[u8]>) -> Result<()> {
    for lazy in [true, false] {
        let r = tree.get_key(k, true, lazy)?;
        assert!(r.exists() && r.link_to_value().iter().any(|&b| b != 0));
        assert_eq!(r.get_full_value(true)?.as_deref(), value);
    }
    Ok(())
}
fn ranges(tree: &LTrie) -> Result<()> {
    let root = tree.get_trie_read_node();
    assert_eq!(root.records_count(), 3);
    println!(
        "edges {} {}",
        hex(Some(&root.iterate_forward_for_minimal(true)?.key)),
        hex(Some(&root.iterate_backward_for_maximal(false)?.key))
    );
    let f = Scan::default;
    let b = || f().backward();
    let key = &[1u8, 2][..];
    let near = &[1u8, 7][..];
    for scan in [
        f().eager(),
        b(),
        f().skip(1),
        b().skip(2).eager(),
        f().start(1u8, false)?.skip(1),
        b().start(3u8, false)?.skip(1),
        f().start(key, true)?.eager(),
        b().start(key, false)?,
        f().start(1u8, false)?.stop(3u8, true)?,
        b().start(3u8, true)?.stop(1u8, false)?.eager(),
        f().prefix(1u8)?,
        b().prefix(1u8)?.eager(),
        f().closest_prefix(near)?.eager(),
        b().closest_prefix(near)?,
    ] {
        let rows = root
            .iterate(scan)
            .map(|r| {
                let r = r?;
                Ok(format!(
                    "{}={}",
                    hex(Some(&r.key)),
                    hex(r.get_full_value(true)?.as_deref())
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        println!("range {}", rows.join(","));
    }
    Ok(())
}
fn blocks(tree: &mut LTrie, create: bool) -> Result<()> {
    let key = &[4];
    if create {
        let ptr = tree.insert_data_block(None, Some(&[1, 2, 3, 4]))?;
        tree.commit()?;
        let update = tree.insert_data_block(Some(ptr), Some(&[7, 8]))?;
        println!(
            "update {} {} {} {}",
            hex(Some(&ptr)),
            hex(Some(&update)),
            hex(tree.select_data_block(&ptr, true)?.as_deref()),
            hex(tree.select_data_block(&update, false)?.as_deref())
        );
        let empty = tree.insert_data_block(Some(update), None)?;
        let zero = tree.insert_data_block(None, None)?;
        println!(
            "null {} {} {}",
            hex(Some(&empty)),
            hex(Some(&zero)),
            hex(tree.select_data_block(&empty, false)?.as_deref())
        );
        let next = tree.insert_data_block(Some(empty), Some(&[1, 2, 3, 4, 5]))?;
        println!(
            "move {} {}",
            hex(Some(&next)),
            hex(tree.select_data_block(&next, false)?.as_deref())
        );
        tree.add(key, Some(&next), false)?;
        tree.commit()?;
    }
    let link = tree
        .get_key(key, true, true)?
        .get_full_value(true)?
        .unwrap()
        .try_into()
        .unwrap();
    let value = tree.select_data_block(&link, true)?.unwrap();
    assert_eq!(value, [1, 2, 3, 4, 5]);
    println!("block {} {}", hex(Some(&link)), hex(Some(&value)));
    Ok(())
}
fn show<'a>(rows: impl Iterator<Item = Result<LTrieRow<'a>>>) -> Result<()> {
    let rows = rows
        .map(|r| {
            let r = r?;
            Ok(format!(
                "{}={}",
                hex(Some(&r.key)),
                hex(r.get_full_value(true)?.as_deref())
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    println!("iter {}", rows.join(","));
    Ok(())
}
fn iterations(mut tree: LTrie) -> Result<()> {
    let p: &mut dyn Transactable = &mut tree;
    p.set_table_name("probe".into());
    p.modification_thread_id(7);
    let left = &[1, 2, 3];
    let middle = &[1, 2, 4];
    let right = &[252, 250, 6];
    for key in [left, middle, right] {
        tree.add(key, Some(&key[2..]), false)?;
    }
    tree.single_commit()?;
    let root = LTrieRootNode::new(&tree);
    let row = LTrieRow::new(&root);
    let kid = LTrieSetupKidResult::default();
    println!(
        "init {} {} {} {} {} {} {} {} {} {}",
        tree.table_name(),
        root.records_count(),
        flag(row.exists()),
        flag(row.value_is_read_out),
        row.value_start_pointer,
        row.value_full_length,
        flag(kid.iterate_further),
        hex(kid.key_old_kid.as_deref()),
        hex(kid.val_ptr_old_kid.as_deref()),
        hex(kid.value_link.as_deref())
    );
    for lazy in [true, false] {
        let mut f = Forward::new(&root, lazy);
        let b = Backward::new(&root, lazy);
        println!(
            "flags {} {} {} {}",
            flag(f.return_key_value_pair),
            f.prefix_deep,
            hex(Some(&f.for_minimal(true)?.key)),
            hex(Some(&b.for_maximal(true)?.key))
        );
        show(f.iterate(true))?;
        show(b.iterate(true))?;
        show(f.skip(1, true))?;
        show(b.skip(2, true))?;
        show(f.skip_from(left, 1, true)?)?;
        show(b.skip_from(right, 1, true)?)?;
        show(f.start_from(middle, true, true)?)?;
        show(b.start_from(middle, false, true)?)?;
        show(f.from_to(left, right, false, true, true)?)?;
        show(b.from_to(right, left, true, false, true)?)?;
        show(f.starts_with(&[1], true)?)?;
        show(b.starts_with(&[1], true)?)?;
        for k in [&[252, 250, 99][..], &[1, 2, 8], &[9], left, &[1], &[]] {
            show(f.closest_prefix(k, true)?)?;
            show(b.closest_prefix(k, true)?)?;
            println!("depth {} {}", hex(Some(k)), f.prefix_deep);
        }
        f.prefix_helper(left, true)?;
        f.prefix_helper(right, true)?;
        println!("helper {}", f.prefix_deep);
    }
    tree.add(left, Some(&[7]), false)?;
    tree.single_rollback()?;
    tree.add(middle, Some(&[8]), false)?;
    tree.transaction_is_finished(42)?;
    dump(&tree, "ended", false)?;
    tree.modification_thread_id(9);
    tree.add(left, Some(&[9]), false)?;
    tree.itr_commit()?;
    tree.itr_rollback()?;
    dump(&tree, "rolled", true)?;
    tree.add(right, Some(&[7]), false)?;
    tree.itr_commit()?;
    tree.itr_commit_finished()?;
    dump(&tree, "finished", true)?;
    let open = OpenTable::new(tree);
    open.add()?;
    println!(
        "uses {} {} {} {}",
        open.trie.table_name(),
        flag(open.remove(0)?),
        flag(open.remove(2)?),
        flag(open.remove(0)?)
    );
    for n in [1, u64::MAX] {
        assert!(open.remove(n).is_err());
        println!("refused {n}");
    }
    open.dispose();
    Ok(())
}
fn flag(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}
fn row_info(mut r: LTrieRow<'_>, cache: bool, source: &str) -> Result<()> {
    let state = |r: &LTrieRow<'_>| {
        format!(
            "{}/{}/{}/{}/{}",
            flag(r.exists()),
            flag(r.value_is_read_out),
            hex(r.value.as_deref()),
            r.value_start_pointer.signum(),
            r.value_full_length
        )
    };
    let initial = state(&r);
    let part = r.read_partial_value(1, 2, cache)?;
    let partial = state(&r);
    let full = r.read_full_value(cache)?;
    println!(
        "{source} {} {initial} {} {partial} {} {}",
        hex(Some(&r.key)),
        hex(part.as_deref()),
        hex(full.as_deref()),
        state(&r)
    );
    Ok(())
}
fn cached_ranges(tree: &LTrie, cache: bool, lazy: bool) -> Result<()> {
    let left = &[1u8][..];
    let middle = &[1u8, 2][..];
    let right = &[4u8][..];
    println!(
        "edges {} {} {} {}",
        flag(cache),
        flag(lazy),
        hex(Some(&tree.iterate_forward_for_minimal(cache, lazy)?.key)),
        hex(Some(&tree.iterate_backward_for_maximal(cache, lazy)?.key))
    );
    let mut origin = Scan::default();
    if cache {
        origin = origin.committed()
    }
    if !lazy {
        origin = origin.eager()
    }
    let f = || origin.clone();
    let b = || f().backward();
    let near = &[1u8, 7][..];
    for query in [
        f(),
        b(),
        f().skip(1),
        b().skip(2),
        f().start(left, false)?.skip(1),
        b().start(right, false)?.skip(1),
        f().start(middle, true)?,
        b().start(middle, false)?,
        f().start(left, false)?.stop(right, true)?,
        b().start(right, true)?.stop(left, false)?,
        f().prefix(left)?,
        b().prefix(left)?,
        f().closest_prefix(near)?,
        b().closest_prefix(near)?,
    ] {
        let rows = tree
            .iterate(query)
            .map(|row| {
                let row = row?;
                Ok(format!(
                    "{}={}",
                    hex(Some(&row.key)),
                    hex(row.get_full_value(cache)?.as_deref())
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        println!("cache {}", rows.join(","));
    }
    for k in [left, middle, &[3], right, &[5], &[9]] {
        row_info(tree.get_key(k, cache, lazy)?, cache, "tree")?;
    }
    Ok(())
}
fn root_exchange(mut tree: LTrie, width: usize) -> Result<()> {
    let k = &[1, 2];
    let value = &[3, 4, 5, 6];
    let part = &[8, 9];
    tree.modification_thread_id(45);
    tree.add(k, Some(value), false)?;
    tree.add(&[1], Some(&[2, 3]), false)?;
    tree.add(&[3], None, false)?;
    tree.add(&[4], Some(&[]), false)?;
    tree.single_commit()?;
    let view = tree.get_trie_read_node();
    for lazy in [true, false] {
        row_info(view.get_key(k, lazy)?, true, "view")?;
        row_info(view.get_key(&[1], lazy)?, true, "view")?;
    }
    let (ptr, offset, _) = tree.add_partially(k, part, 1)?;
    let (next, start, _) = tree.add_partially(k, &[7], 0)?;
    assert_eq!((ptr, offset), (next, start));
    assert!(start > 64);
    tree.change_key(&[3], &[5])?;
    for cache in [true, false] {
        for lazy in [true, false] {
            cached_ranges(&tree, cache, lazy)?;
        }
    }
    tree.single_rollback()?;
    tree.remove(&[3], false)?;
    tree.transaction_is_finished(45)?;
    dump(&tree, "ended", false)?;
    tree.remove_all(false)?;
    dump(&tree, "cleared", false)?;
    tree.single_rollback()?;
    dump(&tree, "restored", true)?;
    tree.remove_all(true)?;
    tree.single_rollback()?;
    dump(&tree, "recreated", true)?;

    let root = tree.draft_root();
    assert!(std::ptr::eq(root.tree, &tree));
    assert_eq!(root.empty_pointer(), vec![0; width]);
    assert_eq!(root.link_to_zero_node(), root.empty_pointer());
    assert_eq!(root.records_count(), 0);
    let (link, existed) = tree.add(k, Some(value), false)?;
    assert!(!existed && link.len() == width);
    assert_eq!(tree.add(k, Some(part), true)?, (link, true));
    let (_, offset, existed) = tree.add_partially(k, part, 1)?;
    assert!(existed && offset > 64);
    row_info(tree.draft_root().get_key(k, false)?, false, "root")?;
    tree.save_gm_nodes_starting_from(0)?;
    let root = tree.draft_root();
    assert_eq!(root.link_to_zero_node().len(), width);
    assert_ne!(root.link_to_zero_node(), root.empty_pointer());
    tree.commit()?;
    assert!(tree.change_key(k, &[3])?.is_some());
    assert_eq!(tree.remove(&[3], true)?, (true, Some(vec![3, 8, 9, 6])));
    tree.rollback()?;
    assert!(tree.change_key(&[5], &[3])?.is_none());
    assert_eq!(tree.change_key(k, &[5])?.unwrap().len(), 8);
    tree.itr_commit()?;
    tree.itr_rollback()?;
    row_info(tree.draft_root().get_key(k, true)?, false, "root")?;
    tree.remove_all(false)?;
    let root = tree.draft_root();
    println!(
        "removed {} {}",
        root.records_count(),
        flag(root.get_key(k, true)?.exists())
    );
    tree.rollback()?;
    assert_eq!(tree.count(false), 1);
    assert!(tree.get_key(k, false, true)?.exists());
    Ok(())
}
// The root terminal, an internal terminal and two ordinary leaves move.
fn relocate(tree: &mut LTrie, mode: &str) -> Result<()> {
    let keys: &[&[u8]] = &[&[], &[1], &[1, 2], &[2]];
    let initial = &[7][..];
    let next = &[8, 9, 10, 11, 12][..];
    if mode == "relocate-seed" {
        for &k in keys {
            tree.add(k, Some(initial), false)?;
        }
        tree.commit()?;
    }
    if matches!(mode, "relocate-change" | "relocate-crash") {
        for &k in keys {
            let before = tree.get_key(k, true, true)?.link_to_value();
            let (after, updated) = tree.add(k, Some(next), false)?;
            assert!(updated && before != after);
        }
        tree.itr_commit()?;
        if mode == "relocate-crash" {
            std::process::exit(86);
        }
        for &k in keys {
            check_row(tree, k, Some(initial))?;
        }
        tree.itr_commit_finished()?;
    }
    let changed = matches!(mode, "relocate-change" | "relocate-check");
    assert_eq!(tree.count(true), keys.len() as u64);
    for &k in keys {
        check_row(tree, k, Some(if changed { next } else { initial }))?;
    }
    dump(tree, "relocated", true)
}

// Saved DBreeze.Net8 main-restore 0111 tables. The same replacement
// sequence produced both layouts. See _docs/okf/net8-observations.md.
fn restore_count(dir: &std::path::Path) -> Result<()> {
    use dbreeze::{DBreezeEngine, utils::BytesProcessing};
    use std::{fs, io::ErrorKind};

    fs::create_dir(dir)?;
    let fixtures: Vec<_> = include_str!("../tests/restore-0111.hex").lines().collect();
    assert_eq!(fixtures.len(), 2);
    for (index, hex) in fixtures.into_iter().enumerate() {
        let path = dir.join(index.to_string());
        let file = {
            let db = DBreezeEngine::open(&path)?;
            let mut tx = db.get_transaction()?;
            tx.insert("t", 1, 11)?;
            tx.commit()?;
            db.scheme().get_table_path_from_table_name("t")?.unwrap()
        };
        let bytes = BytesProcessing::from_hex(hex)?.unwrap();
        let inconsistent = index == 0;
        assert_eq!(bytes.len(), if inconsistent { 186 } else { 221 });
        fs::write(&file, &bytes)?;
        {
            let db = DBreezeEngine::open(&path)?;
            let tx = db.get_transaction()?;
            assert_eq!(tx.count("t")?, 2);
            for k in 1..=4 {
                let expected = match k {
                    2 if !inconsistent => Some(22),
                    4 => Some(44),
                    _ => None,
                };
                assert_eq!(tx.select::<i32, i32>("t", k)?.value()?, expected);
            }
            for backward in [false, true] {
                let mut scan = if backward {
                    tx.select_backward::<i32, i32>("t")?
                } else {
                    tx.select_forward::<i32, i32>("t")?
                };
                let expected: &[i32] = if inconsistent {
                    &[4]
                } else if backward {
                    &[4, 2]
                } else {
                    &[2, 4]
                };
                for &k in expected {
                    let row = scan.next().unwrap()?;
                    assert_eq!((row.key, row.value()?), (k, Some(11 * k)));
                }
                if inconsistent {
                    let error = scan.next().unwrap().err().expect("unreachable row");
                    assert_eq!(error.kind(), ErrorKind::InvalidData);
                }
                assert!(scan.next().is_none());
            }
            if inconsistent {
                assert_eq!(
                    tx.verify_table("t").unwrap_err().kind(),
                    ErrorKind::InvalidData
                );
            } else {
                assert_eq!(tx.verify_table("t")?, 2);
            }
        }
        assert_eq!(fs::read(file)?, bytes);
    }
    println!("PASS DBreeze.Net8 restore 0111, two layouts and a stale row count");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    let mode = args[1].as_str();
    let dir = PathBuf::from(&args[2]);
    if mode == "restore-count" {
        return restore_count(&dir);
    }
    let path = dir.join("10000001");
    assert_eq!(
        matches!(
            mode,
            "create" | "relocate-seed" | "clear-seed" | "blocks" | "iterations" | "root"
        ),
        !path.exists()
    );
    let width = args[3].parse::<u16>().unwrap();
    let storage = StorageLayer::new(
        path,
        TrieSettings {
            pointer_length: width,
        },
        Configuration {
            folder: Some(dir),
            ..Default::default()
        },
    )?;
    let mut tree = LTrie::new(storage)?;
    tree.table_name = "raw".into();
    if mode.starts_with("clear-") {
        match mode {
            "clear-seed" => {
                tree.add(&[1], Some(&[1]), false)?;
                tree.commit()?;
                tree.remove_all(false)?;
                tree.commit()?;
            }
            "clear-refill" => {
                assert_eq!(tree.count(true), 0);
                assert!(
                    tree.get_trie_read_node()
                        .link_to_zero_node()
                        .iter()
                        .any(|b| *b != 0)
                );
                assert!(!tree.get_key(&[1], true, true)?.exists());
                tree.add(&[2], Some(&[2]), false)?;
                tree.commit()?;
            }
            "clear-check" => {
                assert_eq!(tree.count(true), 1);
                assert!(!tree.get_key(&[1], true, true)?.exists());
                check_row(&tree, &[2], Some(&[2]))?;
            }
            _ => panic!("unexpected clear mode"),
        }
        return dump(&tree, mode, true);
    }
    if mode.starts_with("relocate-") {
        return relocate(&mut tree, mode);
    }
    if mode == "root" {
        return root_exchange(tree, usize::from(width));
    }
    if mode == "check-root" {
        check_row(&tree, &[1, 2], Some(&[3, 8, 9, 6]))?;
        return dump(&tree, "verified", true);
    }
    if mode == "iterations" {
        return iterations(tree);
    }
    if matches!(mode, "blocks" | "check-blocks") {
        return blocks(&mut tree, mode == "blocks");
    }
    let key = &[1, 2];
    let value = &[3, 4, 5];
    if mode == "create" {
        let (p, updated) = tree.add(key, Some(value), false)?;
        assert!(!updated && p.len() == width as usize);
        tree.add(&[1], Some(&[]), false)?;
        tree.add(&[3], None, false)?;
        dump(&tree, "dirty", false)?;
        dump(&tree, "before", true)?;
        tree.commit()?;
        return dump(&tree, "base", true);
    }
    if matches!(mode, "base" | "extend" | "crash" | "rollback") {
        check_row(&tree, &[1], Some(&[]))?;
        check_row(&tree, key, Some(value))?;
        check_row(&tree, &[3], None)?;
        assert_eq!(tree.count(true), 3);
        dump(&tree, "base", true)?;
        ranges(&tree)?;
        if mode == "base" {
            return Ok(());
        }
        let replacement = &[9, 8, 7];
        let (p, existed) = tree.add(key, Some(replacement), true)?;
        assert!(existed && tree.get_key(key, false, true)?.link_to_value() == p);
        let (p, start, existed) = tree.add_partially(key, replacement, 1)?;
        assert!(existed && p.len() == width as usize && start > 64);
        assert!(tree.change_key(&[3], &[2, 0])?.is_some());
        assert_eq!(tree.remove(&[1], true)?, (true, Some(vec![])));
        tree.add(&[0], Some(&[0]), false)?;
        dump(&tree, "edited", false)?;
        dump(&tree, "prior", true)?;
        tree.itr_commit()?;
        if mode == "crash" {
            std::process::exit(86);
        }
        dump(&tree, "prepared", false)?;
        dump(&tree, "prior", true)?;
        if mode == "rollback" {
            tree.rollback()?;
            return dump(&tree, "rolled", true);
        }
        tree.itr_commit_finished()?;
    }
    assert!(matches!(mode, "verify" | "extend"));
    check_row(&tree, &[0], Some(&[0]))?;
    check_row(&tree, &[2, 0], None)?;
    check_row(&tree, key, Some(&[3, 9, 8, 7]))?;
    assert_eq!(tree.count(true), 3);
    assert!(!tree.get_key(&[1], true, true)?.exists());
    assert!(!tree.get_key(&[3], true, true)?.exists());
    dump(&tree, "extended", true)?;
    let row = tree.get_key(key, true, true)?;
    let part = |start, n| {
        row.get_partial_value(start, n, true)
            .map(|v| hex(v.as_deref()))
    };
    println!("parts {} {} {}", part(1, 2)?, part(4, 1)?, part(5, 1)?);
    Ok(())
}
