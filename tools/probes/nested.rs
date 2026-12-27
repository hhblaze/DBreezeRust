use dbreeze::{DBreezeEngine, Result};

const TABLE: &str = "nested-lifecycle";
const ORIGINAL: [u8; 2] = [0x71, 0x10];
const MOVED: [u8; 2] = [0x71, 0x20];

fn check(db: &DBreezeEngine, mode: &str) -> Result<()> {
    let tx = db.get_transaction()?;
    assert_eq!(tx.verify_table(TABLE)?, 2);
    assert_eq!(tx.select::<_, u8>(TABLE, [1])?.value()?, Some(0xa1));
    let early = mode == "early";
    let safe = mode == "safe";
    let (active, absent) = if early {
        (MOVED, ORIGINAL)
    } else {
        (ORIGINAL, MOVED)
    };
    assert!(!tx.select::<_, Vec<u8>>(TABLE, absent)?.exists());
    let parent = tx.select_table(TABLE, active, 0)?;
    let first = if early {
        11
    } else if safe {
        12
    } else {
        10
    };
    for (key, value) in [
        (1, Some(first)),
        (2, (!early).then_some(20)),
        (3, early.then_some(30)),
        (7, safe.then_some(70)),
    ] {
        let row = parent.select_row::<_, u8>([key])?;
        assert_eq!(row.exists(), value.is_some());
        assert_eq!(row.value()?, value);
    }
    let deep = parent.get_table([4], 7)?;
    assert_eq!(deep.select::<u8>([5])?, Some(if safe { 55 } else { 50 }));
    assert_eq!(deep.select::<u8>([6])?, early.then_some(60));
    Ok(())
}

pub fn run(db: &DBreezeEngine, action: &str) -> Result<()> {
    if let Some(mode) = action.strip_prefix("verify-") {
        return check(db, mode);
    }
    if action != "create" {
        check(db, "base")?;
    }
    let mut tx = db.get_transaction()?;
    let mode = match action {
        "create" => {
            tx.insert(TABLE, [1], [0xa1])?;
            let mut parent = tx.insert_table(TABLE, ORIGINAL, 0)?;
            parent.insert([1], [10])?;
            parent.insert([2], [20])?;
            parent.get_table([4], 7)?.insert([5], [50])?;
            "base"
        }
        "write-early" => {
            {
                let mut parent = tx.insert_table(TABLE, ORIGINAL, 0)?;
                parent.insert([1], [11])?;
                assert!(parent.remove_key([2])?);
                parent.insert([3], [30])?;
                parent.get_table([4], 7)?.insert([6], [60])?;
            }
            assert!(tx.change_key(TABLE, ORIGINAL, MOVED)?.is_some());
            "early"
        }
        "write-safe" | "write-multi" => {
            tx.insert_table(TABLE, ORIGINAL, 0)?.insert([7], [70])?;
            // Mutable nested handles borrow their transaction. Reopen the
            // same path after commit instead of retaining a stale borrow.
            if action == "write-multi" {
                tx.commit()?;
            }
            let mut parent = tx.insert_table(TABLE, ORIGINAL, 0)?;
            parent.insert([1], [12])?;
            parent.get_table([4], 7)?.insert([5], [55])?;
            "safe"
        }
        _ => panic!("invalid lifecycle action"),
    };
    tx.commit()?;
    drop(tx);
    check(db, mode)
}
