//! A writer publishes groups while independent readers race the actual Commit.
//! tools/read-pressure.py runs the same test for longer and samples the process.
use dbreeze::{CacheOptions, Configuration, DBreezeEngine, Result, Row, Scan, Transaction};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const WIDTH: u32 = 100;
const READERS: u32 = 4;
const ABORT: u32 = 1 << 31;

fn batch(turn: u32, groups: u32) -> u32 {
    [1, 10, WIDTH][((turn - 1) / groups % 3) as usize]
}

// Each group is visited once per lap. The largest batch touches all
// keys every third lap. This is independent of the database under test.
fn version(turn: u32, key: u32, groups: u32) -> u32 {
    let first = key / WIDTH + 1;
    if first > turn || first > groups {
        return 0;
    }
    let mut last = turn - (turn - first) % groups;
    while key % WIDTH >= batch(last, groups) {
        if last <= groups {
            return 0;
        }
        last -= groups;
    }
    last
}

fn bytes(key: u32, turn: u32) -> [u8; 256] {
    let mut data = [0; 256];
    for (i, chunk) in data.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        chunk[..4].copy_from_slice(&turn.to_le_bytes());
        chunk[4..].copy_from_slice(&(key ^ i as u32).to_le_bytes());
    }
    data
}

fn check(row: &Row<'_, u32, Vec<u8>>, key: u32) -> Result<u32> {
    assert_eq!(row.key, key);
    let value = row.value_bytes()?.expect("missing key");
    Ok(check_payload(value, key))
}

fn check_payload(value: &[u8], key: u32) -> u32 {
    let turn = u32::from_le_bytes(value[..4].try_into().unwrap());
    assert_eq!(turn & ABORT, 0, "uncommitted value at key {key}");
    assert_eq!(value, bytes(key, turn), "mixed payload at key {key}");
    turn
}

#[derive(Default)]
struct Progress {
    started: AtomicU32,
    done: AtomicU32,
    stop: AtomicBool,
}

struct Stop<'a>(&'a Progress);
impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.stop.store(true, SeqCst);
    }
}

fn read(
    db: &DBreezeEngine,
    state: &Progress,
    groups: u32,
    total: u32,
    id: u32,
    ready: mpsc::Sender<()>,
) -> Result<[u64; 3]> {
    let tx = db.get_transaction()?;
    let mut rng = 7331 + id;
    let mut stats = [0_u64; 3];
    while !state.stop.load(SeqCst) {
        let lo = state.done.load(SeqCst);
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let base = (lo % groups) * WIDTH;
        let key = match stats[0] % 4 {
            0 => base,
            1 => base + (rng >> 16) % WIDTH,
            _ => (rng >> 1) % total,
        };
        let seen = match (stats[0] + u64::from(id)) % 5 {
            0 => {
                let live = tx.select_live_value::<_, Vec<u8>>("t", key)?;
                let value = live.value_bytes()?.expect("missing live value");
                let seen = check_payload(value, key);
                assert_eq!(live.value_bytes()?, Some(value));
                seen
            }
            _ if total > groups * WIDTH => check(&tx.select("t", key)?, key)?,
            1 => check(&tx.select_committed("t", key)?, key)?,
            2 => check(&tx.select_with_read_visibility_scope("t", key)?, key)?,
            _ => check(&tx.select("t", key)?, key)?,
        };
        let hi = state.started.load(SeqCst);
        // A live lookup can linearize anywhere inside this interval.
        // A tag must also be a turn that actually wrote this exact key.
        assert_eq!(version(seen, key, groups), seen);
        assert!(
            (version(lo, key, groups)..=version(hi, key, groups)).contains(&seen),
            "key={key} seen={seen} interval={lo}..={hi}"
        );
        stats[0] += 1;
        stats[1] += u64::from(lo != state.done.load(SeqCst));
        if stats[0] % 128 == 1 {
            let scan = Scan::default()
                .committed()
                .pin_snapshot()
                .start(base, true)?;
            let mut rows = tx.scan("t", scan)?;
            let tag = check(&rows.next().unwrap()?, base)?;
            let hi = state.started.load(SeqCst);
            assert_eq!(version(tag, base, groups), tag);
            assert!((version(lo, base, groups)..=version(hi, base, groups)).contains(&tag));
            for i in 1..WIDTH {
                let expected = version(tag, base + i, groups);
                assert_eq!(check(&rows.next().unwrap()?, base + i)?, expected);
            }
            stats[2] += 1;
        }
        if stats[0] == 1 {
            ready.send(()).unwrap();
        }
    }
    Ok(stats)
}

