use dbreeze::data_structures::{DataAsTree, TreeNode};
use dbreeze::{DBreezeEngine, Result, Transaction, utils::BytesProcessing};
const TABLE: &str = "tree";

fn dump(tx: &mut Transaction<'_>, tag: &str) -> Result<()> {
    println!(
        "{tag} max {}",
        tx.select::<_, i64>(TABLE, 1u8)?.value()?.unwrap()
    );
    let tree = DataAsTree::new(TABLE, tx, false);
    let list = |label: &str, items: Vec<TreeNode>| -> Result<()> {
        let mut lines = vec![];
        for n in items {
            let bytes = tree
                .get_content(&n)?
                .map_or_else(|| "-".into(), |v| BytesProcessing::to_hex(&v));
            lines.push(format!(
                "{}/{}/{}/{}",
                n.parent_node_id, n.node_id, n.node_name, bytes
            ));
        }
        println!("{tag} {label} {}", lines.join(";"));
        Ok(())
    };
    list("top", tree.get_children(0)?)?;
    list(
        "all",
        tree.read_out_all_children_nodes_from_current_recursively(0)?,
    )?;
    for prefix in ["a", "A", "b", "д", "item", "missing", "é"] {
        list(&format!("name-{prefix}"), tree.get_nodes_by_name(prefix)?)?;
    }
    list("children-a", tree.get_children(1)?)?;
    list("children-b", tree.get_children(2)?)?;
    assert!(tree.get_node_by_parent_id_and_node_id(0, 999)?.is_none());
    Ok(())
}
fn node(name: &str, bytes: &[u8]) -> Result<TreeNode> {
    TreeNode::new(name, Some(bytes.to_vec()))
}
fn names(action: &str, path: &str, fast: bool) -> Result<()> {
    let (phase, culture) = action.split_once('-').unwrap();
    let db = DBreezeEngine::with_config(dbreeze::Configuration {
        folder: Some(path.into()),
        text_casing: match culture {
            "tr-TR" => dbreeze::TextCasing::Turkic,
            "en-US" => dbreeze::TextCasing::Standard,
            _ => panic!("unexpected tree culture"),
        },
        ..Default::default()
    })?;
    let mut tx = db.get_transaction()?;
    let mut root = DataAsTree::new(TABLE, &mut tx, fast);
    match phase {
        "seed" => {
            root.add_nodes(
                0,
                &mut [
                    TreeNode::new("Istanbul", None)?,
                    TreeNode::new("istanbul", None)?,
                    TreeNode::new("Izmir", None)?,
                ],
            )?;
            tx.commit()?;
        }
        "edit" => {
            let mut item = root.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
            item.node_name = "istanbul".into();
            root.add_node(0, item)?;
            assert!(root.remove_node(0, 3)?);
            tx.commit()?;
        }
        "check" => {
            assert!(root.get_nodes_by_name("ı")?.is_empty());
            assert!(root.get_nodes_by_name("iz")?.is_empty());
            let rows = root.get_nodes_by_name("istanbul")?;
            assert_eq!(rows.len(), 2);
            let index = tx.select_table(TABLE, 3u8, 0)?;
            assert_eq!(index.count(), 1);
            let data = index.select::<Vec<u8>>("istanbul")?.unwrap();
            println!(
                "{} {} {}",
                rows[0].node_id,
                rows[1].node_id,
                BytesProcessing::to_hex(&data)
            );
        }
        _ => panic!("unexpected tree phase"),
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let fast = args[3].parse().unwrap();
    if let Some(action) = mode.strip_prefix("names-") {
        return names(action, &args[2], fast);
    }
    let e = DBreezeEngine::open(&args[2])?;
    let mut tx = e.get_transaction()?;
    if mode == "create" {
        let mut r = DataAsTree::new(TABLE, &mut tx, fast);
        let a = r.add_node(0, node("Alpha", &[1, 2, 3])?)?;
        let b = r.add_node(0, TreeNode::new("Beta", None)?)?;
        let mut kids = [
            node("Item", &[3])?,
            node("Дом", &[255, 1])?,
            node("item", &[4, 5])?,
        ];
        r.add_nodes(a.node_id, &mut kids)?;
        r.add_nodes(b.node_id, &mut [node("Étoile", &[6])?, node("Item", &[7])?])?;
        r.add_nodes(kids[1].node_id, &mut [node("Aβ", &[42, 9])?])?;
        tx.commit()?;
    }
    if matches!(mode, "create" | "extend" | "rollback") {
        dump(&mut tx, "base")?;
    }
    if matches!(mode, "extend" | "rollback") {
        let mut r = DataAsTree::new(TABLE, &mut tx, fast);
        let mut x = r.get_node_by_parent_id_and_node_id(1, 3)?.unwrap();
        x.node_name = "Archive".into();
        x.node_content = Some(vec![1, 2, 3, 4, 5, 6]);
        r.add_node(0, x)?;
        let mut y = r.get_node_by_parent_id_and_node_id(1, 5)?.unwrap();
        y.node_name = "ITEM".into();
        y.node_content = Some(vec![42]);
        r.add_node(0, y)?;
        let mut old = r.get_node_by_parent_id_and_node_id(2, 6)?.unwrap();
        old.node_name = "Unstored".into();
        assert!(r.remove(&old)?);
        assert!(r.remove_node(2, 7)?);
        r.add_nodes(1, &mut [node("Item", &[9, 10])?])?;
        if mode == "rollback" {
            tx.rollback();
            return Ok(());
        }
        tx.commit()?;
    }
    if matches!(mode, "verify" | "extend") {
        dump(&mut tx, "after")?;
    }
    Ok(())
}
