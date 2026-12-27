use dbreeze::{
    Configuration, Result,
    liana_trie::{LTrie, Net8OpenTable, SharedTrie, Transactable},
    storage::{Net8StorageLayer as Layer, TrieSettings},
    utils::{BytesProcessing, FieldError},
};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
type Tree = LTrie<Layer>;

fn name(value: Option<&str>) -> String {
    value.map_or_else(
        || "-".into(),
        |s| format!("x{}", BytesProcessing::to_hex(s.as_bytes())),
    )
}
fn read(tree: &Tree, cache: bool) -> Result<String> {
    let row = tree.get_key(&[1], cache, true)?;
    Ok(if row.exists() {
        BytesProcessing::to_hex(&row.get_full_value(cache)?.unwrap())
    } else {
        "-".into()
    })
}
fn check_roots(tree: &Tree, id: &str, op: &str) {
    use dbreeze::liana_trie::TrieRootNode;
    struct OtherRoot;
    impl TrieRootNode<Layer> for OtherRoot {}
    let actual = tree.get_trie_read_node();
    let mut editable = tree.get_trie_read_node().into_net8();
    editable.records_count = 47;
    let roots: [Option<&dyn TrieRootNode<Layer>>; 4] =
        [None, Some(&actual), Some(&editable), Some(&OtherRoot)];
    let test = |read: Result<String>| {
        read.unwrap_or_else(|e| FieldError::from_io(&e).unwrap().exception_name().into())
    };
    for (i, root) in roots.into_iter().enumerate() {
        let count = test(tree.count_root_net8(root).map(|n| n.to_string()));
        let hit = test(
            tree.resolve_root_net8(root)
                .and_then(|r| Ok(u8::from(r.get_key(&[1], true)?.exists()).to_string())),
        );
        let rows = test(tree.resolve_root_net8(root).and_then(|r| {
            let keys = r
                .iterate(dbreeze::Scan::default())
                .map(|r| Ok(BytesProcessing::to_hex(&r?.key)))
                .collect::<Result<Vec<_>>>()?;
            Ok(keys.join(","))
        }));
        println!("interface {id} {op} {i} {count} {hit} [{rows}]");
    }
}
fn files(dir: &Path, action: &str) -> Result<()> {
    use dbreeze::storage::StorageLayer;
    let open = |number: &str| {
        let cfg = Configuration {
            folder: Some(dir.to_owned()),
            ..Configuration::default()
        };
        LTrie::new(StorageLayer::new(
            dir.join(number),
            TrieSettings::default(),
            cfg,
        )?)
    };
    let mut direct = open("10000001")?;
    let mut master = open("10000002")?;
    if action == "seed" {
        for k in 1..=3 {
            direct.add(&[k], Some(&[11 * k]), false)?;
        }
        let mut child = master.insert_table(&[9], 0)?;
        child.insert(1_i32, 41_i32)?;
        child.insert(2_i32, 42_i32)?;
        master.add(&[10], Some(&[61]), false)?;
        direct.itr_commit()?;
        master.itr_commit()?;
        direct.itr_commit_finished()?;
        master.itr_commit_finished()?;
        return Ok(());
    }
    let changed = action == "changed";
    assert_eq!(direct.count(true), 3);
    assert_eq!(master.count(true), 2);
    for (key, value) in [(1, if changed { 71 } else { 11 }), (2, 22), (3, 33)] {
        assert_eq!(
            direct.get_key(&[key], true, false)?.value,
            Some(vec![value])
        );
    }
    assert_eq!(master.get_key(&[10], true, false)?.value, Some(vec![61]));
    let child = master.get_table(&[9], 0, true)?;
    for (key, value) in [
        (1, Some(if changed { 81 } else { 41 })),
        (2, Some(42)),
        (3, changed.then_some(83)),
    ] {
        assert_eq!(child.select::<i32, i32>(key)?.value()?, value);
    }
    if matches!(action, "official" | "hooks") {
        for (number, value) in [("10000003", 21), ("10000004", 22), ("10000005", 33)] {
            if number == "10000005" && action != "hooks" {
                continue;
            }
            let table = open(number)?;
            assert_eq!(table.count(true), 1);
            assert_eq!(table.get_key(&[1], true, false)?.value, Some(vec![value]));
        }
        return Ok(());
    }
    if matches!(action, "initial" | "changed") {
        return Ok(());
    }
    assert!(matches!(action, "finish" | "stop"));
    direct.add(&[1], Some(&[71]), false)?;
    let mut child = master.insert_table(&[9], 0)?;
    child.insert(1_i32, 81_i32)?;
    child.insert(3_i32, 83_i32)?;
    for _ in 0..2 {
        direct.itr_commit()?;
        master.itr_commit()?;
    }
    assert_eq!(direct.get_key(&[1], true, false)?.value, Some(vec![11]));
    if action == "stop" {
        std::process::exit(86);
    }
    for _ in 0..2 {
        direct.itr_commit_finished()?;
        master.itr_commit_finished()?;
    }
    Ok(())
}

