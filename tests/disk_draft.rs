//! A private spill must not change row addresses, visibility or atomicity.
use dbreeze::{DBreezeEngine, Result};
use std::{fs, path::PathBuf, thread};

const MIB: usize = 1 << 20;

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(".artifacts/test").join(format!(
        "draft-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn direct_blocks_rollback_and_commit_without_a_second_file() -> Result<()> {
    let path = scratch("stream");
    let length = || fs::metadata(path.join("10000001")).map(|m| m.len());
    {
        let db = DBreezeEngine::open(&path)?;
        let mut tx = db.get_transaction()?;
        tx.insert("t", 0, [0u8])?;
        tx.commit()?;
        let base = length()?;
        for i in [1i32, 2, 3] {
            tx.insert("t", i, vec![i as u8; MIB - 11])?;
            tx.insert("t", i + 10, [5u8])?;
            assert_eq!(length()?, base + MIB as u64);
            assert!(
                fs::read_dir(&path)?.all(|e| !e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".tmp"))
            );
            assert_eq!(
                tx.select::<_, Vec<u8>>("t", i)?.value()?.unwrap(),
                vec![i as u8; MIB - 11]
            );
            if i == 1 {
                tx.rollback();
            } else if i == 2 {
                drop(tx);
                tx = db.get_transaction()?;
            } else {
                tx.commit()?;
                break;
            }
            assert_eq!(length()?, base);
            assert_eq!(tx.count("t")?, 1);
        }
    }
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.count("t")?, 3);
        assert_eq!(
            tx.select::<_, Vec<u8>>("t", 3)?.value()?.unwrap(),
            vec![3; MIB - 11]
        );
    }
    fs::remove_dir_all(path)
}

#[test]
fn direct_dirty_snapshot_survives_commit_or_reuse_of_cancelled_tail() -> Result<()> {
    for commit in [true, false] {
        let path = scratch("stream-pin");
        {
            let db = &DBreezeEngine::open(&path)?;
            let mut writer = db.get_transaction()?;
            writer.insert("t", 0i32, [8u8])?;
            writer.commit()?;
            let n = MIB / 2;
            writer.insert("t", 1i32, vec![1u8; n])?;
            writer.insert("t", 2i32, vec![2u8; n])?;
            writer.insert_part("t", 1i32, [10u8; 8], 4082)?;
            let (ready, wait) = std::sync::mpsc::channel();
            let (resume, go) = std::sync::mpsc::channel();
            thread::scope(|s| -> Result<()> {
                let reader = s.spawn(move || -> Result<()> {
                    let mut tx = db.get_transaction()?;
                    assert_eq!(tx.count("t")?, 1);
                    assert!(!tx.select::<_, Vec<u8>>("t", 1i32)?.exists());
                    tx.read_visibility_scope_modifier_generate_new_table_for_read = true;
                    tx.read_visibility_scope_modifier_dirty_read = true;
                    let first = tx.select_with_read_visibility_scope::<i32, Vec<u8>>("t", 1)?;
                    let second = tx.select_with_read_visibility_scope::<i32, Vec<u8>>("t", 2)?;
                    ready.send(()).unwrap();
                    go.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
                    let mut expected = vec![1u8; n];
                    expected[4082..4090].fill(10);
                    assert_eq!(first.value()?.unwrap(), expected);
                    assert_eq!(second.value()?.unwrap(), vec![2u8; n]);
                    Ok(())
                });
                wait.recv().unwrap();
                writer.insert_part("t", 1i32, [11u8; 8], 4082)?;
                writer.insert_part("t", 2i32, [12u8; 32], (n - 32) as u32)?;
                if commit {
                    writer.commit()?;
                } else {
                    writer.rollback();
                }
                writer.insert("t", 1i32, vec![3u8; n])?;
                writer.insert("t", 2i32, vec![4u8; n])?;
                writer.commit()?;
                resume.send(()).unwrap();
                reader.join().unwrap()
            })?;
        }
        {
            let db = DBreezeEngine::open(&path)?;
            let tx = db.get_transaction()?;
            assert_eq!(tx.count("t")?, 3);
            for i in [1i32, 2] {
                assert_eq!(
                    tx.select::<_, Vec<u8>>("t", i)?.value()?.unwrap(),
                    vec![i as u8 + 2; MIB / 2]
                );
            }
        }
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

#[test]
fn split_header_and_oversized_value_survive_patches_and_reopen() -> Result<()> {
    let path = scratch("boundary");
    let mut expected = vec![37u8; 3 * MIB + 71];
    let ptr;
    {
        let db = DBreezeEngine::open(&path)?;
        let mut tx = db.get_transaction()?;
        // A 7-byte header with a 4-byte key, followed by a header whose
        // first three bytes belong to the first full chunk.
        tx.insert("t", 1i32, vec![8u8; MIB - 14])?;
        ptr = tx.insert("t", 2i32, expected.as_slice())?.pointer;
        assert_eq!(u64::from_be_bytes(ptr), (64 + MIB - 3) as u64);
        for start in [0, MIB - 11, 2 * MIB - 11, 3 * MIB - 11] {
            let part = [start as u8; 19];
            let changed = tx.insert_part("t", 2i32, part, start as u32)?;
            assert!(changed.was_updated);
            assert_eq!(changed.pointer, ptr);
            expected[start..start + part.len()].copy_from_slice(&part);
        }
        assert_eq!(
            tx.select_direct::<i32, Vec<u8>>("t", ptr)?
                .value()?
                .unwrap(),
            expected
        );
        assert_eq!(
            tx.select::<i32, Vec<u8>>("t", 2)?.value()?.unwrap(),
            expected
        );
        tx.commit()?;
    }
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        assert_eq!(
            tx.select_direct::<i32, Vec<u8>>("t", ptr)?
                .value()?
                .unwrap(),
            expected
        );
        assert_eq!(
            tx.select::<i32, Vec<u8>>("t", 1)?.value()?.unwrap(),
            vec![8; MIB - 14]
        );
    }
    fs::remove_dir_all(path)
}

#[test]
fn spilled_snapshot_outlives_rewrite_rollback_and_next_commit() -> Result<()> {
    let path = scratch("pinned");
    {
        let db = &DBreezeEngine::open(&path)?;
        let mut writer = db.get_transaction()?;
        writer.insert("t", 0, [0u8])?;
        writer.commit()?;
        let length = || fs::metadata(path.join("10000001")).map(|m| m.len());
        let before = length()?;
        let len = 2 * MIB + 123;
        writer.insert("t", 1, vec![1u8; len])?;
        assert_eq!(before, length()?);
        let (ready, wait) = std::sync::mpsc::channel();
        let (resume, go) = std::sync::mpsc::channel();
        thread::scope(|s| -> Result<()> {
            let reader = s.spawn(move || -> Result<()> {
                let mut tx = db.get_transaction()?;
                assert_eq!(tx.count("t")?, 1);
                tx.read_visibility_scope_modifier_generate_new_table_for_read = true;
                tx.read_visibility_scope_modifier_dirty_read = true;
                let row = tx.select_with_read_visibility_scope::<i32, Vec<u8>>("t", 1)?;
                ready.send(()).unwrap();
                go.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
                assert_eq!(row.value()?.unwrap(), vec![1; len]);
                Ok(())
            });
            wait.recv().unwrap();
            writer.insert("t", 1, vec![2u8; len])?;
            assert_eq!(
                writer.select::<_, Vec<u8>>("t", 1)?.value()?.unwrap(),
                vec![2; len]
            );
            writer.rollback();
            assert_eq!(before, length()?);
            writer.insert("t", 1, vec![3u8; len])?;
            writer.commit()?;
            resume.send(()).unwrap();
            reader.join().unwrap()
        })?;
        writer.insert("t", 2, vec![4u8; len])?;
        // Drop the unfinished next cycle.
    }
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.count("t")?, 2);
        assert_eq!(
            tx.select::<_, Vec<u8>>("t", 1)?.value()?.unwrap(),
            vec![3; 2 * MIB + 123]
        );
    }
    assert!(
        fs::read_dir(&path)?.all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp"))
    );
    fs::remove_dir_all(path)
}

