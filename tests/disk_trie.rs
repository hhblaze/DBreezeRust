use dbreeze::{CacheOptions, CacheUsage, Configuration, DBreezeEngine, Result, Scan, Transaction};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, Write},
    path::PathBuf,
};

fn folder() -> Result<PathBuf> {
    let p = PathBuf::from(".artifacts/test").join(format!(
        "trie-{}-{:?}-{}",
        std::process::id(),
        std::thread::current().id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&p)?;
    Ok(p)
}
type Map = BTreeMap<Vec<u8>, Option<Vec<u8>>>;
fn verify(t: &Transaction<'_>, expected: &Map) -> Result<()> {
    assert_eq!(t.count("t")?, expected.len() as u64);
    assert_eq!(t.verify_table("t")?, expected.len() as u64);
    let all = t
        .select_forward::<Vec<u8>, Vec<u8>>("t")?
        .map(|r| {
            let row = r?;
            let v = row.value()?;
            Ok((row.key, v))
        })
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(all, expected.clone().into_iter().collect::<Vec<_>>());
    let keys = t
        .select_backward::<Vec<u8>, Vec<u8>>("t")?
        .map(|r| r.map(|row| row.key))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(keys, expected.keys().rev().cloned().collect::<Vec<_>>());
    for k in expected.keys().step_by(9) {
        let row = t.select::<_, Vec<u8>>("t", k.as_slice())?;
        assert!(row.exists());
        assert_eq!(row.value()?, expected[k]);
    }
    for prefix in [vec![0u8], vec![255], vec![255, 255], vec![3, 4]] {
        for backwards in [false, true] {
            let mut s = Scan::default().prefix(prefix.clone())?.skip(1);
            let mut keys = expected
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect::<Vec<_>>();
            if backwards {
                s = s.backward();
                keys.reverse();
            }
            let actual = t
                .scan::<Vec<u8>, Vec<u8>>("t", s)?
                .map(|r| r.map(|row| row.key))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(actual, keys.into_iter().skip(1).collect::<Vec<_>>());
        }
    }
    Ok(())
}

#[test]
fn disk_trie_matches_ordered_model_before_and_after_reopen() -> Result<()> {
    let dir = folder()?;
    let mut committed = Map::new();
    let mut seed = 42u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 12
    };
    for round in 0..15 {
        let db = DBreezeEngine::open(&dir)?;
        let mut t = db.get_transaction()?;
        verify(&t, &committed)?;
        let mut next = committed.clone();
        if round == 0 {
            for i in 0..=255u8 {
                let key = vec![i];
                t.insert("t", key.clone(), i)?;
                next.insert(key, Some(vec![i]));
            }
        }
        if round == 8 {
            t.remove_all_keys("t")?;
            next.clear();
        }
        for _ in 0..175 {
            let mut key = vec![255, 255];
            for _ in 0..rand() % 6 {
                key.push((rand() % 8) as u8);
            }
            match rand() % 5 {
                0 => {
                    assert_eq!(t.remove_key("t", key.clone())?, next.remove(&key).is_some());
                }
                1 => {
                    t.insert_null("t", key.clone())?;
                    next.insert(key, None);
                }
                _ => {
                    let bytes = vec![rand() as u8; (rand() % 52) as usize];
                    let was = t.insert("t", key.clone(), bytes.clone())?.was_updated;
                    assert_eq!(was, next.insert(key, Some(bytes)).is_some());
                }
            }
        }
        verify(&t, &next)?;
        assert_eq!(
            t.scan::<Vec<u8>, Vec<u8>>("t", Scan::default().committed())?
                .collect::<Result<Vec<_>>>()?
                .len(),
            committed.len()
        );
        if round % 4 == 3 {
            t.rollback();
        } else {
            t.commit()?;
            committed = next;
        }
        verify(&t, &committed)?;
    }
    Ok(())
}