fn main() -> Result<()> {
    if let Some(dir) = std::env::args_os().nth(1) {
        return files(Path::new(&dir), &std::env::args().nth(2).unwrap());
    }
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "participants-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    let mut number = 10000000;
    for disk in [false, true] {
        let cfg = Configuration {
            folder: disk.then_some(dir.clone()),
            ..Configuration::default()
        };
        for width in 1..=8 {
            let settings = TrieSettings {
                pointer_length: width,
            };
            let open = |n: i32| {
                Tree::new(Layer::new(
                    dir.join(n.to_string()),
                    Some(settings),
                    Some(cfg.clone()),
                )?)
            };
            for d in 0..=2 {
                let direct = d != 0;
                let id = format!("{}{width}{d}", if disk { "d" } else { "m" });
                if d != 2 {
                    number += 1;
                    let mut tree = open(number)?;
                    let names = |tree: &Tree, tag: &str| {
                        println!(
                            "name {id} {tag} {} {}",
                            name(tree.table_name_net8()),
                            name(Transactable::table_name_net8(tree))
                        );
                    };
                    names(&tree, "init");
                    for value in [Some(""), Some("row"), Some("ключ😀"), None] {
                        let value = value.map(String::from);
                        if direct {
                            tree.set_table_name_net8(value)
                        } else {
                            Transactable::set_table_name_net8(&mut tree, value)
                        }
                        names(&tree, "set");
                    }
                    for stamp in [0, 1, -1, i64::MIN, i64::MAX] {
                        tree.dt_table_fixed = stamp;
                        let (root, at) = tree.get_trie_read_node_with_version();
                        println!(
                            "root {id} {} {} {at} {} {}",
                            tree.dt_table_fixed,
                            root.tree.dt_table_fixed,
                            root.records_count(),
                            tree.count(false)
                        );
                    }
                    for thread in [-1, 0, 0, 1, i32::MAX, i32::MIN, -1, 88, 88] {
                        if direct {
                            tree.modification_thread_id(thread)
                        } else {
                            Transactable::modification_thread_id(&mut tree, thread)
                        }
                        println!("session {id} {thread} {}", tree.modification_session_id());
                    }
                    for thread in [88, 81, -1, 0] {
                        if direct {
                            tree.transaction_is_finished(thread)?
                        } else {
                            Transactable::transaction_is_finished(&mut tree, thread)?
                        }
                        println!(
                            "session {id} end {thread} {}",
                            tree.modification_session_id()
                        );
                    }
                }
                if d != 2 {
                    number += 1;
                    let mut tree = open(number)?;
                    let count = |tree: &Tree, op: &str| {
                        check_roots(tree, &id, op);
                        let root = tree.get_trie_read_node();
                        println!(
                            "count {id} {op} {} {} {} {}",
                            tree.count(true),
                            root.records_count(),
                            tree.count(false),
                            tree.draft_root().records_count()
                        );
                    };
                    count(&tree, "start");
                    tree.add(&[1], Some(&[50]), false)?;
                    count(&tree, "pending");
                    tree.commit()?;
                    count(&tree, "saved");
                    tree.add(&[2], None, false)?;
                    count(&tree, "two");
                    tree.itr_commit()?;
                    count(&tree, "prepared");
                    tree.itr_rollback()?;
                    count(&tree, "undo");
                    tree.add(&[3], Some(&[]), false)?;
                    tree.itr_commit()?;
                    tree.itr_commit_finished()?;
                    count(&tree, "finish");
                }
                for operations in [
                    "F", "P", "R", "C", "B", "T", "PF", "PR", "WP", "WF", "WFC", "WPPC", "WPF",
                    "WPR", "WPT", "WPW", "WPWF", "WPWC", "WPWR", "WCF", "WRWFC", "WCPT", "WFPF",
                    "WBC", "WPC", "WPB", "WPWWPF", "WPWPF", "WPFWPT", "WPFWPR", "WCWPF", "WCWPC",
                    "WBWC", "WFWPF", "WFWB", "WFWC",
                ] {
                    number += 1;
                    {
                        let mut tree = open(number)?;
                        tree.set_table_name(id.clone());
                        tree.add(&[1], Some(&[99]), false)?;
                        tree.commit()?;
                        for (i, op) in operations.chars().enumerate() {
                            let step = i + 1;
                            let v = tree.dt_table_fixed;
                            let attempt = (|| -> Result<()> {
                                match (op, direct) {
                                    ('W', _) => {
                                        tree.add(&[1], Some(&[step as u8]), false)?;
                                    }
                                    ('P', true) => tree.itr_commit()?,
                                    ('F', true) => tree.itr_commit_finished()?,
                                    ('R', true) => tree.rollback()?,
                                    ('C', true) => tree.commit()?,
                                    ('B', true) => tree.rollback()?,
                                    ('T', true) => tree.transaction_is_finished(42)?,
                                    ('P', false) => Transactable::itr_commit(&mut tree)?,
                                    ('F', false) => Transactable::itr_commit_finished(&mut tree)?,
                                    ('R', false) => tree.itr_rollback()?,
                                    ('C', false) => tree.single_commit()?,
                                    ('B', false) => tree.single_rollback()?,
                                    ('T', false) => {
                                        Transactable::transaction_is_finished(&mut tree, 42)?
                                    }
                                    _ => unreachable!(),
                                }
                                Ok(())
                            })();
                            let suffix = match attempt {
                                Ok(()) => "",
                                Err(e)
                                    if FieldError::from_io(&e)
                                        == Some(FieldError::InvalidOperation) =>
                                {
                                    "-InvalidOperationException"
                                }
                                Err(e) => return Err(e),
                            };
                            let (root, at) = tree.get_trie_read_node_with_version();
                            assert_eq!(at, tree.dt_table_fixed);
                            println!(
                                "phase{d} {id} {operations} {step} {op}{suffix} {} {} {} {} {}",
                                u8::from(v != at),
                                read(&tree, false)?,
                                read(&tree, true)?,
                                root.records_count(),
                                tree.modification_session_id()
                            );
                        }
                    }
                    if disk {
                        let tree = open(number)?;
                        println!("reopen{d} {id} {operations} {}", read(&tree, true)?);
                    }
                }
            }
        }
    }
    {
        let open = |n: &str| {
            Tree::new(Layer::new(
                dir.join(n),
                Some(TrieSettings::default()),
                Some(Configuration::default()),
            )?)
        };
        let first = SharedTrie::new(open("21000001")?);
        let second = SharedTrie::new(open("21000002")?);
        let mut table = Net8OpenTable::new(Some(first.clone()));
        let stamp = |t: &Net8OpenTable<Layer>| {
            println!(
                "swap {} {} {}",
                u8::from(t.trie.as_ref().unwrap().same_trie(&first)),
                u8::from(!first.is_closed()),
                u8::from(!second.is_closed())
            )
        };
        table.trie = Some(second.clone());
        stamp(&table);
        table.dispose();
        stamp(&table);
        table.trie = Some(first.clone());
        table.dispose();
        stamp(&table);
    }
    for detached in [false, true] {
        let d = u8::from(detached);
        let reference = if detached {
            None
        } else {
            Some(SharedTrie::new(Tree::new(Layer::new(
                dir.join("20000000"),
                Some(TrieSettings::default()),
                Some(Configuration::default()),
            )?)?))
        };
        let same = |t: &Net8OpenTable<Layer>| {
            u8::from(match (&reference, &t.trie) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same_trie(b),
                _ => false,
            })
        };
        let mut table = Net8OpenTable::new(reference.clone());
        println!("open {d} {} {}", same(&table), table.usage_count());
        for i in 0..2 {
            for j in 0..20 {
                table.add()?;
                for n in [u64::MAX, 1 + (i64::MAX as u64), i64::MAX as u64, 3, 2, 1, 0] {
                    let result = match table.remove(n) {
                        Ok(last) => u8::from(last).to_string(),
                        Err(e) => FieldError::from_io(&e).unwrap().exception_name().to_owned(),
                    };
                    println!("usage {d} {i} {j} {n} {result} {}", table.usage_count());
                }
            }
            table.dispose();
            println!(
                "closed {d} {i} {} {} {}",
                same(&table),
                u8::from(reference.as_ref().is_some_and(|t| !t.is_closed())),
                table.usage_count()
            );
        }
    }
    Ok(())
}
