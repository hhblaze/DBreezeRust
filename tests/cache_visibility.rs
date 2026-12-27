//! Stop the writer at known publication boundaries. Each thread keeps the
//! same transaction across changes so that a cache hit must obey the scope.
use dbreeze::{CacheOptions, Configuration, DBreezeEngine, Result, Row, Scan, Transaction};
use std::{sync::mpsc, thread, time::Duration};

const LENGTHS: [usize; 16] = [
    0, 1, 16, 17, 256, 308, 309, 310, 319, 320, 321, 4095, 4096, 4097, 8195, 65541,
];
const TIMEOUT: Duration = Duration::from_secs(30);
#[derive(Clone, Copy, PartialEq)]
enum Decision {
    Rollback,
    Commit,
    Drop,
}
const STEPS: [(u8, Decision); 5] = [
    (1, Decision::Rollback),
    (2, Decision::Commit),
    (3, Decision::Drop),
    (4, Decision::Commit),
    (5, Decision::Commit),
];

fn data(key: u32, v: u8) -> Vec<u8> {
    let len = LENGTHS[key as usize % LENGTHS.len()];
    let mut b = vec![v ^ key as u8; len];
    for i in (0..len).step_by(257) {
        b[i] ^= (i / 257) as u8;
    }
    b
}

fn write(tx: &mut Transaction<'_>, name: &str, version: u8) -> Result<()> {
    for key in 0..LENGTHS.len() as u32 {
        tx.insert(name, key, data(key, version))?;
    }
    tx.insert(
        name,
        16_u32,
        if version % 2 == 0 {
            None
        } else {
            Some(vec![version; 256])
        },
    )?;
    if version != 0 {
        tx.remove_key(name, 100_u32)?;
    }
    tx.insert(name, 100_u32, vec![version; 256])?;
    if version % 2 == 0 {
        tx.remove_key(name, 101_u32)?;
    } else {
        tx.insert(name, 101_u32, vec![version; 256])?;
    }
    Ok(())
}

fn verify(row: &Row<'_, u32, Vec<u8>>, v: u8) -> Result<()> {
    let key = row.key;
    assert_eq!(
        row.exists(),
        key != 101 || v % 2 == 1,
        "key={key} version={v}"
    );
    let value = match key {
        16 | 101 if v % 2 == 0 => None,
        16 | 100 | 101 => Some(vec![v; 256]),
        _ => Some(data(key, v)),
    };
    assert!(
        row.value_bytes()? == value.as_deref(),
        "key={key} version={v}"
    );
    Ok(())
}

fn verify_scan<'a>(
    mut rows: impl Iterator<Item = Result<Row<'a, u32, Vec<u8>>>>,
    v: u8,
) -> Result<()> {
    for key in (0..=16_u32).chain(100..=100 + u32::from(v % 2)) {
        let row = rows.next().unwrap()?;
        assert_eq!(row.key, key);
        verify(&row, v)?;
    }
    assert!(rows.next().is_none());
    Ok(())
}

