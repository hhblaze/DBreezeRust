//! Cross-checks for the write path used by the Windows API comparison.
use dbreeze::{Configuration, DBreezeEngine, Result, Scan};
use std::path::PathBuf;
use std::sync::{Barrier, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn scratch(label: &str) -> PathBuf {
    PathBuf::from(".artifacts/test").join(format!(
        "insert-{label}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn both(label: &str, check: impl Fn(&DBreezeEngine) -> Result<()>) -> Result<()> {
    check(&DBreezeEngine::memory()?)?;
    let path = scratch(label);
    check(&DBreezeEngine::open(&path)?)?;
    std::fs::remove_dir_all(path)
}

#[test]
fn borrowed_insertions_preserve_custom_conversions_and_own_the_result() -> Result<()> {
    use dbreeze::{Encode, Key};
    struct Different;
    impl Encode for Different {
        fn encode(&self) -> Result<Vec<u8>> {
            panic!("full records require value or optional-key conversion")
        }
        fn encode_value(&self) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
    }
    impl Key for Different {
        fn encode_optional_key(&self) -> Result<Option<Vec<u8>>> {
            Ok(Some(vec![33]))
        }
    }
    let mut scratch = [0; 16];
    for v in [
        &i64::MIN as &dyn Encode,
        &u32::MAX,
        &-13_i16,
        &"hello",
        &[3_u8; 21],
        &vec![7u8; 1024],
    ] {
        assert_eq!(
            v.borrowed_bytes(&mut scratch).unwrap(),
            v.encode_value()?.unwrap()
        );
    }
    assert!(Some(1u32).borrowed_bytes(&mut scratch).is_none());
    both("borrowed", |db| {
        let mut tx = db.get_transaction()?;
        tx.insert("t", Different, Different)?;
        let mut key = vec![11u8; 55];
        let mut value = vec![22u8; 256];
        tx.insert("t", &key, value.as_slice())?;
        key.fill(0);
        value.fill(1);
        tx.insert("t", 10_i64, -1_i64)?;
        tx.commit()?;
        let null = tx.select::<_, Vec<u8>>("t", [33u8])?;
        assert!(null.exists());
        assert_eq!(null.value()?, None);
        assert_eq!(
            tx.select::<_, Vec<u8>>("t", [11u8; 55])?.value()?,
            Some(vec![22; 256])
        );
        assert_eq!(tx.select::<_, i64>("t", 10_i64)?.value()?, Some(-1));
        Ok(())
    })
}

#[test]
fn sibling_inserts_follow_splits_skips_clears_and_new_generations() -> Result<()> {
    let path = scratch("siblings");
    let mut expected = std::collections::BTreeMap::new();
    {
        let db = DBreezeEngine::open(&path)?;
        let mut tx = db.get_transaction()?;
        for cycle in 0..4u32 {
            if cycle == 1 {
                tx.technical_set_table_overwrite_is_not_allowed("t")?;
            }
            if cycle == 2 {
                tx.remove_all_keys("t")?;
                expected.clear();
            }
            for prefix in [0u8, 3, 255, 0] {
                for byte in (0u8..=255).step_by(2).chain((1u8..=255).rev().step_by(2)) {
                    let key = vec![prefix, 7, byte];
                    let v = cycle * 256 + byte as u32;
                    let old = expected.insert(key.clone(), v);
                    assert_eq!(tx.insert("t", &key, v)?.was_updated, old.is_some());
                    if byte == 64 {
                        for k in [vec![prefix, 7], vec![prefix, 7, 64, 1], vec![prefix]] {
                            let existed = expected.insert(k.clone(), v).is_some();
                            assert_eq!(tx.insert("t", &k, v)?.was_updated, existed);
                        }
                        assert!(tx.insert_or_skip("t", &key, u32::MAX, true)?.was_updated);
                    }
                    if byte == 129 {
                        assert!(tx.remove_key("t", &key)?);
                        assert!(!tx.insert("t", &key, v)?.was_updated);
                    }
                }
            }
            assert_eq!(tx.count("t")? as usize, expected.len());
            tx.commit()?;
            assert_eq!(tx.verify_table("t")? as usize, expected.len());
        }
    }
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        let rows = tx
            .select_forward::<Vec<u8>, u32>("t")?
            .map(|r| {
                let r = r?;
                let v = r.value()?.unwrap();
                Ok((r.key, v))
            })
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(rows, expected.into_iter().collect::<Vec<_>>());
    }
    std::fs::remove_dir_all(path)
}

// DBreeze.Net8.Tests/Program.cs: ReadRootRefreshesAfterRapidCommits.
#[test]
fn rapid_commits_refresh_the_same_reader_one_hundred_times() -> Result<()> {
    both("rapid", |db| {
        let key = [1u8];
        {
            let mut writer = db.get_transaction()?;
            writer.insert("versions", key, 0i32.to_le_bytes())?;
            writer.commit()?;
        }
        let reader = db.get_transaction()?;
        for version in 0i32..=100 {
            if version != 0 {
                thread::scope(|s| {
                    s.spawn(|| -> Result<()> {
                        let mut writer = db.get_transaction()?;
                        writer.insert("versions", key, version.to_le_bytes())?;
                        writer.commit()
                    })
                    .join()
                    .unwrap()
                })?;
            }
            assert_eq!(
                reader.select::<_, Vec<u8>>("versions", key)?.value()?,
                Some(version.to_le_bytes().to_vec())
            );
        }
        Ok(())
    })
}

// DBreeze.Net8.Tests/Program.cs: ReadVisibilityUsesCommittedNodeImages.
#[test]
fn committed_scan_keeps_the_old_keys_and_values_until_publication() -> Result<()> {
    both("visibility", |db| {
        {
            let mut seed = db.get_transaction()?;
            seed.insert("visibility", [1u8], [11u8])?;
            seed.insert("visibility", [2u8], [22u8])?;
            seed.commit()?;
        }
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["visibility"])?;
        let rows = |tx: &dbreeze::Transaction<'_>, scan| {
            tx.scan::<Vec<u8>, Vec<u8>>("visibility", scan)?
                .map(|r| {
                    let r = r?;
                    let v = r.value()?.unwrap();
                    Ok((r.key, v))
                })
                .collect::<Result<Vec<_>>>()
        };
        let original = vec![(vec![1], vec![11]), (vec![2], vec![22])];
        assert_eq!(rows(&tx, Scan::default().committed())?, original);
        assert!(tx.remove_key("visibility", [1u8])?);
        tx.insert("visibility", [3u8], [33u8])?;
        assert_eq!(
            rows(&tx, Scan::default())?,
            vec![(vec![2], vec![22]), (vec![3], vec![33])]
        );
        assert_eq!(rows(&tx, Scan::default().committed())?, original);
        tx.rollback();
        assert_eq!(rows(&tx, Scan::default())?, original);
        Ok(())
    })
}

