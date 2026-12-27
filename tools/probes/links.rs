//! Cross-read the producer's persisted addresses before and after a table transfer.
use dbreeze::{DBreezeEngine, Result};

const PARENT: [u8; 1] = [254];
const OLD: [u8; 1] = [255];
const APPENDED: [u8; 1] = [253];

fn key(id: usize) -> Vec<u8> {
    vec![(id + 1) as u8; [0, 1, 104, 105, 4096, 65535][id % 6]]
}

fn value(id: usize) -> Option<Vec<u8>> {
    if id % 6 == 0 {
        return None;
    }
    Some(vec![(id + 32) as u8; [0, 0, 1, 104, 8193, 65537][id % 6]])
}

pub fn run(db: &DBreezeEngine, action: &str, path: &std::path::Path) -> Result<()> {
    let mut tx = db.get_transaction()?;
    match action {
        "create" => {
            tx.synchronize_tables(&["t", "donor", "addresses"])?;
            tx.insert("t", OLD, OLD)?;
            let mut links = Vec::with_capacity(12);
            for id in 0..6 {
                links.push(tx.insert("donor", key(id), value(id))?.pointer);
            }
            {
                let mut child = tx.insert_table("donor", PARENT, 3)?;
                for id in 6..12 {
                    links.push(child.insert_or_skip(key(id), value(id), false)?.pointer);
                }
            }
            for (id, addr) in links.into_iter().enumerate() {
                tx.insert("addresses", id as i32, addr.to_vec())?;
            }
            tx.commit()?;
            let donor = db.scheme().get_physical_table_path("donor")?.unwrap();
            std::fs::write(
                path.with_extension("donor"),
                donor.file_name().unwrap().to_str().unwrap(),
            )?;
        }
        "commit" | "rollback" | "file-commit" | "file-rollback" => {
            tx.synchronize_tables(&["t", "donor"])?;
            let internal = !action.starts_with("file-");
            let file = std::path::absolute(path.with_extension("source"))?;
            let donor = if internal {
                "donor"
            } else {
                file.to_str().unwrap()
            };
            tx.restore_table_from_the_other_file_net8(Some("t"), Some(donor), internal)?;
            tx.insert("t", APPENDED, APPENDED)?;
            if matches!(action, "commit" | "file-commit") {
                tx.commit()?;
            } else {
                tx.rollback();
            }
        }
        "verify-base" | "verify-commit" | "verify-rollback" => {
            let before = action == "verify-base";
            let extra = action == "verify-commit";
            let name = if before { "donor" } else { "t" };
            for (marker, present) in [(OLD, before), (APPENDED, extra)] {
                let row = tx.select::<_, Vec<u8>>("t", marker)?;
                assert_eq!(row.exists(), present);
                if present {
                    assert_eq!(row.value_bytes()?, Some(marker.as_slice()));
                }
            }
            assert_eq!(tx.count(name)?, if extra { 8 } else { 7 });
            assert_eq!(tx.count("addresses")?, 12);
            for lazy in [false, true] {
                tx.values_lazy_loading_is_on = lazy;
                let mut child = tx.select_table(name, PARENT, 3)?;
                child.values_lazy_loading_is_on = lazy;
                assert_eq!(child.count(), 6);
                for id in 0..12 {
                    let addr = tx
                        .select::<_, Vec<u8>>("addresses", id as i32)?
                        .value()?
                        .unwrap();
                    assert_eq!(addr.len(), 8);
                    assert_eq!(&addr[..3], &[0; 3]);
                    let key = key(id);
                    let value = value(id);
                    let indexed = if id < 6 {
                        tx.select::<_, Vec<u8>>(name, key.clone())?
                    } else {
                        child.select_row::<_, Vec<u8>>(key.clone())?
                    };
                    assert_eq!(indexed.link_to_value().unwrap().as_slice(), addr.as_slice());
                    let start = addr.iter().position(|&b| b != 0).unwrap();
                    for mut input in [
                        addr.clone(),
                        addr[3..].to_vec(),
                        addr[start..].to_vec(),
                        [&[0; 3][..], &addr].concat(),
                    ] {
                        let hit = if id < 6 {
                            tx.select_direct_net8::<Vec<u8>, Vec<u8>>(name, Some(&input))?
                        } else {
                            child.select_direct_net8::<Vec<u8>, Vec<u8>>(Some(&input))?
                        }
                        .unwrap();
                        input.fill(0);
                        assert_eq!(&*hit.link_to_value, addr.as_slice());
                        assert_eq!(hit.row.key, key);
                        assert_eq!(hit.row.is_value_loaded(), id < 6 || !lazy);
                        assert_eq!(hit.row.value_bytes()?, value.as_deref());
                    }
                }
            }
        }
        _ => panic!("unknown stored link action"),
    }
    Ok(())
}