#[test]
fn two_spilled_tables_keep_one_decision() -> Result<()> {
    let path = scratch("pair");
    {
        let db = DBreezeEngine::open(&path)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["a", "b"])?;
        for i in 0..3 {
            for name in ["a", "b"] {
                tx.insert(name, i, vec![i as u8; MIB + 7])?;
                tx.insert(name, i + 100, vec![17u8; MIB + 7])?;
                assert!(tx.remove_key(name, i + 100)?);
            }
            if i == 1 {
                tx.rollback();
            } else {
                tx.commit()?;
            }
        }
    }
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        for name in ["a", "b"] {
            assert_eq!(tx.count(name)?, 2);
            for i in [0, 2] {
                assert_eq!(
                    tx.select::<_, Vec<u8>>(name, i)?.value()?.unwrap(),
                    vec![i as u8; MIB + 7]
                );
            }
        }
    }
    fs::remove_dir_all(path)
}

#[test]
fn cold_nodes_and_hot_nodes_publish_identical_file_bytes() -> Result<()> {
    let path = scratch("clock");
    let key = |n: u32| {
        let mut bytes = [0u8; 100];
        bytes[..4].copy_from_slice(&(n / 2).to_be_bytes());
        bytes[99] = (n % 2) as u8;
        bytes
    };
    for (name, budget) in [("cold", MIB), ("hot", 16 * MIB)] {
        let db = DBreezeEngine::open(path.join(name))?;
        assert_eq!(
            db.set_draft_node_budget(0).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        db.set_draft_node_budget(budget)?;
        let mut tx = db.get_transaction()?;
        for i in 0..1024u32 {
            tx.insert("t", key(i), i)?;
        }
        for i in (0..1024u32).step_by(7) {
            assert!(tx.remove_key("t", key(i))?);
            assert!(!tx.insert("t", key(i), i + 1)?.was_updated);
        }
        for i in 0..1024u32 {
            assert_eq!(
                tx.select::<_, u32>("t", key(i))?.value()?,
                Some(i + u32::from(i % 7 == 0))
            );
        }
        tx.commit()?;
        for i in 0..1024u32 {
            assert!(tx.remove_key("t", key(i))?);
        }
        assert_eq!(tx.count("t")?, 0);
        tx.rollback();
        assert_eq!(tx.count("t")?, 1024);
    }
    let bytes = |name| fs::read(path.join(name).join("10000001"));
    assert_eq!(bytes("hot")?, bytes("cold")?);
    fs::remove_dir_all(path)
}