fn verify(tx: &Transaction<'_>, turn: u32, groups: u32, total: u32, exchanged: bool) -> Result<()> {
    let mut rows = tx.scan("t", Scan::default().pin_snapshot().backward().eager())?;
    for key in (0..total).rev() {
        let expected = if exchanged && key == total - 1 {
            turn + 1
        } else {
            version(turn, key, groups)
        };
        assert_eq!(check(&rows.next().unwrap()?, key)?, expected);
    }
    assert!(rows.next().is_none());
    Ok(())
}

// In the long Windows run the parent samples private bytes and working set
// while the worker is at a known lifetime boundary, then acknowledges.
fn sample(
    db: &DBreezeEngine,
    stage: &str,
    turn: u32,
    profile: bool,
    limit: CacheOptions,
) -> Result<()> {
    let usage = db.cache_usage()?;
    assert!(usage.pages <= limit.page_slots);
    assert!(usage.nodes <= limit.node_slots);
    if profile {
        println!(
            "SAMPLE {stage} {turn} {} {} {} {}",
            usage.pages, usage.page_bytes, usage.nodes, usage.edge_bytes
        );
        wait_for_parent()?;
    }
    Ok(())
}

fn wait_for_parent() -> Result<()> {
    let mut ack = String::new();
    std::io::stdin().read_line(&mut ack)?;
    assert_eq!(ack.trim(), "ok");
    Ok(())
}