#[test]
fn primary_node_reservation_is_independent_of_reader_pins() -> Result<()> {
    for pinned in [false, true] {
        for append in [false, true] {
            let dir = folder()?;
            let db = DBreezeEngine::open(&dir)?;
            {
                let mut tx = db.get_transaction()?;
                tx.insert("t", 1u8, 41u8)?;
                tx.commit()?;
            }
            let reader = db.get_transaction()?;
            let hold = pinned
                .then(|| {
                    reader
                        .select::<u8, u8>("t", 1)
                        .map(|row| row.pin_snapshot())
                })
                .transpose()?;
            std::thread::scope(|s| {
                s.spawn(|| -> Result<()> {
                    let mut tx = db.get_transaction()?;
                    if append {
                        tx.technical_set_table_overwrite_is_not_allowed("t")?;
                    }
                    for key in 2u8..=3 {
                        tx.insert("t", key, key + 40)?;
                    }
                    tx.commit()
                })
                .join()
                .unwrap()
            })?;
            if let Some(row) = hold {
                assert_eq!(row.value()?, Some(41));
            }
            let path = db.scheme().get_physical_table_path("t")?.unwrap();
            drop(reader);
            drop(db);
            let data = fs::read(&path)?;
            let at = data[2..7]
                .iter()
                .fold(0usize, |p, &b| (p << 8) | b as usize);
            let size = u16::from_be_bytes(data[at..at + 2].try_into().unwrap()) as usize;
            assert_eq!(size, 5 + 7 * if append { 3 } else { 4 });
            assert_eq!(at + 2 + size, data.len());
            if !append {
                assert_eq!(&data[data.len() - 7..], &[0; 7]);
            }
            let before = data.len();
            {
                let db = DBreezeEngine::open(&dir)?;
                let mut tx = db.get_transaction()?;
                tx.insert("t", 4u8, 44u8)?;
                tx.commit()?;
                assert_eq!(tx.verify_table("t")?, 4);
            }
            // A protocol-0 byte pair costs nine bytes. A three-slot
            // append-only predecessor needs a whole new four-slot root.
            assert_eq!(
                fs::metadata(path)?.len() as usize,
                before + 9 + if append { 35 } else { 0 }
            );
        }
    }
    Ok(())
}

#[test]
fn reserved_space_preserves_links_and_bounds_file_growth() -> Result<()> {
    let dir = folder()?;
    let db = DBreezeEngine::open(&dir)?;
    let mut t = db.get_transaction()?;
    let p = t.insert("t", 42, vec![4u8; 100])?.pointer;
    t.commit()?;
    let path = db.scheme().get_table_path_from_table_name("t")?.unwrap();
    let baseline = fs::metadata(&path)?.len();
    for n in [100, 90, 96, 0, 95] {
        let v = vec![n as u8; n];
        assert_eq!(t.insert("t", 42, v.clone())?.pointer, p);
        let row = t.select_direct::<i32, Vec<u8>>("t", p)?;
        assert_eq!(row.key, 42);
        assert_eq!(row.value()?, Some(v.clone()));
        assert_eq!(
            row.get_value_part(10, 4)?,
            Some(v.into_iter().skip(10).take(4).collect())
        );
        t.commit()?;
        assert_eq!(fs::metadata(&path)?.len(), baseline);
    }
    assert_eq!(t.insert_null("t", 42)?, p);
    t.commit()?;
    assert!(t.select::<_, Vec<u8>>("t", 42)?.exists());
    assert_eq!(t.select::<_, Vec<u8>>("t", 42)?.value()?, None);
    let q = t.insert("t", 42, vec![1u8; 97])?.pointer;
    assert_ne!(p, q);
    t.commit()?;
    drop(t);
    let mut t = db.get_transaction()?;
    t.technical_set_table_overwrite_is_not_allowed("t")?;
    let next = t.insert("t", 42, vec![2u8; 97])?.pointer;
    assert_ne!(next, q);
    t.commit()?;
    assert_eq!(
        t.select_direct::<i32, Vec<u8>>("t", q)?.value()?,
        Some(vec![1u8; 97])
    );
    drop(t);
    drop(db);
    let db = DBreezeEngine::open(&dir)?;
    assert_eq!(
        db.get_transaction()?
            .select::<_, Vec<u8>>("t", 42)?
            .value()?,
        Some(vec![2u8; 97])
    );
    Ok(())
}

#[test]
fn lazy_readers_keep_old_payloads_across_multiple_commits() -> Result<()> {
    let path = folder()?;
    let db = limited(&path, 3, 2)?;
    let mut tx = db.get_transaction()?;
    let original = tx.insert("t", 1, vec![1u8; 9000])?.pointer;
    tx.insert("t", 2, vec![2u8; 9000])?;
    tx.commit()?;
    std::thread::scope(|s| -> Result<()> {
        let mut waiting = Vec::new();
        for n in 1..=4u8 {
            let (ready, setup) = std::sync::mpsc::channel();
            let (release, done) = std::sync::mpsc::channel();
            let e = &db;
            let reader = s.spawn(move || -> Result<()> {
                let t = e.get_transaction()?;
                let row = t.select::<_, Vec<u8>>("t", 1)?.pin_snapshot();
                let rows = t.scan::<i32, Vec<u8>>("t", Scan::default().pin_snapshot())?;
                ready.send(()).unwrap();
                done.recv().unwrap();
                assert_eq!(row.value()?, Some(vec![n; 9000]));
                assert_eq!(row.get_value_part(4050, 400)?, Some(vec![n; 400]));
                let old = rows.collect::<Result<Vec<_>>>()?;
                assert_eq!(old.len(), n as usize + 1);
                assert_eq!(old[0].value()?, Some(vec![n; 9000]));
                assert_eq!(old[1].value()?, Some(vec![n + 1; 9000]));
                Ok(())
            });
            setup.recv().unwrap();
            waiting.push((release, reader));
            assert_eq!(tx.insert("t", 1, vec![n + 1; 9000])?.pointer, original);
            tx.insert("t", 2, vec![n + 2; 9000])?;
            tx.insert("t", n as i32 + 2, vec![n])?;
            assert_eq!(
                tx.select_committed::<_, Vec<u8>>("t", 1)?.value()?,
                Some(vec![n; 9000])
            );
            tx.commit()?;
        }
        for (release, reader) in waiting {
            release.send(()).unwrap();
            reader.join().unwrap()?;
        }
        Ok(())
    })?;
    assert_eq!(
        tx.select::<_, Vec<u8>>("t", 1)?.value()?,
        Some(vec![5u8; 9000])
    );
    Ok(())
}

