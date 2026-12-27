//! Allocation traffic for consecutive insert batches in MEMORY.
//! The table exists before counters start, and verification runs afterwards.
use bench_alloc::allocated;
use dbreeze::{DBreezeEngine, Result};

// Older comparison rlibs only exposed select_direct_net8. Current builds
// resolve the inherent replay method before considering this extension.
#[cfg(any(replay, deletions, large_reads))]
#[allow(dead_code)]
trait HistoricalLinks {
    fn select_direct_replay_net8<K: dbreeze::Decode, V: dbreeze::Decode>(
        &self,
        name: &str,
        link: Option<&[u8]>,
    ) -> Result<Option<dbreeze::Net8DirectSelection<'_, K, V>>>;
}
#[cfg(any(replay, deletions, large_reads))]
impl HistoricalLinks for dbreeze::Transaction<'_> {
    fn select_direct_replay_net8<K: dbreeze::Decode, V: dbreeze::Decode>(
        &self,
        name: &str,
        link: Option<&[u8]>,
    ) -> Result<Option<dbreeze::Net8DirectSelection<'_, K, V>>> {
        self.select_direct_net8(name, link)
    }
}

// Offset 2 in Oracle main-memory 18000..18002. Measure reading the key
// and a small cross-page slice. Do not fetch the complete value.
#[cfg(large_reads)]
fn main() -> Result<()> {
    for units in [8usize, 12, 16, 17, 32] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        let len = units * 65537 - 106;
        let data = (0..len + 3)
            .map(|i| (i * 13 + (i >> 10)) as u8)
            .collect::<Vec<_>>();
        tx.insert("t", 257u16, &data[..len])?;
        tx.insert("t", 258u16, &data[len..])?;
        tx.commit()?;
        for trial in 0..6 {
            let before = allocated();
            let result = tx.select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[2]));
            let available = match result {
                Ok(Some(selected)) => {
                    let row = selected.row;
                    let part = row.get_value_part(64 + 4084 - units, 17)?.unwrap();
                    assert_eq!(part, data[4084..4101]);
                    assert_eq!(row.key_net8()?.unwrap().len(), units);
                    assert!(!row.is_value_loaded());
                    true
                }
                Err(e) if units > 16 && e.kind() == std::io::ErrorKind::InvalidData => false,
                Err(e) => return Err(e),
                Ok(None) => panic!("missing direct result"),
            };
            let bytes = allocated() - before;
            if trial > 0 {
                println!("{},partial,{},{bytes},{available}", units << 16, trial - 1);
            }
        }
    }
    Ok(())
}

// Oracle main-memory samples 1517, 1523 and 1525 at offset 4. The
// checksum after each measurement also guards against a skipped read.
#[cfg(replay)]
fn main() -> Result<()> {
    for (count, length, checksum) in [
        (257u16, 5204, 10424761106964678282u64),
        (1024, 20572, 3730751273562879452),
        (4096, 16560, 11957742167659582109),
    ] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        for i in 0..count {
            tx.insert("rows", i, i32::from(i) + 1)?;
        }
        tx.commit()?;
        for trial in 0..6 {
            let before = allocated();
            let row = tx
                .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("rows", Some(&[4]))?
                .unwrap();
            let key = row.row.key_net8()?.unwrap();
            let bytes = allocated() - before;
            assert_eq!(key.len(), length);
            assert_eq!(
                key.iter().fold(0u64, |acc, &b| acc
                    .wrapping_mul(31)
                    .wrapping_add(u64::from(b))),
                checksum
            );
            if trial > 0 {
                println!("{count},0,{},{bytes}", trial - 1);
            }
        }
    }
    Ok(())
}

// Each deletion series starts after the same ordered load. Direct
// reads happen after sampling. Older libraries can lack this layout.
#[cfg(deletions)]
fn main() -> Result<()> {
    for mode in ["clear", "delete", "replace"] {
        for count in [1u16, 32, 256, 257, 4096, 5000] {
            for trial in 0..6 {
                let db = DBreezeEngine::memory()?;
                let mut tx = db.get_transaction()?;
                for i in 0..count {
                    tx.insert("t", i, i32::from(i) + 1)?;
                }
                tx.commit()?;
                let before = allocated();
                if mode == "clear" {
                    tx.remove_all_keys("t")?;
                } else {
                    for i in 0..count {
                        assert!(tx.remove_key("t", i)?);
                        if mode == "replace" {
                            tx.insert("t", i, -i32::from(i) - 1)?;
                        }
                    }
                }
                tx.commit()?;
                let bytes = allocated() - before;
                let replace = mode == "replace";
                assert_eq!(tx.count("t")?, if replace { count.into() } else { 0 });
                if replace {
                    for i in 0..count {
                        assert_eq!(
                            tx.select::<_, i32>("t", i)?.value()?,
                            Some(-i32::from(i) - 1)
                        );
                    }
                }
                // In 1.143 the writer keeps its root after Commit. Only
                // a new transaction can replay the truncated root value.
                #[cfg(check_links)]
                {
                    use dbreeze::utils::FieldError;
                    let error = tx
                        .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))
                        .err()
                        .unwrap();
                    assert_eq!(
                        FieldError::from_io(&error),
                        Some(FieldError::ArgumentOutOfRange)
                    );
                    assert!(
                        tx.select_direct_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
                            .is_none()
                    );
                }
                drop(tx);
                let tx = db.get_transaction()?;
                #[cfg(check_links)]
                assert!(
                    tx.select_direct_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))?
                        .is_none()
                );
                let accessible = tx
                    .select_direct_replay_net8::<Vec<u8>, Vec<u8>>("t", Some(&[1]))
                    .is_ok_and(|r| r.is_some());
                if trial > 0 {
                    println!("{count},{mode},{},{bytes},{accessible}", trial - 1);
                }
            }
        }
    }
    Ok(())
}

#[cfg(not(any(replay, deletions, large_reads)))]
fn main() -> Result<()> {
    for count in [1i32, 16, 64, 128, 257, 512, 10_000] {
        for step in [1, 16, count]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
        {
            if step > count {
                continue;
            }

            for trial in 0..6 {
                let db = DBreezeEngine::memory()?;
                let mut tx = db.get_transaction()?;
                let value = [7u8; 32];
                tx.insert("t", -1_i32, value.as_slice())?;
                tx.commit()?;
                let before = allocated();
                for i in 0..count {
                    tx.insert("t", i, value.as_slice())?;
                    if (i + 1) % step == 0 || i + 1 == count {
                        tx.commit()?;
                    }
                }
                let bytes = allocated() - before;
                assert_eq!(tx.count("t")?, count as u64 + 1);
                for i in -1..count {
                    let row = tx.select::<_, Vec<u8>>("t", i)?;
                    assert_eq!(row.value_bytes()?, Some(value.as_slice()));
                }
                if trial > 0 {
                    println!("{count},{step},{},{bytes}", trial - 1);
                }
            }
        }
    }
    Ok(())
}