fn private_dir() -> Result<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(".artifacts/test").join(format!(
        "pressure-{}-{:?}-{}",
        std::process::id(),
        thread::current().id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.parent().unwrap())?;
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

// Keep transactions short on the writer. Compare holding a transaction,
// an owned result, an ordinary Row (before and after reading it), and a pin.
#[test]
fn retaining_a_point_row_during_batched_rewrites() -> Result<()> {
    let mode = std::env::var("DBREEZE_PRESSURE_PROFILE").unwrap_or_default();
    let repeat = mode == "repeat";
    let profile = repeat || mode == "rows";
    let n: u32 = if profile { 262_144 } else { 512 };
    let batch = if profile { 4_096 } else { 256 };
    let dir = private_dir()?;
    let limit = CacheOptions {
        page_slots: 16,
        node_slots: 16,
    };
    let db = DBreezeEngine::with_cache(
        Configuration {
            folder: Some(dir.clone()),
            ..Default::default()
        },
        limit,
    )?;
    let update = |revision| -> Result<()> {
        for start in (0..n).step_by(batch as usize) {
            let mut writer = db.get_transaction()?;
            for key in start..start + batch {
                writer.insert("t", key, bytes(key, revision).as_slice())?;
            }
            writer.commit()?;
        }
        Ok(())
    };
    update(0)?;
    let key = n / 2;
    let rewrite = |kind, current| -> Result<()> {
        sample(&db, "before", current, profile, limit)?;
        let start = Instant::now();
        thread::scope(|s| s.spawn(|| update(current + 1)).join().unwrap())?;
        if profile {
            let ms = start.elapsed().as_millis();
            // Directory listings on Windows can report zero length until a
            // writer closes its handle. Check lifetime here, size in unit tests.
            println!("REWRITE {current} {} {ms}", temp_count(&dir)?);
        }
        sample(&db, kind, current, profile, limit)
    };
    let runs = if repeat { 10 } else { 5 };
    if repeat {
        let tx = db.get_transaction()?;
        let row = tx.select::<_, Vec<u8>>("t", key)?.pin_snapshot();
        for current in 0..runs {
            rewrite("retained", current)?;
            assert!(!row.is_value_loaded());
            assert_eq!(row.get_value_part(0, 8)?.unwrap(), &bytes(key, 0)[..8]);
            assert_eq!(check(&tx.select("t", key)?, key)?, current + 1);
        }
        assert_eq!(check(&row, key)?, 0);
        drop(row);
        assert_no_temp(&dir)?;
        sample(&db, "dropped", runs, profile, limit)?;
    } else {
        for (i, kind) in ["idle", "owned", "lazy", "loaded", "pin"]
            .into_iter()
            .enumerate()
        {
            let current = i as u32;
            let tx = db.get_transaction()?;
            let row = tx.select::<_, Vec<u8>>("t", key)?;
            let mut owned = None;
            let held = match kind {
                "idle" => {
                    drop(row);
                    None
                }
                "owned" => {
                    owned = row.value()?;
                    drop(row);
                    None
                }
                "lazy" => Some(row),
                "loaded" => {
                    assert_eq!(check(&row, key)?, current);
                    Some(row)
                }
                "pin" => Some(row.pin_snapshot()),
                _ => unreachable!(),
            };
            rewrite(kind, current)?;
            if let Some(row) = held {
                assert_eq!(check(&row, key)?, current + u32::from(kind == "lazy"));
            }
            if let Some(value) = owned {
                assert_eq!(value, bytes(key, current));
            }
            assert_eq!(check(&tx.select("t", key)?, key)?, current + 1);
            drop(tx);
            assert_no_temp(&dir)?;
            sample(&db, "dropped", current, profile, limit)?;
        }
    }
    drop(db);
    {
        let db = DBreezeEngine::open(&dir)?;
        let tx = db.get_transaction()?;
        let mut scan = tx.scan("t", Scan::default().eager())?;
        for k in 0..n {
            assert_eq!(check(&scan.next().unwrap()?, k)?, runs);
        }
        assert!(scan.next().is_none());
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

fn temp_count(dir: &std::path::Path) -> Result<usize> {
    let mut total = 0;
    for entry in std::fs::read_dir(dir)? {
        total += usize::from(entry?.file_name().to_string_lossy().ends_with(".tmp"));
    }
    Ok(total)
}

fn assert_no_temp(dir: &std::path::Path) -> Result<()> {
    assert_eq!(temp_count(dir)?, 0);
    Ok(())
}

const LARGE: usize = 2 * 1024 * 1024 + 19;

fn check_live_reads(db: &DBreezeEngine) -> Result<()> {
    {
        let mut writer = db.get_transaction()?;
        writer.insert("t", 1, 10i32)?;
        writer.insert_null("t", 2)?;
        writer.insert("t", 3, 30i32)?;
        writer.insert("t", 5, [1u8; 64])?;
        writer.commit()?;
        writer.insert("t", 1, 99i32)?;
        assert_eq!(
            writer.select_live_value::<_, i32>("t", 1)?.value()?,
            Some(10)
        );
        writer.rollback();
    }
    let mut tx = db.get_transaction()?;
    tx.values_lazy_loading_is_on = false;
    let eager = tx.select_live_value::<_, i32>("t", 1)?;
    assert!(eager.is_value_loaded());
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut writer = db.get_transaction()?;
            writer.insert("t", 1, 11i32)?;
            writer.commit()
        })
        .join()
        .unwrap()
    })?;
    assert_eq!(eager.value()?, Some(10));
    drop(eager);
    tx.values_lazy_loading_is_on = true;
    let lazy = tx.select_live_value::<_, i32>("t", 1)?;
    let null = tx.select_live_value::<_, i32>("t", 2)?;
    let deleted = tx.select_live_value::<_, i32>("t", 3)?;
    let absent = tx.select_live_value::<_, i32>("t", 4)?;
    let resized = tx.select_live_value::<_, Vec<u8>>("t", 5)?;
    let to_null = tx.select_live_value::<_, Vec<u8>>("t", 5)?;
    let original = tx.select::<_, Vec<u8>>("t", 5)?.link_to_value().unwrap();
    assert!(null.exists() && null.value()?.is_none() && null.is_value_loaded());
    assert!(!absent.exists());
    assert!(lazy.exists() && !lazy.is_value_loaded());
    for (revision, commit) in [(12, false), (13, true), (14, true)] {
        thread::scope(|s| -> Result<()> {
            let (send, ready) = mpsc::channel();
            let (resume, next) = mpsc::channel();
            let worker = s.spawn(move || -> Result<()> {
                let mut writer = db.get_transaction()?;
                writer.insert("t", 1, revision)?;
                writer.insert("t", 2, 20i32)?;
                assert!(writer.remove_key("t", 3)?);
                writer.insert("t", 3, 300i32)?;
                writer.insert("t", 4, 40i32)?;
                let address = if revision < 14 {
                    writer.insert("t", 5, [2u8; 12])?.pointer
                } else {
                    writer.insert_null("t", 5)?
                };
                assert_eq!(address, original);
                send.send(()).unwrap();
                next.recv_timeout(Duration::from_secs(10)).unwrap();
                if commit {
                    writer.commit()?;
                } else {
                    writer.rollback();
                }
                Ok(())
            });
            ready.recv_timeout(Duration::from_secs(10)).unwrap();
            let expected = if revision == 14 { 13 } else { 11 };
            assert_eq!(
                tx.select_live_value::<_, i32>("t", 1)?.value()?,
                Some(expected)
            );
            resume.send(()).unwrap();
            worker.join().unwrap()
        })?;
        if commit {
            // Fill the transaction cache at the original address with a
            // different header before reading the old, still lazy handles.
            let current = tx.select::<_, Vec<u8>>("t", 5)?;
            assert_eq!(current.link_to_value(), Some(original));
            if revision == 13 {
                assert_eq!(resized.value()?, Some(vec![2; 12]));
            } else {
                assert_eq!(to_null.value()?, None);
                assert!(to_null.is_value_loaded());
                assert_eq!(resized.value()?, Some(vec![2; 12]));
            }
            assert_eq!(lazy.value()?, Some(13));
            assert!(lazy.is_value_loaded());
            assert_eq!(
                tx.select_live_value::<_, i32>("t", 1)?.value()?,
                Some(revision)
            );
        } else {
            assert_eq!(tx.select_live_value::<_, i32>("t", 1)?.value()?, Some(11));
        }
    }
    assert_eq!(deleted.value()?, Some(30));
    assert_eq!(null.value()?, None);
    assert_eq!(absent.value()?, None);
    assert_eq!(tx.select_live_value::<_, i32>("t", 3)?.value()?, Some(300));
    assert_eq!(tx.select_live_value::<_, i32>("t", 4)?.value()?, Some(40));
    Ok(())
}

