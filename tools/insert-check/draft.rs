use dbreeze::{DBreezeEngine, Result};

fn key(i: u32) -> [u8; 84] {
    let mut k = [0; 84];
    k[..4].copy_from_slice(&(i / 2).to_be_bytes());
    k[83] = (i % 2) as u8;
    k
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let db = DBreezeEngine::open(&args[2])?;
    let mut tx = db.get_transaction()?;
    let sentinel = [255u8];
    const SIZE: usize = 2 * 1024 * 1024 + 19;
    match args[1].as_str() {
        "history-write" => {
            let held = tx.select::<_, Vec<u8>>("draft", sentinel)?.pin_snapshot();
            std::thread::scope(|s| {
                s.spawn(|| -> Result<()> {
                    let mut writer = db.get_transaction()?;
                    assert!(
                        writer
                            .insert("draft", sentinel, vec![9u8; SIZE])?
                            .was_updated
                    );
                    writer.commit()
                })
                .join()
                .unwrap()
            })?;
            assert!(held.value()?.unwrap() == vec![7; SIZE]);
            assert!(
                tx.select::<_, Vec<u8>>("draft", sentinel)?
                    .value()?
                    .unwrap()
                    == vec![9; SIZE]
            );
        }
        "history-read" => {
            assert_eq!(tx.count("draft")?, 1);
            assert!(
                tx.select::<_, Vec<u8>>("draft", sentinel)?
                    .value()?
                    .unwrap()
                    == vec![11; SIZE]
            );
        }
        "write" | "mixed" => {
            assert!(tx.insert("draft", sentinel, [10u8])?.was_updated);
            for i in 0..6144 {
                tx.insert("draft", key(i), [i as u8; 400])?;
            }
            // Revisit the first evicted branch before publication.
            assert_eq!(
                tx.select::<_, Vec<u8>>("draft", key(0))?.value()?.unwrap(),
                [0; 400]
            );
            assert!(tx.remove_key("draft", key(1))?);
            tx.insert("draft", key(1), [1u8; 400])?;
            tx.insert_part("draft", key(0), [17u8], 13)?;
            tx.insert_part("draft", key(0), [0u8], 13)?;
            if args[1] == "mixed" {
                // Force the atomic multi-block spill after direct appends.
                tx.insert("draft", [252u8], vec![7u8; 3 << 20])?;
                assert!(tx.remove_key("draft", [252u8])?);
            }
            tx.commit()?;
        }
        "before" => {
            assert_eq!(tx.count("draft")?, 1);
            assert_eq!(
                tx.select::<_, Vec<u8>>("draft", sentinel)?
                    .value()?
                    .unwrap(),
                [9]
            );
        }
        "after" => {
            assert_eq!(tx.count("draft")?, 6145);
            assert_eq!(
                tx.select::<_, Vec<u8>>("draft", sentinel)?
                    .value()?
                    .unwrap(),
                [10]
            );
            for i in 0..6144 {
                let expected = if i == 0 {
                    vec![7, 42]
                } else {
                    vec![i as u8; 400]
                };
                assert_eq!(
                    tx.select::<_, Vec<u8>>("draft", key(i))?.value()?.unwrap(),
                    expected
                );
            }
        }
        _ => panic!("unknown mode"),
    }
    Ok(())
}