#[test]
fn rollback_validates_the_entire_active_region_before_writing() -> Result<()> {
    let path = folder()?;
    let file = {
        let db = DBreezeEngine::open(&path)?;
        let mut t = db.get_transaction()?;
        t.insert("t", 7, "preserved")?;
        t.commit()?;
        db.scheme().get_table_path_from_table_name("t")?.unwrap()
    };
    let undo = file.with_extension("rol");
    let marker = file.with_extension("rhp");
    let original = fs::read(&file)?;
    let read = || -> Result<Option<String>> {
        let db = DBreezeEngine::open(&path)?;
        db.get_transaction()?.select::<_, String>("t", 7)?.value()
    };
    let mark = |n: usize| (n as u64 ^ (1 << 63)).to_be_bytes();
    let mut record = vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 64];
    record.extend_from_slice(&original[..64]);
    let mut damaged = original.clone();
    damaged[..64].fill(0);
    fs::write(&file, &damaged)?;
    for (tail, active) in [
        (vec![1, 0, 0], 3),                                    // truncated header
        (vec![0; 10], 10),                                     // invalid protocol
        (vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 1], 10),              // missing payload
        (vec![1, 255, 255, 255, 255, 255, 0, 0, 0, 1, 0], 11), // past EOF
        (vec![], 1),                                           // marker past EOF
    ] {
        let bytes = [record.clone(), tail].concat();
        let header = mark(record.len() + active);
        fs::write(&undo, &bytes)?;
        fs::write(&marker, header)?;
        assert_eq!(read().unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&file)?, damaged);
        assert_eq!(fs::read(&marker)?, header);
        assert_eq!(fs::read(&undo)?, bytes);
    }
    for n in [1, 7, 9] {
        fs::write(&marker, vec![0; n])?;
        assert_eq!(read().unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&file)?, damaged);
        assert_eq!(fs::read(&marker)?, vec![0; n]);
    }
    // Bytes after the active region may be left over from an older transaction.
    fs::write(&marker, mark(record.len()))?;
    record.extend_from_slice(&[255; 10]);
    fs::write(&undo, &record)?;
    assert_eq!(read()?.as_deref(), Some("preserved"));
    assert_eq!(fs::read(&file)?, original);
    assert_eq!(fs::read(&marker)?, mark(0));
    // An ordinary local open recreates a zero-length root first, even
    // when an inactive rollback log remains (1.144, audit 3.5).
    fs::write(&file, [])?;
    assert_eq!(read()?, None);
    assert_eq!(fs::read(&file)?, [0; 64]);
    assert_eq!(fs::read(&marker)?, mark(0));
    assert_eq!(fs::read(&undo)?, record);
    Ok(())
}