#[test]
fn live_values_resolve_the_original_address_once() -> Result<()> {
    check_live_reads(&DBreezeEngine::memory()?)?;
    let dir = private_dir()?;
    check_live_reads(&DBreezeEngine::open(&dir)?)?;
    std::fs::remove_dir_all(dir)
}

#[test]
fn committed_point_rows_and_misses_do_not_retain_overwritten_pages() -> Result<()> {
    let dir = private_dir()?;
    let db = DBreezeEngine::open(&dir)?;
    {
        let mut writer = db.get_transaction()?;
        writer.insert("t", 1, vec![1u8; LARGE])?;
        writer.insert("t", 2, 10i32)?;
        writer.insert_table("t", 3, 0)?.insert(1, 20i32)?;
        writer.commit()?;
    }
    let tx = db.get_transaction()?;
    let loaded = tx.select_live_value::<_, i32>("t", 2)?;
    assert_eq!(loaded.value()?, Some(10));
    let lazy = tx.select_live_value::<_, i32>("t", 2)?;
    let ordinary = tx.select::<_, i32>("t", 2)?;
    let cached = tx.select::<_, i32>("t", 2)?;
    assert_eq!(cached.value()?, Some(10));
    let committed = tx.select_committed::<_, i32>("t", 2)?;
    let scoped = tx.select_with_read_visibility_scope::<_, i32>("t", 2)?;
    let late = tx.select::<_, Vec<u8>>("t", 1)?;
    let miss = tx.select::<_, Vec<u8>>("t", 4)?;
    let nested_miss = tx.select_table("t", 3, 0)?.select_row::<_, i32>(2)?;
    let empty = miss.get_table(0)?;
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut writer = db.get_transaction()?;
            writer.insert("t", 1, vec![2u8; LARGE])?;
            writer.insert("t", 2, 11i32)?;
            writer.insert("t", 4, 12i32)?;
            writer.commit()
        })
        .join()
        .unwrap()
    })?;
    assert_no_temp(&dir)?;
    for row in [ordinary, committed, scoped] {
        assert_eq!(row.value()?, Some(11));
    }
    assert_eq!(cached.value()?, Some(10));
    assert_eq!(
        cached.get_value_part(0, 4)?,
        cached.value_bytes()?.map(<[u8]>::to_vec)
    );
    assert_eq!(
        late.pin_snapshot().value().unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    assert_eq!(lazy.value()?, Some(11));
    assert_eq!(loaded.value()?, Some(10));
    assert!(!nested_miss.exists());
    assert!(!miss.exists());
    assert_eq!(miss.key, 4);
    assert_eq!(miss.link_to_value(), None);
    assert_eq!(miss.get_value_part(0, 1)?, None);
    assert_eq!(miss.get_data_block(0)?, None);
    assert!(miss.object_get::<i32>()?.is_none());
    assert_eq!(miss.pin_snapshot().value()?, None);
    assert_eq!(empty.count(), 0);
    assert_eq!(empty.select::<i32>(1)?, None);
    drop((empty, nested_miss, lazy, loaded, cached));
    drop(tx);
    drop(db);
    std::fs::remove_dir_all(dir)
}