// DBreeze.Net8.Tests/Program.cs: ParallelMultiTableCommitsRemainDurable.
#[test]
fn six_writers_commit_two_tables_each_and_reopen_all_rows() -> Result<()> {
    let path = scratch("journal");
    {
        let db = &DBreezeEngine::with_config(Configuration {
            folder: Some(path.clone()),
            notify_ahead_when_write_table_possible_deadlock: false,
            ..Default::default()
        })?;
        let start = &Barrier::new(6);
        thread::scope(|s| -> Result<()> {
            let jobs = (0..6)
                .map(|id: i32| {
                    s.spawn(move || -> Result<()> {
                        start.wait();
                        for i in 0..25i32 {
                            let mut tx = db.get_transaction()?;
                            for suffix in ["a", "b"] {
                                tx.insert(&format!("parallel-journal-{id}-{suffix}"), i, id)?;
                            }
                            tx.commit()?;
                        }
                        Ok(())
                    })
                })
                .collect::<Vec<_>>();
            for j in jobs {
                j.join().unwrap()?;
            }
            Ok(())
        })?;
    }
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        for id in 0..6i32 {
            for suffix in ["a", "b"] {
                let name = format!("parallel-journal-{id}-{suffix}");
                let rows = tx
                    .select_forward::<i32, i32>(&name)?
                    .collect::<Result<Vec<_>>>()?;
                assert_eq!(rows.len(), 25);
                for (i, r) in rows.iter().enumerate() {
                    assert_eq!((r.key, r.value()?), (i as i32, Some(id)));
                }
            }
        }
    }
    std::fs::remove_dir_all(path)
}

// All keys share the same upper bytes. Include the full key and version in every value.
fn payload(k: i64, v: u8) -> [u8; 256] {
    let mut p = [v; 256];
    p[..8].copy_from_slice(&k.to_be_bytes());
    p
}