#[test]
fn ordinary_root_initialization_precedes_recovery_but_never_clears_failed_undo() -> Result<()> {
    for absent in [false, true] {
        let home = folder()?;
        let file = {
            let db = DBreezeEngine::open(&home)?;
            let mut tx = db.get_transaction()?;
            tx.insert("t", 7, 71)?;
            tx.commit()?;
            db.scheme().get_physical_table_path("t")?.unwrap()
        };
        let original = fs::read(&file)?;
        let log = file.with_extension("rol");
        let marker = file.with_extension("rhp");
        let mark = |n: usize| (n as u64 ^ (1 << 63)).to_be_bytes();
        let unset = || -> Result<()> {
            if absent {
                fs::remove_file(&file)?;
            } else {
                fs::write(&file, [])?;
            }
            Ok(())
        };
        unset()?;
        fs::write(&log, [0; 10])?;
        fs::write(&marker, mark(10))?;
        {
            let db = DBreezeEngine::open(&home)?;
            assert_eq!(
                db.get_transaction()?.count("t").unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
        }
        assert_eq!(fs::read(&file)?, [0; 64]);
        assert_eq!(fs::read(&log)?, [0; 10]);
        assert_eq!(fs::read(&marker)?, mark(10));
        unset()?;
        let mut undo = vec![1, 0, 0, 0, 0, 0];
        undo.extend_from_slice(&(original.len() as u32).to_be_bytes());
        undo.extend_from_slice(&original);
        fs::write(&log, &undo)?;
        fs::write(&marker, mark(undo.len()))?;
        {
            let db = DBreezeEngine::open(&home)?;
            let tx = db.get_transaction()?;
            assert_eq!(tx.count("t")?, 1);
            assert_eq!(tx.select::<_, i32>("t", 7)?.value()?, Some(71));
            assert_eq!(tx.verify_table("t")?, 1);
            assert_eq!(db.scheme().get_physical_table_path("t")?.unwrap(), file);
        }
        assert_eq!(fs::read(&file)?, original);
        assert_eq!(fs::read(&log)?, undo);
        assert_eq!(fs::read(&marker)?, mark(0));
    }
    Ok(())
}

#[test]
fn ordinary_recovery_retries_an_interrupted_extension_without_filling_gaps() -> Result<()> {
    let home = folder()?;
    let file = {
        let db = DBreezeEngine::open(&home)?;
        let mut tx = db.get_transaction()?;
        tx.insert("t", 7, 71)?;
        tx.commit()?;
        db.scheme().get_physical_table_path("t")?.unwrap()
    };
    let image = fs::read(&file)?;
    let log = file.with_extension("rol");
    let marker = file.with_extension("rhp");
    let mark = |n: usize| (n as u64 ^ (1 << 63)).to_be_bytes();
    let record = |at: u8, data: &[u8]| {
        let mut bytes = vec![1, 0, 0, 0, 0, at];
        bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(data);
        bytes
    };
    let read = || -> Result<Option<i32>> {
        let db = DBreezeEngine::open(&home)?;
        db.get_transaction()?.select::<_, i32>("t", 7)?.value()
    };
    let undo = [
        record(70, &image[70..]),
        record(64, &image[64..70]),
        record(0, &image[..64]),
        record(64, &[0; 6]),
    ]
    .concat();
    for prefix in [vec![0; 64], image[..64].to_vec(), image[..70].to_vec()] {
        fs::write(&file, prefix)?;
        fs::write(&log, &undo)?;
        fs::write(&marker, mark(undo.len()))?;
        assert_eq!(read()?, Some(71));
        assert_eq!(fs::read(&file)?, image);
        assert_eq!(fs::read(&marker)?, mark(0));
    }
    let gap = [record(65, &image[65..]), record(0, &image[..64])].concat();
    fs::write(&file, [0; 64])?;
    fs::write(&log, &gap)?;
    fs::write(&marker, mark(gap.len()))?;
    assert_eq!(read().unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&file)?, [0; 64]);
    assert_eq!(fs::read(&log)?, gap);
    assert_eq!(fs::read(&marker)?, mark(gap.len()));
    Ok(())
}

#[test]
fn ordinary_open_recycles_only_an_inactive_large_log_with_a_marker() -> Result<()> {
    let home = folder()?;
    let file = {
        let db = DBreezeEngine::open(&home)?;
        let mut tx = db.get_transaction()?;
        tx.insert("t", 7, 71)?;
        tx.commit()?;
        db.scheme().get_physical_table_path("t")?.unwrap()
    };
    let log = file.with_extension("rol");
    let marker = file.with_extension("rhp");
    let check = || -> Result<()> {
        let db = DBreezeEngine::open(&home)?;
        assert_eq!(
            db.get_transaction()?.select::<_, i32>("t", 7)?.value()?,
            Some(71)
        );
        Ok(())
    };
    let bytes = vec![42; 131072];
    fs::write(&log, &bytes)?;
    fs::write(&marker, [])?;
    check()?;
    assert_eq!(fs::read(&log)?, bytes);
    fs::write(&marker, [128])?;
    check()?;
    assert_eq!(fs::metadata(&log)?.len(), 0);
    assert_eq!(fs::read(&marker)?, [128]);
    Ok(())
}

#[test]
fn damaged_unrelated_leaf_is_deferred_but_full_check_fails() -> Result<()> {
    let path = folder()?;
    let (file, ptr) = {
        let db = DBreezeEngine::open(&path)?;
        let mut t = db.get_transaction()?;
        t.insert("t", "good", "ok")?;
        let p = t.insert("t", "z", "bad")?.pointer;
        t.commit()?;
        (
            db.scheme().get_table_path_from_table_name("t")?.unwrap(),
            u64::from_be_bytes(p),
        )
    };
    let mut f = fs::OpenOptions::new().write(true).open(file)?;
    f.seek(std::io::SeekFrom::Start(ptr))?;
    f.write_all(&[254])?;
    drop(f);
    let db = DBreezeEngine::open(&path)?;
    let t = db.get_transaction()?;
    assert_eq!(
        t.select::<_, String>("t", "good")?.value()?.as_deref(),
        Some("ok")
    );
    assert!(t.select::<_, String>("t", "z").is_err());
    assert!(t.verify_table("t").is_err());
    Ok(())
}