#[test]
fn live_row_outlasts_name_cache_eviction_and_an_unrelated_publication() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let names = (0..12).map(|k| format!("name{k}")).collect::<Vec<_>>();
    let long = "long".repeat(75);
    for name in names.iter().chain([&long]) {
        let mut tx = db.get_transaction()?;
        tx.insert(name, 1, 10i32)?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let held = tx.select::<_, i32>(&names[0], 1)?;
    let uncached = tx.select::<_, i32>(&long, 1)?;
    for name in &names[1..] {
        assert_eq!(tx.select::<_, i32>(name, 1)?.value()?, Some(10));
    }
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut writer = db.get_transaction()?;
            writer.insert(&names[1], 1, 22i32)?;
            writer.commit()
        })
        .join()
        .unwrap()
    })?;
    // The global epoch changed, the selected table did not.
    let saved = held.pin_snapshot();
    thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            for name in [&names[0], &long] {
                let mut writer = db.get_transaction()?;
                writer.insert(name, 1, 33i32)?;
                assert_eq!(
                    writer.select_snapshot::<_, i32>(name, 1)?.value()?,
                    Some(33)
                );
                assert_eq!(
                    writer.select_committed::<_, i32>(name, 1)?.value()?,
                    Some(10)
                );
                writer.commit()?;
            }
            Ok(())
        })
        .join()
        .unwrap()
    })?;
    assert_eq!(saved.value()?, Some(10));
    assert_eq!(uncached.value()?, Some(33));
    Ok(())
}