#[test]
fn four_readers_check_every_byte_while_writer_inserts_updates_and_aborts() -> Result<()> {
    const N: i64 = 10_000;
    both("overlap", |db| {
        {
            let mut tx = db.get_transaction()?;
            for i in 0..N / 2 {
                let k = i * 2;
                tx.insert("data", k, payload(k, 1))?;
            }
            tx.commit()?;
        }
        for end in ["rollback", "drop", "commit"] {
            let mut tx = db.get_transaction()?;
            for i in 0..N {
                let k = (i * 7919) % N;
                let result = tx.insert("data", k, payload(k, 2))?;
                assert_eq!(result.was_updated, k % 2 == 0);
            }
            assert_eq!(tx.count("data")?, N as u64);
            // Readers keep their transactions open across the publication boundary.
            thread::scope(|s| -> Result<()> {
                let (ready, wait) = mpsc::channel();
                let mut jobs = Vec::new();
                for id in 0..4 {
                    let ready = ready.clone();
                    let (resume, go) = mpsc::channel();
                    let job = s.spawn(move || -> Result<()> {
                        let reader = db.get_transaction()?;
                        for after in [false, true] {
                            let published = after && end == "commit";
                            let n = if published { N } else { N / 2 };
                            assert_eq!(reader.count("data")?, n as u64);
                            for i in (id..N).step_by(4) {
                                let k = i * 7907 % N;
                                let row = reader.select::<_, Vec<u8>>("data", k)?;
                                let expected = if published {
                                    Some(payload(k, 2))
                                } else if k % 2 == 0 {
                                    Some(payload(k, 1))
                                } else {
                                    None
                                };
                                assert_eq!(row.exists(), expected.is_some());
                                assert_eq!(
                                    row.value()?.as_deref(),
                                    expected.as_ref().map(|x| x.as_slice())
                                );
                            }
                            if !after {
                                ready.send(()).unwrap();
                                go.recv_timeout(Duration::from_secs(30)).unwrap();
                            }
                        }
                        Ok(())
                    });
                    jobs.push((resume, job));
                }
                drop(ready);
                for _ in 0..4 {
                    wait.recv_timeout(Duration::from_secs(30)).unwrap();
                }
                match end {
                    "rollback" => tx.rollback(),
                    "commit" => tx.commit()?,
                    _ => {}
                }
                drop(tx);
                for (resume, _) in &jobs {
                    resume.send(()).unwrap();
                }
                for (_, job) in jobs {
                    job.join().unwrap()?;
                }
                Ok(())
            })?;
        }
        Ok(())
    })
}

#[test]
fn four_unsynchronized_writers_cannot_win_the_same_insert_if_absent() -> Result<()> {
    const N: i64 = 4096;
    both("winner", |db| {
        let start = &Barrier::new(4);
        let winners = thread::scope(|s| -> Result<Vec<_>> {
            let jobs = (0..4u8)
                .map(|id| {
                    s.spawn(move || -> Result<_> {
                        start.wait();
                        let mut tx = db.get_transaction()?;
                        let mut won = Vec::new();
                        // Deliberately rely on the automatic table reservation in insert_or_skip.
                        for i in 0..N {
                            let k = (i * 7919 + i64::from(id)) % N;
                            if !tx
                                .insert_or_skip("shared", k, payload(k, id), true)?
                                .was_updated
                            {
                                won.push((k, id));
                            }
                        }
                        tx.commit()?;
                        Ok(won)
                    })
                })
                .collect::<Vec<_>>();
            let mut all = Vec::new();
            for job in jobs {
                let won = job.join().unwrap()?;
                assert!(won.is_empty() || won.len() == N as usize);
                all.extend(won);
            }
            Ok(all)
        })?;
        assert_eq!(winners.len(), N as usize);
        let reader = db.get_transaction()?;
        assert_eq!(reader.count("shared")?, N as u64);
        for (k, id) in winners {
            assert_eq!(
                reader.select::<_, Vec<u8>>("shared", k)?.value()?,
                Some(payload(k, id).to_vec())
            );
        }
        Ok(())
    })
}

