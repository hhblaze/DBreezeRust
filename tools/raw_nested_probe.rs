use dbreeze::{
    Configuration, Result, Scan,
    liana_trie::{LTrie, LTrieNestedRead},
    storage::{StorageLayer, TrieSettings},
};
use std::{env, path::PathBuf};
fn hex(value: &[u8]) -> String {
    use std::fmt::Write;
    value.iter().fold(String::new(), |mut s, v| {
        write!(&mut s, "{v:02X}").unwrap();
        s
    })
}
fn verify_child(child: &LTrieNestedRead<'_>, expected: &[(&[u8], &[u8])]) -> Result<()> {
    assert_eq!(child.count(), expected.len() as u64);
    for (scan, reverse) in [(Scan::default(), false), (Scan::default().backward(), true)] {
        let mut rows = child.scan::<Vec<u8>, Vec<u8>>(scan);
        for i in 0..expected.len() {
            let key = expected[if reverse { expected.len() - 1 - i } else { i }].0;
            assert_eq!(rows.next().unwrap()?.key.as_deref(), Some(key));
        }
        assert!(rows.next().is_none());
    }
    for &(key, value) in expected {
        let row = child.select::<_, Vec<u8>>(key.to_vec())?;
        assert_eq!(row.value()?.as_deref(), Some(value));
        let direct = child.select_direct::<Vec<u8>, Vec<u8>>(row.link_to_value().unwrap())?;
        assert_eq!(direct.key.as_deref(), Some(key));
        assert_eq!(direct.value()?.as_deref(), Some(value));
    }
    Ok(())
}

fn verify_width(tree: &LTrie, width: u16, changed: bool, committed: bool) -> Result<()> {
    let parent = tree.get_key(&[4], committed, true)?;
    let payload = parent.get_full_value(committed)?.unwrap();
    let slots = if width == 1 {
        1
    } else if changed {
        4
    } else {
        3
    };
    assert_eq!(payload.len(), slots * 64);
    for (slot, root) in payload.chunks_exact(64).enumerate() {
        if !changed && slot == 1 {
            assert_eq!(root, [0; 64]);
        } else {
            assert_eq!(&root[15..33], b"dbreeze.tiesky.com");
            let child = parent.get_table(slot as u32)?;
            assert_eq!(
                u64::from_be_bytes(root[7..15].try_into().unwrap()),
                child.count()
            );
        }
    }
    let child = parent.get_table(0)?;
    let first: &[u8] = if !changed {
        &[1, 2]
    } else if width == 1 {
        &[3, 4]
    } else {
        &[0x45; 80]
    };
    if width == 1 {
        return verify_child(&child, &[(&[0x10, 1], first)]);
    }
    let deep = child.select::<_, Vec<u8>>(vec![0x20u8])?;
    let root = deep.value()?.unwrap();
    assert_eq!(root.len(), 64);
    assert_eq!(&root[15..33], b"dbreeze.tiesky.com");
    verify_child(
        &child,
        &[(&[0x10, 1], first), (&[0x10, 2], &[5]), (&[0x20], &root)],
    )?;
    verify_child(&parent.get_table(2)?, &[(&[0x30], &[7])])?;
    if changed {
        verify_child(&deep.get_table(0)?, &[(&[0x30], &[6]), (&[0x31], &[8])])?;
        verify_child(&parent.get_table(1)?, &[(&[0x30], &[9])])?;
        verify_child(&parent.get_table(3)?, &[(&[0x30], &[10])])?;
    } else {
        verify_child(&deep.get_table(0)?, &[(&[0x30], &[6])])?;
        verify_child(&parent.get_table(1)?, &[])?;
        verify_child(&parent.get_table(3)?, &[])?;
    }
    Ok(())
}