#[test]
fn growing_a_parent_preserves_the_original_link_and_updates_the_new_slot() -> Result<()> {
    let dir = private_dir()?;
    let db = DBreezeEngine::open(&dir)?;
    {
        let mut seed = db.get_transaction()?;
        seed.insert_table("t", 7, 0)?.insert(1, 1)?;
        seed.commit()?;
    }
    let read = db.get_transaction()?;
    let parent = read.select::<_, Vec<u8>>("t", 7)?;
    let ptr = parent.link_to_value().unwrap();
    let header = parent.get_value_part(0, 64)?.unwrap();
    for commit in [false, true] {
        thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut writer = db.get_transaction()?;
                writer.insert_table("t", 7, 0)?.insert(2, 2)?;
                writer.insert_table("t", 7, 1)?.insert(3, 3)?;
                if commit {
                    writer.commit()?;
                } else {
                    writer.rollback();
                }
                Ok(())
            })
            .join()
            .unwrap()
        })?;
        let new = read.select::<_, Vec<u8>>("t", 7)?;
        assert_eq!(new.link_to_value() != Some(ptr), commit);
        assert_eq!(parent.get_value_part(0, 64)?.as_ref(), Some(&header));
        assert_eq!(parent.get_table(0)?.count(), 1);
        assert_eq!(new.get_table(0)?.count(), if commit { 2 } else { 1 });
        assert_eq!(new.get_table(1)?.select::<i32>(3)?, commit.then_some(3));
    }
    drop(parent);
    drop(read);
    drop(db);
    {
        let db = DBreezeEngine::open(&dir)?;
        let read = db.get_transaction()?;
        assert_eq!(
            read.select_direct::<i32, Vec<u8>>("t", ptr)?.value()?,
            Some(header)
        );
        assert_eq!(read.select_table("t", 7, 0)?.select::<i32>(2)?, Some(2));
    }
    std::fs::remove_dir_all(dir)
}

#[test]
fn snapshot_lookup_reads_original_nested_table_and_block_after_large_rewrites() -> Result<()> {
    let dir = private_dir()?;
    let db = DBreezeEngine::open(&dir)?;
    let address = {
        let mut writer = db.get_transaction()?;
        writer.insert_table("t", 1, 0)?.insert(1, 101)?;
        let address = writer.insert_data_block("t", vec![1u8; LARGE])?;
        writer.insert("t", 2, address)?;
        writer.commit()?;
        address
    };
    let tx = db.get_transaction()?;
    let parent = tx.select_snapshot::<_, Vec<u8>>("t", 1)?;
    let saved = tx.select_snapshot::<_, Vec<u8>>("t", 2)?;
    let late = tx.select::<_, Vec<u8>>("t", 1)?;
    let descriptor = tx.select::<_, Vec<u8>>("t", 2)?;
    assert_eq!(descriptor.value()?.unwrap().len(), 16);
    for rev in 2u8..=4 {
        thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut writer = db.get_transaction()?;
                writer
                    .insert_table("t", 1, 0)?
                    .insert(1, 100 + i32::from(rev))?;
                assert_eq!(
                    writer.update_data_block("t", address, vec![rev; LARGE])?,
                    address
                );
                writer.commit()
            })
            .join()
            .unwrap()
        })?;
        assert_eq!(tx.select_data_block("t", address)?, vec![rev; LARGE]);
        assert_eq!(descriptor.get_data_block(0)?, Some(vec![rev; LARGE]));
    }
    // The snapshots were captured during lookup. Their first read is delayed.
    let child = parent.get_table(0)?;
    assert!(late.pin_snapshot().get_table(0).is_err());
    assert_eq!(child.select::<i32>(1)?, Some(101));
    let live = tx.select::<_, Vec<u8>>("t", 1)?;
    assert_eq!(live.get_table(0)?.select::<i32>(1)?, Some(104));
    assert_eq!(saved.get_data_block(0)?, Some(vec![1; LARGE]));
    let expired = descriptor.pin_snapshot();
    assert_eq!(expired.value()?.unwrap(), address);
    assert!(expired.get_data_block(0).is_err());
    assert_eq!(child.select::<i32>(1)?, Some(101));
    drop((child, live, parent, saved, expired));
    assert_no_temp(&dir)?;
    drop(tx);
    drop(db);
    std::fs::remove_dir_all(dir)
}