#[test]
fn shared_prefix_cannot_hide_a_back_edge_to_a_cached_ancestor() -> Result<()> {
    let path = folder()?;
    let file = {
        let db = DBreezeEngine::open(&path)?;
        let mut tx = db.get_transaction()?;
        tx.insert("t", "ab", 1_i32)?;
        tx.insert("t", "ac", 2_i32)?;
        tx.commit()?;
        db.scheme().get_table_path_from_table_name("t")?.unwrap()
    };
    let mut f = fs::OpenOptions::new().read(true).write(true).open(file)?;
    let mut ptr = [0u8; 8];
    f.seek(std::io::SeekFrom::Start(2))?;
    f.read_exact(&mut ptr[3..])?;
    let root = ptr;
    f.seek(std::io::SeekFrom::Start(u64::from_be_bytes(root) + 9))?;
    f.read_exact(&mut ptr[3..])?;
    // Replace the first leaf under 'a' with a branch to the root.
    f.seek(std::io::SeekFrom::Start(u64::from_be_bytes(ptr) + 7))?;
    let mut label = [0];
    f.read_exact(&mut label)?;
    assert_eq!(label, [b'b']);
    f.write_all(&[0])?;
    f.write_all(&root[3..])?;
    drop(f);
    {
        let db = DBreezeEngine::open(&path)?;
        let tx = db.get_transaction()?;
        for _ in 0..3 {
            assert_eq!(tx.select::<_, i32>("t", "ac")?.value()?, Some(2));
            assert!(!tx.select::<_, i32>("t", "a")?.exists());
            assert!(tx.select::<_, i32>("t", "ab").is_err());
            assert!(!tx.select::<_, i32>("t", "z")?.exists());
        }
    }
    fs::remove_dir_all(path)
}

#[test]
fn corrupt_cycle_returns_error_instead_of_recursing() -> Result<()> {
    let path = folder()?;
    let file = {
        let db = DBreezeEngine::open(&path)?;
        let mut t = db.get_transaction()?;
        t.insert("t", "ab", 1)?;
        t.insert("t", "ac", 2)?;
        t.commit()?;
        db.scheme().get_table_path_from_table_name("t")?.unwrap()
    };
    let mut f = fs::OpenOptions::new().read(true).write(true).open(file)?;
    let mut root = [0u8; 64];
    f.read_exact(&mut root)?;
    let mut bytes = [0u8; 8];
    bytes[3..].copy_from_slice(&root[2..7]);
    f.seek(std::io::SeekFrom::Start(u64::from_be_bytes(bytes) + 9))?;
    f.write_all(&root[2..7])?;
    drop(f);
    let db = DBreezeEngine::open(&path)?;
    let mut t = db.get_transaction()?;
    assert!(t.select::<_, i32>("t", "ab").is_err());
    assert!(t.verify_table("t").is_err());
    let view = t.read_replaced_table_net8("t")?;
    assert!(view.select::<_, i32>("ab").is_err());
    assert!(view.min::<String, i32>().is_err());
    assert!(view.max::<String, i32>().is_err());
    assert!(t.insert("t", "ad", 3).is_err());
    assert!(t.remove_key("t", "ab").is_err());
    t.rollback();
    Ok(())
}

#[test]
fn records_cross_pages_at_every_header_and_key_offset() -> Result<()> {
    let path = folder()?;
    let mut pointers = Vec::new();
    {
        let db = DBreezeEngine::open(&path)?;
        let mut tx = db.get_transaction()?;
        let mut end = 64usize;
        // Put a 4-byte key and 40-byte payload at every offset around
        // a page boundary. Protocol 1 later moves the key by four bytes.
        for i in 1..=58 {
            let target = i * 4096 - i;
            let pad = target - end - 11;
            tx.insert("boundary", -(i as i32), vec![0u8; pad])?;
            let ptr = tx.insert("boundary", i as i32, vec![i as u8; 40])?.pointer;
            assert_eq!(u64::from_be_bytes(ptr), target as u64);
            pointers.push(ptr);
            end = target + 51;
        }
        tx.commit()?;
    }
    for (size, next) in [
        (40, Some(20)),
        (20, Some(36)),
        (36, Some(16)),
        (16, Some(17)),
        (17, Some(1)),
        (1, Some(0)),
        (0, None),
    ] {
        let db = limited(&path, 0, 8)?;
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.verify_table("boundary")?, 116);
        for (i, &ptr) in pointers.iter().enumerate() {
            let key = (i + 1) as i32;
            let row = tx.select::<_, Vec<u8>>("boundary", key)?;
            let expected = vec![key as u8; size];
            let suffix = expected[1.min(size)..].to_vec();
            assert!(!row.is_value_loaded());
            assert_eq!(row.get_value_part(1, size)?, Some(suffix.clone()));
            assert!(!row.is_value_loaded());
            assert_eq!(row.value_bytes()?, Some(expected.as_slice()));
            assert!(row.is_value_loaded());
            assert_eq!(row.get_value_part(1, size)?, Some(suffix));
            assert_eq!(
                tx.select_direct::<i32, Vec<u8>>("boundary", ptr)?.value()?,
                Some(expected)
            );
        }
        if let Some(n) = next {
            for (i, &ptr) in pointers.iter().enumerate() {
                let key = (i + 1) as i32;
                assert_eq!(tx.insert("boundary", key, vec![key as u8; n])?.pointer, ptr);
            }
            tx.commit()?;
        }
    }
    Ok(())
}

