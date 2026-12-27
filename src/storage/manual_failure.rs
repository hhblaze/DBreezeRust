//! Synchronous faults on this test thread only. No production hooks.
use crate::{
    Configuration, Result,
    liana_trie::{LTrie, Transactable},
    storage::{Net8StorageLayer, Storage, StorageLayer, TrieSettings},
    utils::FieldError,
};
use std::{cell::Cell, io, path::PathBuf};

#[derive(Default, Copy, Clone)]
struct Fault {
    interrupt: Option<&'static str>,
    writes: usize,
    flushes: usize,
}
thread_local! {
    static FAULT: Cell<Fault> = Cell::default();
}
pub(super) fn check(point: &'static str) -> Result<()> {
    FAULT.with(|slot| {
        let mut fault = slot.get();
        match point {
            "written" => fault.writes += 1,
            "flushed" => fault.flushes += 1,
            _ => {}
        }
        let fail = fault.interrupt == Some(point);
        if fail {
            fault.interrupt = None;
        }
        slot.set(fault);
        if fail {
            Err(io::Error::other(point))
        } else {
            Ok(())
        }
    })
}

fn arm(point: &'static str) {
    FAULT.set(Fault {
        interrupt: Some(point),
        ..Fault::default()
    });
}

fn rejected<T>(result: Result<T>) {
    let err = result.err().expect("phase violation must fail");
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
}

fn exercise<S: Storage>(open: impl Fn() -> Result<S>, failure: &'static str) -> Result<()> {
    let mut tree = LTrie::new(open()?)?;
    tree.add(&[1], Some(&[11]), false)?;
    tree.commit()?;
    let version = tree.dt_table_fixed;
    tree.add(&[1], Some(&[22]), false)?;
    arm("prepared");
    assert_eq!(tree.itr_commit().unwrap_err().to_string(), "prepared");
    rejected(tree.itr_commit_finished());
    rejected(tree.itr_commit());
    rejected(tree.single_commit());
    rejected(tree.add(&[2], Some(&[44]), false));
    assert_eq!(tree.dt_table_fixed, version);
    tree.single_rollback()?;
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![11]));
    assert_eq!(tree.get_key(&[1], false, false)?.value, Some(vec![11]));

    tree.add(&[1], Some(&[33]), false)?;
    tree.add(&[2], Some(&[42]), false)?;
    tree.itr_commit()?;
    let version = tree.dt_table_fixed;
    let link = tree.draft_root().link_to_zero_node().to_vec();
    arm(failure);
    assert_eq!(tree.itr_commit_finished().unwrap_err().to_string(), failure);
    rejected(tree.single_rollback());
    rejected(tree.itr_rollback());
    rejected(tree.transaction_is_finished(7));
    rejected(tree.single_commit());
    rejected(tree.itr_commit());
    rejected(tree.add(&[3], Some(&[44]), false));
    rejected(tree.remove_all(true));
    assert_eq!(tree.dt_table_fixed, version);
    assert_eq!(tree.count(true), 1);
    assert_eq!(tree.draft_root().link_to_zero_node(), link);
    tree.itr_commit_finished()?;
    let published = tree.dt_table_fixed;
    assert_ne!(published, version);
    tree.itr_commit_finished()?;
    assert_eq!(tree.dt_table_fixed, published);
    let observed = FAULT.get();
    assert_eq!(observed.writes, 2);
    assert_eq!(observed.flushes, if failure == "written" { 1 } else { 2 });
    assert_eq!(tree.get_trie_read_node().link_to_zero_node(), link);
    assert_eq!(tree.get_key(&[1], true, false)?.value, Some(vec![33]));
    drop(tree);

    let reopened = LTrie::new(open()?)?;
    assert_eq!(reopened.count(true), 2);
    assert_eq!(reopened.get_key(&[1], true, false)?.value, Some(vec![33]));
    assert_eq!(reopened.get_key(&[2], true, false)?.value, Some(vec![42]));
    Ok(())
}

#[test]
fn rollback_interrupted_prepare_and_retry_only_the_zero_marker() -> Result<()> {
    let root = PathBuf::from(".artifacts/test").join(format!(
        "manual-order-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for failure in ["written", "flushed"] {
        let folder = root.join(failure);
        let config = Configuration {
            folder: Some(folder.clone()),
            ..Default::default()
        };
        exercise(
            || {
                StorageLayer::new(
                    folder.join("10000001"),
                    TrieSettings::default(),
                    config.clone(),
                )
            },
            failure,
        )?;
        exercise(
            || {
                Net8StorageLayer::new(
                    folder.join("10000002"),
                    Some(TrieSettings::default()),
                    Some(config.clone()),
                )
            },
            failure,
        )?;
    }
    Ok(())
}