#[cfg(feature = "crash-tests")]
#[test]
fn history_file_is_disposable_across_interrupted_commit() -> Result<()> {
    const CHILD: &str = "DBREEZE_HISTORY_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        let db = DBreezeEngine::open(path)?;
        let reader = db.get_transaction()?;
        let held = reader.select::<_, Vec<u8>>("t", 1)?.pin_snapshot();
        thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut writer = db.get_transaction()?;
                writer.insert("t", 1, vec![9u8; LARGE])?;
                writer.commit()
            })
            .join()
            .unwrap()
        })?;
        drop(held);
        panic!("writer missed crash point");
    }
    for point in ["history.saved", "marker", "data", "finalized"] {
        let dir = private_dir()?;
        {
            let db = DBreezeEngine::open(&dir)?;
            let mut writer = db.get_transaction()?;
            writer.insert("t", 1, vec![7u8; LARGE])?;
            writer.commit()?;
        }
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "history_file_is_disposable_across_interrupted_commit",
            ])
            .env(CHILD, &dir)
            .env("DBREEZE_CRASH_AT", point)
            .status()?;
        assert_eq!(status.code(), Some(86), "{point}");
        assert_no_temp(&dir)?;
        {
            let db = DBreezeEngine::open(&dir)?;
            let tx = db.get_transaction()?;
            let expected = if point == "finalized" { 9 } else { 7 };
            assert_eq!(
                tx.select::<_, Vec<u8>>("t", 1)?.value()?,
                Some(vec![expected; LARGE]),
                "{point}"
            );
        }
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