fn observe(
    db: &DBreezeEngine,
    mode: usize,
    ready: mpsc::Sender<()>,
    go: mpsc::Receiver<()>,
) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.read_visibility_scope_modifier_generate_new_table_for_read = mode & 1 != 0;
    tx.read_visibility_scope_modifier_dirty_read = mode & 2 != 0;
    let mut committed = 0;
    let oldest = tx.select::<_, Vec<u8>>("hot", 15_u32)?.pin_snapshot();
    for (next, outcome) in STEPS {
        let held = tx.select::<_, Vec<u8>>("hot", 4_u32)?;
        verify(&held, committed)?;
        let removed = tx.select::<_, Vec<u8>>("hot", 100_u32)?;
        let replacement = tx.select::<_, Vec<u8>>("hot", 101_u32)?;
        let old_scan = tx.scan("hot", Scan::default().committed().pin_snapshot().eager())?;
        let live = tx.select::<_, Vec<u8>>("hot", 4_u32)?;
        assert_eq!(
            live.get_value_part(7, 11)?,
            Some(data(4, committed)[7..18].to_vec())
        );
        assert!(!live.is_value_loaded());
        let pinned = tx
            .select_committed::<_, Vec<u8>>("hot", 4_u32)?
            .pin_snapshot();
        ready.send(()).unwrap();
        go.recv_timeout(TIMEOUT).unwrap();

        let scoped = if mode == 3 { next } else { committed };
        for key in (0..=16_u32).chain([100, 101]) {
            verify(&tx.select("hot", key)?, committed)?;
            verify(&tx.select_with_read_visibility_scope("hot", key)?, scoped)?;
            verify(&tx.select_committed("hot", key)?, committed)?;
            // Same keys, lengths and initially identical physical addresses.
            if key < 16 {
                verify(&tx.select("other", key)?, 90)?;
            }
        }
        verify_scan(
            tx.scan("hot", Scan::default().committed().eager())?,
            committed,
        )?;
        let selected = tx
            .select_with_read_visibility_scope::<_, Vec<u8>>("hot", 4_u32)?
            .pin_snapshot();
        let pending = tx.scan("hot", Scan::default().with_read_visibility_scope())?;
        let dirty = tx.scan(
            "hot",
            Scan::default().with_read_visibility_scope().pin_snapshot(),
        )?;
        let before = tx.select_committed::<_, Vec<u8>>("hot", 4_u32)?;
        ready.send(()).unwrap();
        go.recv_timeout(TIMEOUT).unwrap();
        let after = if outcome == Decision::Commit {
            next
        } else {
            committed
        };
        // No intervening lookup: the recent-record shortcut still holds
        // the bytes read before the decision, at the same address.
        verify(&before, after)?;
        assert_eq!(
            live.get_value_part(7, 11)?,
            Some(data(4, after)[7..18].to_vec())
        );
        assert_eq!(
            pinned.get_value_part(7, 11)?,
            Some(data(4, committed)[7..18].to_vec())
        );
        assert_eq!(
            tx.select::<_, Vec<u8>>("hot", 4_u32)?.link_to_value(),
            before.link_to_value()
        );
        verify(&live, after)?;
        verify(&held, committed)?;
        verify(&pinned, committed)?;
        verify(&selected, scoped)?;
        // A removed and reinserted key gets a new address. An existing row
        // follows the original address. A miss cannot turn into a hit.
        let new_row = tx.select::<_, Vec<u8>>("hot", 100_u32)?;
        assert_eq!(
            new_row.link_to_value() != removed.link_to_value(),
            outcome == Decision::Commit
        );
        verify(&removed, committed)?;
        verify(&replacement, committed)?;
        verify(&new_row, after)?;
        verify_scan(old_scan, committed)?;
        verify_scan(dirty, scoped)?;
        verify_scan(pending, after)?;
        for key in (0..=16_u32).rev().chain([100, 101]) {
            verify(&tx.select_with_read_visibility_scope("hot", key)?, after)?;
            verify(&tx.select("hot", key)?, after)?;
            verify(&tx.select_committed("hot", key)?, after)?;
        }
        committed = after;
    }
    verify(&oldest, 0)
}

#[test]
fn cached_select_distinguishes_committed_scoped_and_pinned_rows() -> Result<()> {
    for (disk, pages, nodes) in [
        (false, 0, 0),
        (true, 0, 0),
        (true, 0, 16),
        (true, 1, 1),
        (true, 1, 0),
        (true, 8192, 8192),
    ] {
        let path = std::path::PathBuf::from(".artifacts/test").join(format!(
            "scope-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = DBreezeEngine::with_cache(
            Configuration {
                folder: disk.then(|| path.clone()),
                ..Default::default()
            },
            CacheOptions {
                page_slots: pages,
                node_slots: nodes,
            },
        )?;
        {
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["hot", "other"])?;
            write(&mut tx, "hot", 0)?;
            write(&mut tx, "other", 90)?;
            tx.commit()?;
            assert_eq!(
                tx.select::<_, Vec<u8>>("hot", 4_u32)?.link_to_value(),
                tx.select::<_, Vec<u8>>("other", 4_u32)?.link_to_value()
            );
        }
        thread::scope(|s| -> Result<()> {
            let (send, ready) = mpsc::channel();
            let mut workers = Vec::new();
            let mut signals = Vec::new();
            for mode in 0..4 {
                let (wake, go) = mpsc::channel();
                let (send, db) = (send.clone(), &db);
                workers.push(s.spawn(move || observe(db, mode, send, go)));
                signals.push(wake);
            }
            drop(send);
            for (next, outcome) in STEPS {
                for _ in &signals {
                    ready.recv_timeout(TIMEOUT).unwrap();
                }
                {
                    let mut tx = db.get_transaction()?;
                    write(&mut tx, "hot", next)?;
                    for signal in &signals {
                        signal.send(()).unwrap();
                    }
                    for _ in &signals {
                        ready.recv_timeout(TIMEOUT).unwrap();
                    }
                    match outcome {
                        Decision::Commit => tx.commit()?,
                        Decision::Rollback => tx.rollback(),
                        Decision::Drop => (),
                    }
                }
                for signal in &signals {
                    signal.send(()).unwrap();
                }
            }
            for worker in workers {
                worker.join().unwrap()?;
            }
            Ok(())
        })?;
        drop(db);
        if disk {
            {
                let reopened = DBreezeEngine::open(&path)?;
                let tx = reopened.get_transaction()?;
                verify_scan(tx.scan("hot", Scan::default())?, 5)?;
                verify_scan(tx.scan("other", Scan::default())?, 90)?;
            }
            std::fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}