// Both readers deliberately see zero in the first case. Serializing only
// Insert cannot repair an already stale calculation in application code.
#[test]
fn reserve_before_select_for_atomic_read_modify_write() -> Result<()> {
    both("rmw", |db| {
        for reserve in [false, true] {
            let name = if reserve { "reserved" } else { "plain" };
            {
                let mut tx = db.get_transaction()?;
                tx.insert(name, 0i64, 0i32)?;
                tx.commit()?;
            }
            let start = &Barrier::new(2);
            let mut observed = thread::scope(|s| -> Result<_> {
                let jobs = (0..2)
                    .map(|_| {
                        s.spawn(move || -> Result<_> {
                            let mut tx = db.get_transaction()?;
                            start.wait();
                            if reserve {
                                tx.synchronize_tables(&[name])?;
                            }
                            let n = tx.select::<_, i32>(name, 0i64)?.value()?.unwrap();
                            if !reserve {
                                start.wait();
                            }
                            assert!(tx.insert(name, 0i64, n + 1)?.was_updated);
                            tx.commit()?;
                            Ok(n)
                        })
                    })
                    .collect::<Vec<_>>();
                jobs.into_iter()
                    .map(|j| j.join().unwrap())
                    .collect::<Result<Vec<_>>>()
            })?;
            observed.sort_unstable();
            let final_value = db
                .get_transaction()?
                .select::<_, i32>(name, 0i64)?
                .value()?;
            assert_eq!(observed, [0, i32::from(reserve)]);
            assert_eq!(final_value, Some(1 + i32::from(reserve)));
        }
        Ok(())
    })
}

// DBreeze.Net8.Tests/Program.cs: RandomizedOperationsMatchReferenceModel.
// tools/insert-check/Model.cs regenerates the seed 0x5EED trace using
// System.Random and records the actual WasUpdated / WasRemoved flags.
#[test]
fn replay_net8_randomized_operations_against_an_independent_map() -> Result<()> {
    use std::collections::BTreeMap;
    fn bytes(hex: &str) -> Vec<u8> {
        assert!(hex.len().is_multiple_of(2));
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }
    both("model", |db| {
        let mut lines = include_str!("fixtures/random-147.tsv").lines();
        let mut committed = BTreeMap::<Vec<u8>, Vec<u8>>::new();
        for batch in 0..80 {
            let mut draft = committed.clone();
            let mut tx = db.get_transaction()?;
            for op in 0..25 {
                let mut fields = lines.next().unwrap().split('\t');
                let action = fields.next().unwrap();
                let key = bytes(fields.next().unwrap());
                let val = bytes(fields.next().unwrap());
                let flag = fields.next().unwrap();
                assert!(fields.next().is_none());
                let (expected, observed) = match action {
                    "D" => (
                        draft.remove(&key).is_some(),
                        tx.remove_key("random", key.as_slice())?,
                    ),
                    "S" | "I" => {
                        let found = draft.contains_key(&key);
                        let update = tx.insert_or_skip(
                            "random",
                            key.as_slice(),
                            val.as_slice(),
                            action == "S",
                        )?;
                        if !found || action == "I" {
                            draft.insert(key, val);
                        }
                        (found, update.was_updated)
                    }
                    _ => panic!("invalid trace operation"),
                };
                assert_eq!(flag, if expected { "1" } else { "0" }, ".NET {batch}/{op}");
                assert_eq!(observed, expected, "Rust {batch}/{op}");
            }
            match lines.next().unwrap() {
                "C" => {
                    tx.commit()?;
                    committed = draft;
                }
                "R" => tx.rollback(),
                _ => panic!("missing boundary"),
            }
            drop(tx);
            let read = db.get_transaction()?;
            let n = committed.len();
            assert_eq!(read.count("random")?, n as u64);
            assert_eq!(read.verify_table("random")?, n as u64);
            let sorted = committed.iter().collect::<Vec<_>>();
            let check = |scan, expected: &[(&Vec<u8>, &Vec<u8>)]| -> Result<()> {
                let mut rows = read.scan::<Vec<u8>, Vec<u8>>("random", scan)?;
                for &(k, v) in expected {
                    let r = rows.next().expect("missing row")?;
                    assert_eq!(&r.key, k);
                    assert_eq!(r.value()?.as_ref(), Some(v));
                }
                assert!(rows.next().is_none());
                Ok(())
            };
            check(Scan::default(), &sorted)?;
            let descending = sorted.iter().rev().copied().collect::<Vec<_>>();
            check(Scan::default().backward(), &descending)?;
            if n > 2 {
                let (a, b) = (n / 3, 2 * n / 3);
                let (lo, hi) = (sorted[a].0.as_slice(), sorted[b].0.as_slice());
                check(
                    Scan::default().start(lo, false)?.stop(hi, false)?,
                    &sorted[a + 1..b],
                )?;
                check(
                    Scan::default()
                        .backward()
                        .start(hi, false)?
                        .stop(lo, false)?,
                    &descending[n - b..n - a - 1],
                )?;
            }
        }
        assert!(lines.next().is_none());
        assert_eq!(committed.len(), 907);
        Ok(())
    })
}