// Keep only individual lazy rows, never an iterator or a cloned result set.
// Compare multiple pins of a single version with pins of distinct versions.
#[test]
fn one_row_keeps_a_version_across_whole_table_rewrites() -> Result<()> {
    let profile = std::env::var("DBREEZE_PRESSURE_PROFILE").as_deref() == Ok("retention");
    let n = if profile { 32_000 } else { 128 };
    let dir = private_dir()?;
    let limit = CacheOptions {
        page_slots: 16,
        node_slots: 16,
    };
    let db = DBreezeEngine::with_cache(
        Configuration {
            folder: Some(dir.clone()),
            ..Default::default()
        },
        limit,
    )?;
    let rewrite = |revision| -> Result<()> {
        let mut tx = db.get_transaction()?;
        for key in 0..n {
            tx.insert("t", key, bytes(key, revision).as_slice())?;
        }
        tx.commit()
    };
    rewrite(0)?;
    let tx = db.get_transaction()?;
    sample(&db, "baseline", 0, profile, limit)?;
    let mut held = Vec::new();
    for version in 0..4 {
        let key = n - 1 - version;
        held.push(tx.select::<_, Vec<u8>>("t", key)?.pin_snapshot());
        let extra = if version == 0 { 63 } else { 0 };
        let repeated = (0..extra)
            .map(|k| Ok(tx.select::<_, Vec<u8>>("t", k)?.pin_snapshot()))
            .collect::<Result<Vec<_>>>()?;
        thread::scope(|s| s.spawn(|| rewrite(version + 1)).join().unwrap())?;
        if version == 0 {
            sample(&db, "shared", 1, profile, limit)?;
            for row in repeated {
                assert_eq!(check(&row, row.key)?, 0);
            }
        }
        assert_eq!(check(&tx.select("t", key)?, key)?, version + 1);
        assert!(held.iter().all(|row| !row.is_value_loaded()));
        sample(&db, "distinct", version + 1, profile, limit)?;
    }
    for version in (0..4).rev() {
        let row = held.pop().unwrap();
        assert_eq!(check(&row, n - 1 - version)?, version);
        drop(row);
        sample(&db, "drop", version, profile, limit)?;
    }
    drop(tx);
    drop(db);
    let db = DBreezeEngine::open(&dir)?;
    {
        let tx = db.get_transaction()?;
        let mut scan = tx.scan("t", Scan::default().eager())?;
        for key in 0..n {
            assert_eq!(check(&scan.next().unwrap()?, key)?, 4);
        }
        assert!(scan.next().is_none());
    }
    drop(db);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn committed_select_under_publication_pressure() -> Result<()> {
    let mode = std::env::var("DBREEZE_PRESSURE_PROFILE").unwrap_or_default();
    let profile = matches!(mode.as_str(), "write-heavy" | "read-heavy");
    let heavy = mode == "read-heavy";
    let (groups, rounds) = if heavy {
        (200, 1)
    } else if profile {
        (1400, 5)
    } else {
        (4, 2)
    };
    let total = if heavy { 1_000_000 } else { groups * WIDTH };
    let dir = private_dir()?;
    let limit = CacheOptions::default();
    let db = DBreezeEngine::with_cache(
        Configuration {
            folder: Some(dir.clone()),
            ..Default::default()
        },
        limit,
    )?;
    {
        let mut seed = db.get_transaction()?;
        for key in 0..total {
            seed.insert("t", key, bytes(key, 0).as_slice())?;
        }
        seed.commit()?;
    }
    let state = Progress::default();
    sample(&db, "initial", 0, profile, limit)?;
    for round in 0..rounds {
        let from = round * 3 * groups;
        let until = from + 3 * groups;
        state.stop.store(false, SeqCst);
        let tx = db.get_transaction()?;
        let old = if round == 0 || round + 1 == rounds {
            Some(tx.scan("t", Scan::default().pin_snapshot())?)
        } else {
            None
        };
        let started = Instant::now();
        let stats = thread::scope(|s| -> Result<_> {
            let (send, ready) = mpsc::channel();
            let workers: Vec<_> = (0..READERS)
                .map(|id| {
                    let (state, db, send) = (&state, &db, send.clone());
                    s.spawn(move || read(db, state, groups, total, id, send))
                })
                .collect();
            drop(send);
            let _stop = Stop(&state);
            for _ in 0..READERS {
                ready.recv_timeout(Duration::from_secs(30)).unwrap();
            }
            s.spawn(|| -> Result<()> {
                let mut writer = db.get_transaction()?;
                for turn in from + 1..=until {
                    let base = ((turn - 1) % groups) * WIDTH;
                    let count = batch(turn, groups);
                    if turn % 4 == 0 {
                        for k in base..base + count {
                            writer.insert("t", k, bytes(k, turn | ABORT).as_slice())?;
                        }
                        writer.rollback();
                    }
                    for k in base..base + count {
                        writer.insert("t", k, bytes(k, turn).as_slice())?;
                    }
                    // Give readers time to hit the mapped preview and the
                    // recent-record cache repeatedly while a draft exists.
                    if heavy {
                        thread::sleep(Duration::from_millis(50));
                    }
                    state.started.store(turn, SeqCst);
                    writer.commit()?;
                    state.done.store(turn, SeqCst);
                }
                Ok(())
            })
            .join()
            .unwrap()?;
            state.stop.store(true, SeqCst);
            let mut sum = [0_u64; 3];
            for worker in workers {
                let counts = worker.join().unwrap()?;
                for i in 0..3 {
                    sum[i] += counts[i];
                }
            }
            Ok(sum)
        })?;
        println!(
            "READS {until} {} {} {} {}",
            stats[0],
            stats[1],
            stats[2],
            started.elapsed().as_millis()
        );
        if profile {
            assert!(stats[1] > 0);
        }
        sample(
            &db,
            if old.is_some() { "pinned" } else { "live" },
            until,
            profile,
            limit,
        )?;
        if let Some(mut rows) = old {
            for key in 0..total {
                assert_eq!(
                    check(&rows.next().unwrap()?, key)?,
                    version(from, key, groups)
                );
            }
            assert!(rows.next().is_none());
        }
        verify(&tx, until, groups, total, false)?;
        drop(tx);
        sample(&db, "released", until, profile, limit)?;
    }
    drop(db);
    if heavy {
        println!("EXCHANGE {}", dir.display());
        wait_for_parent()?;
    }
    {
        let db = DBreezeEngine::open(&dir)?;
        verify(
            &db.get_transaction()?,
            state.done.load(SeqCst),
            groups,
            total,
            heavy,
        )?;
        sample(&db, "reopened", state.done.load(SeqCst), profile, limit)?;
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