#[test]
fn loaded_payload_survives_cache_eviction_and_commit() -> Result<()> {
    let path = folder()?;
    let db = limited(&path, 1, 1)?;
    let mut writer = db.get_transaction()?;
    writer.insert("t", 1, vec![11u8; 23])?;
    // The second small record must evict the only slot holding the first.
    writer.insert("t", 2, vec![0u8; 4096])?;
    writer.insert("t", 3, vec![33u8; 23])?;
    writer.commit()?;
    std::thread::scope(|s| -> Result<()> {
        let (ready, wait) = std::sync::mpsc::channel();
        let (resume, go) = std::sync::mpsc::channel();
        let engine = &db;
        let reader = s.spawn(move || -> Result<()> {
            let tx = engine.get_transaction()?;
            let first = tx.select::<_, Vec<u8>>("t", 1)?;
            let pinned = first.value_bytes()?.unwrap();
            assert_eq!(pinned, &[11; 23]);
            assert_eq!(
                tx.select::<_, Vec<u8>>("t", 3)?.value()?.unwrap(),
                vec![33; 23]
            );
            ready.send(()).unwrap();
            go.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            assert_eq!(pinned, &[11; 23]);
            assert_eq!(first.value_bytes()?.unwrap(), pinned);
            assert_eq!(
                tx.select::<_, Vec<u8>>("t", 1)?.value()?.unwrap(),
                vec![44; 23]
            );
            Ok(())
        });
        wait.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        writer.insert("t", 1, vec![44u8; 23])?;
        writer.commit()?;
        resume.send(()).unwrap();
        reader.join().unwrap()
    })
}

#[test]
fn long_common_prefix_is_iterative() -> Result<()> {
    let path = folder()?;
    let key = vec![7u8; 16384];
    {
        let db = DBreezeEngine::open(&path)?;
        let mut t = db.get_transaction()?;
        t.insert("t", key.clone(), "long")?;
        t.insert("t", &key[..key.len() - 1], "prefix")?;
        t.commit()?;
    }
    let db = DBreezeEngine::open(&path)?;
    let t = db.get_transaction()?;
    assert_eq!(t.verify_table("t")?, 2);
    assert_eq!(
        t.select::<_, String>("t", key)?.value()?.as_deref(),
        Some("long")
    );
    Ok(())
}

fn limited(path: &std::path::Path, page_slots: usize, node_slots: usize) -> Result<DBreezeEngine> {
    DBreezeEngine::with_cache(
        Configuration {
            folder: Some(path.to_owned()),
            ..Configuration::default()
        },
        CacheOptions {
            page_slots,
            node_slots,
        },
    )
}

#[test]
fn cached_scan_page_respects_live_values_and_pinned_rows_after_commit() -> Result<()> {
    let path = folder()?;
    for pages in [0, 1, 64] {
        let db = limited(&path, pages, 0)?;
        let mut write = db.get_transaction()?;
        for i in 0..64_i32 {
            write.insert("t", i, vec![i as u8; 250])?;
        }
        write.commit()?;
        drop(write);
        let tx = db.get_transaction()?;
        let mut live = tx.scan::<i32, Vec<u8>>("t", Scan::default().eager())?;
        let mut fixed = tx.scan::<i32, Vec<u8>>("t", Scan::default().eager().pin_snapshot())?;
        let mut lazy = tx.select_forward::<i32, Vec<u8>>("t")?;
        let first = live.next().unwrap()?;
        let pending = lazy.next().unwrap()?;
        let mut next = 1;
        assert!(first.is_value_loaded());
        assert!(!pending.is_value_loaded());
        assert_eq!(fixed.next().unwrap()?.value()?, Some(vec![0; 250]));
        // Cross a page boundary with both a one-page cache and one
        // larger than the file. The window must not override live rows.
        if pages > 0 {
            for i in 1..19_i32 {
                assert_eq!(live.next().unwrap()?.value()?, Some(vec![i as u8; 250]));
                assert_eq!(fixed.next().unwrap()?.value()?, Some(vec![i as u8; 250]));
                assert_eq!(lazy.next().unwrap()?.value()?, Some(vec![i as u8; 250]));
            }
            next = 19;
        }
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut write = db.get_transaction()?;
                for i in 0..64_i32 {
                    write.insert("t", i, vec![!i as u8; 250])?;
                }
                write.commit()
            })
            .join()
            .unwrap()
        })?;
        assert_eq!(first.value()?, Some(vec![0; 250]));
        assert_eq!(pending.value()?, Some(vec![255; 250]));
        for i in next..64_i32 {
            let current = live.next().unwrap()?;
            assert!(current.is_value_loaded());
            assert_eq!(current.key, i);
            assert_eq!(current.value()?, Some(vec![!i as u8; 250]));
            assert_eq!(fixed.next().unwrap()?.value()?, Some(vec![i as u8; 250]));
            assert_eq!(lazy.next().unwrap()?.value()?, Some(vec![!i as u8; 250]));
        }
        assert!(live.next().is_none() && fixed.next().is_none() && lazy.next().is_none());
    }
    fs::remove_dir_all(path)?;
    Ok(())
}