// Keep in sync with DBreeze.Net8.Tests/NestedPointerWidthTests.DiskExchange.
fn exchange(tree: &mut LTrie, width: u16, mode: &str) -> Result<()> {
    if mode == "seed" {
        let mut child = tree.insert_table(&[4], 0)?;
        child.insert(vec![0x10u8, 1], vec![1u8, 2])?;
        if width > 1 {
            child.insert(vec![0x10u8, 2], vec![5u8])?;
            child
                .get_table(vec![0x20u8], 0)?
                .insert(vec![0x30u8], vec![6u8])?;
            tree.insert_table(&[4], 2)?
                .insert(vec![0x30u8], vec![7u8])?;
        }
        tree.commit()?;
    } else if mode == "change" {
        verify_width(tree, width, false, true)?;
        for rollback in [true, false] {
            let mut child = tree.insert_table(&[4], 0)?;
            child.insert(
                vec![0x10u8, 1],
                if width == 1 {
                    vec![3u8, 4]
                } else {
                    vec![0x45u8; 80]
                },
            )?;
            if width > 1 {
                child
                    .get_table(vec![0x20u8], 0)?
                    .insert(vec![0x31u8], vec![8u8])?;
                tree.insert_table(&[4], 1)?
                    .insert(vec![0x30u8], vec![9u8])?;
                tree.insert_table(&[4], 3)?
                    .insert(vec![0x30u8], vec![10u8])?;
            }
            if rollback {
                verify_width(tree, width, true, false)?;
                tree.rollback()?;
                verify_width(tree, width, false, true)?;
            } else {
                tree.commit()?;
            }
        }
    }
    verify_width(tree, width, matches!(mode, "change" | "read-changed"), true)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    let mode = args[1].as_str();
    let dir = PathBuf::from(&args[2]);
    let width = args[3].parse().unwrap();
    let store = StorageLayer::new(
        dir.join("10000001"),
        TrieSettings {
            pointer_length: width,
        },
        Configuration {
            folder: Some(dir),
            ..Default::default()
        },
    )?;
    let mut tree = LTrie::new(store)?;
    tree.table_name = "raw".into();
    let key = &[4];
    match mode {
        "seed" | "change" | "read-seed" | "read-changed" => {
            tree.table_name = "nested-width".into();
            exchange(&mut tree, width, mode)?;
        }
        "child-empty" | "child-write" | "child-change" => {
            {
                let mut child = tree.insert_table_replay_net8(key, 1 << 26)?;
                if mode != "child-empty" {
                    child.insert(7i32, if mode == "child-change" { "two" } else { "one" })?;
                }
            }
            tree.commit()?;
        }
        "child-reject" => {
            let mut row = tree.get_key(key, true, true)?.into_net8();
            let error = tree.get_table_net8(&mut row, 0, true).err().unwrap();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(error.to_string(), "unknown root protocol");
            println!("rejected");
        }
        "child-read" => {
            let mut row = tree.get_key(key, true, true)?.into_net8();
            let child = tree.get_table_net8(&mut row, 0, true)?;
            let value = child
                .select::<i32, String>(7)?
                .value()?
                .unwrap_or("-".to_owned());
            println!("child {} {value}", child.count());
        }
        "stage" => {
            tree.add(&[1, 2, 3, 4], Some(&[4]), false)?;
            tree.add(&[1, 2, 3, 5], Some(&[5]), false)?;
            for depth in [500, 3, 3, 2, 0, -1] {
                tree.save_gm_nodes_starting_from(depth)?;
            }
            tree.add(&[1, 2], Some(&[6]), false)?;
            tree.commit()?;
        }
        "staged" => {
            assert_eq!(tree.count(true), 3);
            let rows = tree
                .iterate(Scan::default().committed())
                .map(|r| {
                    let r = r?;
                    Ok(format!(
                        "{}={}",
                        hex(&r.key),
                        hex(&r.get_full_value(true)?.unwrap())
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            println!("staged {}", rows.join(","));
        }
        "create" => {
            let mut t = tree.insert_table(key, 0)?;
            t.insert(1i32, "one")?;
            t.insert(2i32, "два")?;
            let mut deep = t.get_table(3i32, 1)?;
            deep.insert(-4i32, "nested")?;
            tree.insert_table(key, 2)?.insert(9i32, "other")?;
            tree.commit()?;
        }
        "extend" | "rollback" => {
            let mut t = tree.insert_table(key, 0)?;
            t.insert(1i32, "replacement")?;
            t.remove(2i32)?;
            let mut deep = t.get_table(3i32, 1)?;
            deep.insert(-4i32, "edited")?;
            deep.insert(8i32, "added")?;
            if mode == "rollback" {
                return tree.rollback();
            }
            tree.insert_table(key, 3)?.insert(-1i32, "grown")?;
            tree.commit()?;
        }
        "base" | "check" => {
            let row = tree.get_key(key, true, true)?.typed::<Vec<u8>, Vec<u8>>()?;
            assert!(row.exists() && row.link_to_value().is_some());
            let t = row.get_table(0)?;
            let deep = t.get_table(3i32, 1)?;
            let other = tree.get_table(key, 2, true)?;
            let grown = tree.get_table(key, 3, true)?;
            let first = t.select::<i32, String>(1)?;
            let direct = t.select_direct::<i32, String>(first.link_to_value().unwrap())?;
            assert_eq!(direct.value()?, first.value()?);
            println!(
                "parent {} {} {}",
                hex(row.key.as_ref().unwrap()),
                row.value()?.unwrap().len(),
                hex(&row.get_value_part(64, 3)?.unwrap())
            );
            println!(
                "outer {} {} {} {} {}",
                t.count(),
                first.value()?.unwrap(),
                t.select::<i32, String>(2)?.value()?.unwrap_or("-".into()),
                other.select::<i32, String>(9)?.value()?.unwrap(),
                grown.count()
            );
            let rows = deep
                .scan::<i32, String>(Scan::default())
                .map(|r| {
                    let r = r?;
                    Ok(format!("{}={}", r.key.unwrap(), r.value()?.unwrap()))
                })
                .collect::<Result<Vec<_>>>()?;
            println!("deep {}", rows.join(","));
        }
        _ => panic!("invalid mode"),
    }
    Ok(())
}
