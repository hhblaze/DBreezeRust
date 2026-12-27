use dbreeze::{
    DBreezeEngine, Result,
    data_structures::{Net8DataAsTree as Tree, TreeNode as Node},
    utils::{BytesProcessing, FieldError},
};
use std::time::{SystemTime, UNIX_EPOCH};
#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

fn hex(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(
        || "-".into(),
        |bytes| format!("x{}", BytesProcessing::to_hex(bytes)),
    )
}
fn error(e: std::io::Error) -> String {
    FieldError::from_io(&e)
        .map_or("Exception", |field| field.exception_name())
        .to_owned()
}
fn fields(n: &Node) -> String {
    format!(
        "{}/{}/{}/{}",
        n.parent_node_id,
        n.node_id,
        hex(Some(n.node_name.as_bytes())),
        hex(n.node_content.as_deref())
    )
}
fn read(tree: &Tree, n: &Node) -> String {
    let content = tree
        .get_content(n)
        .map(|v| hex(v.as_deref()))
        .unwrap_or_else(error);
    format!("{}/{content}", fields(n))
}
fn list(tree: &Tree, nodes: Vec<Node>) -> String {
    format!(
        "L{}",
        nodes
            .iter()
            .map(|n| read(tree, n))
            .collect::<Vec<_>>()
            .join(",")
    )
}
fn numbers(tree: &Tree, table: &str) -> Result<String> {
    let tx = tree.transaction();
    let x = tx
        .select::<_, i64>(table, 1u8)?
        .value()?
        .map_or_else(|| "_".to_owned(), |v| v.to_string());
    Ok(format!(
        "{x}/{}/{}",
        tx.select_table(table, 2u8, 0)?.count(),
        tx.select_table(table, 3u8, 0)?.count()
    ))
}
fn query(tree: &Tree) -> Result<String> {
    let get = |prefix| {
        tree.get_nodes_by_name(prefix)
            .map(|nodes| list(tree, nodes))
            .unwrap_or_else(error)
    };
    let p = tree.get_node_by_parent_id_and_node_id(0, 1)?;
    let parent = p.as_ref().map_or_else(|| "_".into(), |n| read(tree, n));
    let children = if let Some(n) = &p {
        list(tree, tree.get_children(Some(n))?)
    } else {
        "_".into()
    };
    Ok(format!(
        "{} {} {parent} {children} {} {} {} {} {} {}",
        list(tree, tree.get_children(None)?),
        list(
            tree,
            tree.read_out_all_children_nodes_from_current_recursively(None)?
        ),
        get("a"),
        get("A"),
        get("b"),
        get("я"),
        get("old"),
        get("")
    ))
}
fn metadata(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    for name in [
        None,
        Some(""),
        Some("A"),
        Some("A\0B"),
        Some("🌱"),
        Some(&"a".repeat(255)),
        Some(&"я".repeat(128)),
        Some(&"a".repeat(257)),
    ] {
        for value in [None, Some(vec![]), Some(vec![1, 2, 3])] {
            println!(
                "ctor {}",
                Node::new_net8(name, value)
                    .map(|v| fields(&v))
                    .unwrap_or_else(error)
            );
        }
    }
    for fast in [false, true] {
        let r = Tree::new("root", Some(&mut tx), fast)?;
        let bad = Tree::new("root", None, fast)
            .map(|v| fields(&v.root))
            .unwrap_or_else(error);
        println!(
            "root {} {} {bad}",
            if fast { "True" } else { "False" },
            read(&r, &r.root)
        );
    }
    Ok(())
}
fn cases(db: &DBreezeEngine, m: &str, fast: bool) -> Result<()> {
    let f = u8::from(fast);
    for i in 0..16 {
        let label = format!("{m} {f} {i}");
        let table = format!("case-{f}-{i}");
        {
            let mut tx = db.get_transaction()?;
            if i == 4 {
                tx.insert(&table, 1u8, i64::MAX)?;
            }
            let mut root = Tree::new(&table, Some(&mut tx), fast)?;
            if i == 1 {
                println!("empty {label} {}", query(&root)?);
            }
            let mut a = Node::new("Alpha", Some(vec![1, 2, 3]))?;
            if i == 2 {
                a.node_id = 1;
            }
            if i == 3 {
                a.node_id = i64::MIN;
            }
            if i == 5 {
                root.root.node_id = 99;
            }
            if i == 4 {
                let status = error(root.add_node(None, Some(&mut a)).unwrap_err());
                assert_eq!(status, "OverflowException");
                assert_eq!(a.node_id, 0);
                println!(
                    "overflow {label} {status} {} {}",
                    fields(&a),
                    numbers(&root, &table)?
                );
            } else {
                root.add_node(None, Some(&mut a))?;
            }
            let mut b = Node::new("Beta", Some(vec![]))?;
            let mut c = Node::new("Яр", Some(vec![255]))?;
            match i {
                6 => {
                    c.parent_node_id = 3;
                    c.node_id = 3;
                }
                7 => c.node_name.clear(),
                8 => c.node_name = "x".repeat(257),
                9 => b.node_name = "x".repeat(256),
                10 => {
                    b.node_id = 8;
                    b.parent_node_id = 42;
                }
                11 => b.node_id = 8,
                12 => {
                    b.node_id = 9;
                    b.parent_node_id = 42;
                }
                _ => {}
            }
            let s = (|| -> Result<()> {
                match i {
                    0 => {
                        root.add_node(Some(&a), Some(&mut b))?;
                    }
                    2 => {
                        root.add_node(None, Some(&mut b))?;
                    }
                    3..=5 => root.add_nodes(None, [Some(&mut b), Some(&mut c)])?,
                    11 => {
                        root.add_nodes(None, [Some(&mut b), Some(&mut c)])?;
                        b.node_name = "bETA".into();
                        root.add_node(None, Some(&mut b))?;
                    }
                    12 => {
                        root.add_node(None, Some(&mut b))?;
                        b.node_name = "old".into();
                        root.add_node(None, Some(&mut b))?;
                    }
                    13 => root.add_nodes(None, [])?,
                    14 => root.add_nodes(None, [Some(&mut b), None])?,
                    15 => {
                        root.add_node(None, None)?;
                    }
                    _ => root.add_nodes(Some(&a), [Some(&mut b), Some(&mut c)])?,
                }
                Ok(())
            })()
            .map(|()| "ok".into())
            .unwrap_or_else(error);
            println!(
                "write {label} {s} {} {} {} {}",
                read(&root, &a),
                read(&root, &b),
                read(&root, &c),
                numbers(&root, &table)?
            );
            println!("draft {label} {}", query(&root)?);
            tx.commit()?;
        }
        let mut tx = db.get_transaction()?;
        let root = Tree::new(&table, Some(&mut tx), fast)?;
        println!(
            "reopen {label} {} {}",
            numbers(&root, &table)?,
            query(&root)?
        );
    }
    Ok(())
}
fn first(db: &DBreezeEngine, m: &str, fast: bool) -> Result<()> {
    let f = u8::from(fast);
    let table = format!("range-{f}");
    let mut tx = db.get_transaction()?;
    let mut root = Tree::new(&table, Some(&mut tx), fast)?;
    let mut parent = Node::new("Root", None)?;
    root.add_node(None, Some(&mut parent))?;
    let mut nodes = Vec::new();
    for name in ["abcdefghijklmnop", "zzzzzzzzzzzzzzzz", "shortkey9", "ab"] {
        nodes.push(Node::new(name, None)?);
    }
    root.add_nodes(Some(&parent), nodes.iter_mut().map(Some))?;
    tx.commit()?;
    let root = Tree::new(&table, Some(&mut tx), fast)?;
    for id in [
        0,
        1,
        i64::MIN,
        i64::MAX,
        i64::from_be_bytes(*b"abcdefgh") ^ i64::MIN,
        i64::from_be_bytes(*b"zzzzzzzz") ^ i64::MIN,
        i64::from_be_bytes(*b"shortkey") ^ i64::MIN,
    ] {
        let v = root
            .get_first_level_children_nodes_by_parent_id(id)
            .map(|v| list(&root, v))
            .unwrap_or_else(error);
        println!("range {m} {f} {id} {v}");
    }
    Ok(())
}
fn updates(db: &DBreezeEngine, m: &str, fast: bool) -> Result<()> {
    let f = u8::from(fast);
    for i in 0..12 {
        let label = format!("{m} {f} {i}");
        let table = format!("edits-{f}-{i}");
        {
            let mut tx = db.get_transaction()?;
            let mut root = Tree::new(&table, Some(&mut tx), fast)?;
            let mut a = Node::new("Alpha", Some(vec![10, 20, 30]))?;
            root.add_node(None, Some(&mut a))?;
            let mut nodes = [
                Node::new("Beta", Some(vec![1]))?,
                Node::new("beta", Some(vec![2, 3]))?,
                Node::new("Beta", None)?,
            ];
            root.add_nodes(Some(&a), nodes.iter_mut().map(Some))?;
            tx.commit()?;
        }
        {
            let mut tx = db.get_transaction()?;
            let mut root = Tree::new(&table, Some(&mut tx), fast)?;
            let mut a = root.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
            let mut b = root.get_node_by_parent_id_and_node_id(1, 2)?.unwrap();
            let old = root.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
            let missing = root
                .get_node_by_parent_id_and_node_id(0, 555)?
                .map_or_else(|| "_".into(), |x| read(&root, &x));
            println!(
                "before {label} {} {} {missing} {}",
                read(&root, &a),
                read(&root, &b),
                query(&root)?
            );
            let change = (|| -> Result<()> {
                match i {
                    0 => root.remove(&a)?,
                    1 => {
                        b.node_name = "wrong".into();
                        root.remove(&b)?;
                    }
                    2 => {
                        root.remove_node(1, 3)?;
                        root.remove_node(1, 3)?;
                    }
                    3 => root.remove_node(17, 99)?,
                    4 => {
                        a.node_name = "old".into();
                        root.add_node(None, Some(&mut a))?;
                    }
                    5 => {
                        a.node_name = "old".into();
                        a.node_content = Some(vec![50, 60]);
                        root.add_node(None, Some(&mut a))?;
                    }
                    6 => {
                        a.node_name = "ALPHA".into();
                        a.node_content = Some(vec![50, 60, 70]);
                        root.add_node(None, Some(&mut a))?;
                    }
                    7 => {
                        a.node_content = Some(vec![50, 60, 70, 80, 90]);
                        root.add_node(None, Some(&mut a))?;
                    }
                    8 => {
                        b.node_name = "old".into();
                        root.add_node(Some(&a), Some(&mut b))?;
                    }
                    9 => {
                        b.node_name = "BETA".into();
                        root.add_node(Some(&a), Some(&mut b))?;
                    }
                    10 => {
                        let mut nodes = [Node::new("beta", Some(vec![4]))?, Node::new("Яр", None)?];
                        root.add_nodes(Some(&a), nodes.iter_mut().map(Some))?;
                    }
                    11 => {
                        root.remove_node(0, 1)?;
                        root.remove_node(1, 2)?;
                    }
                    _ => unreachable!(),
                }
                Ok(())
            })()
            .map(|()| "ok".into())
            .unwrap_or_else(error);
            println!(
                "edit {label} {change} {} {} {} {} {}",
                read(&root, &a),
                read(&root, &b),
                read(&root, &old),
                numbers(&root, &table)?,
                query(&root)?
            );
            if i == 11 { tx.rollback() } else { tx.commit()? }
        }
        let mut tx = db.get_transaction()?;
        let root = Tree::new(&table, Some(&mut tx), fast)?;
        println!(
            "after {label} {} {}",
            numbers(&root, &table)?,
            query(&root)?
        );
    }
    Ok(())
}
fn exchange(mode: &str, path: &str, fast: bool) -> Result<()> {
    let e = DBreezeEngine::open(path)?;
    for variant in ["single", "batch", "collision"] {
        let mut tx = e.get_transaction()?;
        let table = format!("ex-{variant}");
        let mut root = Tree::new(&table, Some(&mut tx), fast)?;
        match mode {
            "write" => {
                let mut a = Node::new("Alpha", Some(vec![10, 20, 30]))?;
                if variant == "collision" {
                    a.node_id = 1;
                }
                root.add_node(None, Some(&mut a))?;
                let mut b = Node::new("Beta", Some(vec![1, 2]))?;
                let result = match variant {
                    "single" => root.add_node(Some(&a), Some(&mut b)).map(|_| ()),
                    "batch" => root.add_nodes(Some(&a), [Some(&mut b), None]),
                    _ => root.add_node(None, Some(&mut b)).map(|_| ()),
                }
                .map(|_| "ok".into())
                .unwrap_or_else(error);
                println!("write {variant} {result} {} {}", fields(&a), fields(&b));
                tx.commit()?;
            }
            "change" => {
                let n = root.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
                let mut b = Node::new("Яр", Some(vec![99]))?;
                root.add_nodes(Some(&n), [Some(&mut b)])?;
                println!("change {variant} {}", fields(&b));
                tx.commit()?;
            }
            "check" => {}
            _ => panic!("unknown exchange step"),
        }
        let root = Tree::new(&table, Some(&mut tx), fast)?;
        println!(
            "{mode} {variant} {} {}",
            numbers(&root, &table)?,
            query(&root)?
        );
    }
    Ok(())
}
fn enumerate() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut tree = Tree::new("repeat", Some(&mut tx), false)?;
    let mut passes = 0;
    tree.add_nodes_enumerable(None, || {
        passes += 1;
        let step = passes;
        (1..=3).map(move |n| Some(Node::new(format!("a{step}{n}"), None).unwrap()))
    })?;
    tx.commit()?;
    let root = Tree::new("repeat", Some(&mut tx), false)?;
    let names = root
        .get_children(None)?
        .into_iter()
        .map(|n| n.node_name)
        .collect::<Vec<_>>()
        .join(",");
    println!("passes {passes} {names}");
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, path, fast] = args.as_slice() {
        return exchange(mode, path, fast.parse().unwrap());
    }
    enumerate()?;
    let folder = format!(
        ".artifacts/tree-members/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (m, path) in [
        ("m", "memory".into()),
        ("d", format!("{folder}/d")),
        ("r", format!("remote={folder}/r")),
    ] {
        let db = scan_store::open(&path)?;
        if m == "m" {
            metadata(&db)?;
        }
        for fast in [false, true] {
            cases(&db, m, fast)?;
            first(&db, m, fast)?;
            updates(&db, m, fast)?;
        }
    }
    Ok(())
}