#[test]
fn point_reads_check_table_generation_and_keep_lazy_values_independent() -> Result<()> {
    let path = folder()?;
    for (pages, nodes) in [(1, 1), (0, 0), (0, 64), (64, 64)] {
        let db = limited(&path, pages, nodes)?;
        {
            let mut write = db.get_transaction()?;
            write.synchronize_tables(&["a", "b"])?;
            for k in 0..400_i64 {
                write.insert("a", k, vec![k as u8; 256])?;
                write.insert("b", k, vec![!k as u8; 256])?;
            }
            write.insert("a", 400_i64, vec![5; 8193])?;
            write.insert_null("a", 401_i64)?;
            write.commit()?;
        }
        let tx = db.get_transaction()?;
        let held = tx.select::<_, Vec<u8>>("a", 297_i64)?;
        let fixed = tx.select::<_, Vec<u8>>("a", 297_i64)?.pin_snapshot();
        let other = tx.select::<_, Vec<u8>>("b", 297_i64)?;
        assert!(!held.is_value_loaded() && !fixed.is_value_loaded());
        assert_eq!(other.value()?, Some(vec![!41; 256]));
        assert_eq!(
            tx.select::<_, Vec<u8>>("a", 400_i64)?.value()?,
            Some(vec![5; 8193])
        );
        assert_eq!(tx.select::<_, Vec<u8>>("a", 401_i64)?.value()?, None);
        assert!(!tx.select::<_, Vec<u8>>("a", 402_i64)?.exists());
        // Empty the node and page caches repeatedly and read across page
        // boundaries. Repeat one pointer in two independent table files.
        for i in 0..400_i64 {
            let key = i * 137 % 400;
            assert_eq!(
                tx.select::<_, Vec<u8>>("a", key)?.value()?,
                Some(vec![key as u8; 256])
            );
        }
        let recent = tx.select::<_, Vec<u8>>("a", 297_i64)?;
        assert!(!recent.is_value_loaded());
        let same_version = tx.select::<_, Vec<u8>>("a", 297_i64)?.pin_snapshot();
        assert!(!same_version.is_value_loaded());
        std::thread::scope(|s| {
            s.spawn(|| -> Result<()> {
                let mut write = db.get_transaction()?;
                write.insert("a", 297_i64, vec![7; 256])?;
                write.commit()
            })
            .join()
            .unwrap()
        })?;
        assert_eq!(recent.value()?, Some(vec![7; 256]));
        assert_eq!(same_version.value()?, Some(vec![41; 256]));
        assert_eq!(held.value()?, Some(vec![7; 256]));
        assert_eq!(
            tx.select::<_, Vec<u8>>("a", 297_i64)?.value()?,
            Some(vec![7; 256])
        );
        assert_eq!(fixed.value()?, Some(vec![41; 256]));
        assert_eq!(other.value()?, Some(vec![!41; 256]));
    }
    fs::remove_dir_all(path)
}

#[test]
fn point_branches_follow_the_table_even_when_node_offsets_repeat() -> Result<()> {
    let path = folder()?;
    {
        let db = limited(&path, 8, 1)?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["even", "odd"])?;
        // Same layout and record sizes, different child labels. The shared
        // cache has only one slot, so a private parent may outlive eviction.
        for i in 0..256_u16 {
            for (name, bit) in [("even", 0), ("odd", 1)] {
                let key = [((i / 16) * 2 + bit) as u8, (i % 16) as u8];
                tx.insert(name, key, vec![key[0]; 24])?;
            }
        }
        tx.commit()?;
        for i in 0..16_u8 {
            for (name, bit) in [("even", 0), ("odd", 1)] {
                for j in [i, 15 - i, i] {
                    let label = j * 2 + bit;
                    let row = tx.select::<_, Vec<u8>>(name, [label, i])?;
                    assert_eq!(row.value()?, Some(vec![label; 24]));
                    assert!(!tx.select::<_, Vec<u8>>(name, [label ^ 1, i])?.exists());
                }
            }
        }
        assert!(db.cache_usage()?.nodes <= 1);
    }
    fs::remove_dir_all(path)
}

#[test]
fn caches_are_bounded_across_files_reopens_and_concurrent_readers() -> Result<()> {
    let path = folder()?;
    let names = [
        "one", "two", "three", "four", "five", "six", "seven", "eight",
    ];
    {
        let engine = limited(&path, 0, 0)?;
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&names)?;
        for (i, name) in names.iter().enumerate() {
            for k in 0..525 {
                tx.insert(name, k, 1000 * i as i32 + k)?;
            }
        }
        tx.commit()?;
        assert_eq!(engine.cache_usage()?, CacheUsage::default());
    }
    for (pages, nodes) in [(0, 0), (0, 7), (9, 0), (1, 1), (5, 3), (13, 65)] {
        let engine = limited(&path, pages, nodes)?;
        std::thread::scope(|scope| -> Result<()> {
            let mut workers = Vec::new();
            for w in 0..4 {
                let e = &engine;
                workers.push(scope.spawn(move || -> Result<()> {
                    let tx = e.get_transaction()?;
                    for k in (w..525).step_by(4) {
                        for (i, name) in names.iter().enumerate() {
                            assert_eq!(
                                tx.select::<i32, i32>(name, k)?.value()?,
                                Some(1000 * i as i32 + k)
                            );
                        }
                    }
                    Ok(())
                }));
            }
            for w in workers {
                w.join().unwrap()?;
            }
            Ok(())
        })?;
        let usage = engine.cache_usage()?;
        assert_eq!(usage.pages == 0, pages == 0);
        assert_eq!(usage.nodes == 0, nodes == 0);
        assert!(usage.pages <= pages && usage.page_bytes <= usage.pages * 4096);
        assert!(usage.nodes <= nodes && usage.edge_bytes <= usage.nodes * 256 * 8);
        engine.scheme().rename_table("one", "moved")?;
        let tx = engine.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("moved", 524)?.value()?, Some(524));
        drop(tx);
        engine.scheme().rename_table("moved", "one")?;
    }
    Ok(())
}

#[test]
fn cache_identity_and_capacity_are_local_to_each_engine() -> Result<()> {
    let a = limited(&folder()?, 32, 128)?;
    let b = limited(&folder()?, 1, 1)?;
    for (e, v) in [(&a, 11), (&b, 22)] {
        let mut tx = e.get_transaction()?;
        tx.insert("same", 0, v)?;
        tx.insert("same", 1, v + 1)?;
        tx.commit()?;
        assert_eq!(tx.select::<i32, i32>("same", 0)?.value()?, Some(v));
    }
    let before = a.cache_usage()?;
    assert!(before.nodes > 1);
    let mut tx = b.get_transaction()?;
    for v in 1..16 {
        tx.insert("same", 0, v)?;
        tx.insert("same", v + 100, v)?;
        tx.commit()?;
        assert_eq!(tx.select::<i32, i32>("same", 0)?.value()?, Some(v));
        assert_eq!(tx.select::<i32, i32>("same", v + 100)?.value()?, Some(v));
    }
    assert_eq!(a.cache_usage()?, before);
    assert_eq!(
        a.get_transaction()?
            .select::<i32, i32>("same", 0)?
            .value()?,
        Some(11)
    );
    assert_eq!(b.cache_usage()?.nodes, 1);
    assert!(limited(&folder()?, usize::MAX, 0).is_err());
    assert!(limited(&folder()?, 0, usize::MAX).is_err());
    Ok(())
}

#[test]
fn disk_scan_skips_without_decoding_and_can_resume_after_a_bad_key() -> Result<()> {
    let db = limited(&folder()?, 0, 1)?;
    let mut t = db.get_transaction()?;
    // The short keys are legal bytes but cannot be decoded as i32.
    t.insert("k", [0u8], 0)?;
    t.insert("k", 1i32, 1)?;
    t.insert("k", [128, 0, 0, 2, 0], 2)?;
    t.insert("k", 3i32, 3)?;
    t.insert("k", [255u8], 4)?;
    t.commit()?;
    for (scan, first, last) in [(Scan::default(), 1, 3), (Scan::default().backward(), 3, 1)] {
        let mut rows = t.scan::<i32, i32>("k", scan.skip(1))?;
        let row = rows.next().unwrap()?;
        assert_eq!((row.key, row.value()?), (first, Some(first)));
        assert!(rows.next().unwrap().is_err());
        let next = rows.next().unwrap()?;
        assert_eq!((next.key, next.value()?), (last, Some(last)));
        assert!(rows.next().unwrap().is_err());
        assert!(rows.next().is_none());
    }
    Ok(())
}
