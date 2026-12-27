use dbreeze::{DBreezeEngine, Result, Scan};
use std::io::{self, Write};

const COUNT: u32 = 262_144;
const BATCH: u32 = 4096;
const MIDDLE: u32 = COUNT / 2;

fn bytes(key: u32, revision: u32) -> [u8; 256] {
    let mut data = [0; 256];
    for (i, dst) in data.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        dst[..4].copy_from_slice(&revision.to_le_bytes());
        dst[4..].copy_from_slice(&(key ^ i as u32).to_le_bytes());
    }
    data
}

fn sample(stage: &str, commits: u32) -> Result<()> {
    println!("SAMPLE {stage} {commits} -");
    io::stdout().flush()?;
    let mut ack = String::new();
    io::stdin().read_line(&mut ack)?;
    assert_eq!(ack.trim(), "ok");
    Ok(())
}

fn write(db: &DBreezeEngine) -> Result<()> {
    for start in (0..COUNT).step_by(BATCH as usize) {
        {
            let mut writer = db.get_transaction()?;
            for key in start..start + BATCH {
                writer.insert("t", key, bytes(key, 1).as_slice())?;
            }
            writer.commit()?;
        }
        let commits = start / BATCH + 1;
        if matches!(commits, 1 | 16 | 32 | 64) {
            sample("write", commits)?;
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[2].as_str();
    let db = DBreezeEngine::open(&args[1])?;
    {
        let tx = db.get_transaction()?;
        if mode == "verify" {
            let mut scan = tx.scan::<u32, Vec<u8>>("t", Scan::default().eager())?;
            for key in 0..COUNT {
                let row = scan.next().unwrap()?;
                assert_eq!(row.key, key);
                assert_eq!(row.value_bytes()?, Some(bytes(key, 1).as_slice()));
            }
            assert!(scan.next().is_none());
            return Ok(());
        }
        let mut copy = None;
        let mut cursor = None;
        let mut live = None;
        let select = || tx.select::<_, Vec<u8>>("t", MIDDLE);
        let held = match mode {
            "idle" => None,
            "owned" => {
                copy = select()?.value()?;
                None
            }
            "missing" => Some(tx.select("t", COUNT + 1)?),
            "live" | "live-loaded" => {
                let result = tx.select_live_value::<_, Vec<u8>>("t", MIDDLE)?;
                assert!(result.exists() && !result.is_value_loaded());
                if mode == "live-loaded" {
                    assert_eq!(result.value_bytes()?, Some(bytes(MIDDLE, 0).as_slice()));
                }
                live = Some(result);
                None
            }
            "lazy" => Some(select()?),
            "committed" => Some(tx.select_committed("t", MIDDLE)?),
            "snapshot" => Some(tx.select_snapshot("t", MIDDLE)?),
            "scoped" => Some(tx.select_with_read_visibility_scope("t", MIDDLE)?),
            "loaded" => {
                let r = select()?;
                assert_eq!(r.value_bytes()?, Some(bytes(MIDDLE, 0).as_slice()));
                Some(r)
            }
            "pin" => Some(select()?.pin_snapshot()),
            "cursor" => {
                let mut it = tx.select_forward::<u32, Vec<u8>>("t")?;
                assert_eq!(it.next().unwrap()?.key, 0);
                cursor = Some(it);
                None
            }
            _ => panic!("unknown mode"),
        };
        sample("held", 0)?;
        std::thread::scope(|s| s.spawn(|| write(&db)).join().unwrap())?;
        if let Some(row) = held {
            if mode == "missing" {
                assert!(!row.exists());
            } else {
                let rev = u32::from(!matches!(mode, "loaded" | "pin" | "snapshot"));
                assert_eq!(row.value_bytes()?, Some(bytes(MIDDLE, rev).as_slice()));
            }
        }
        if let Some(value) = copy {
            assert_eq!(value, bytes(MIDDLE, 0));
        }
        if let Some(result) = live {
            let revision = u32::from(mode == "live");
            assert_eq!(
                result.value_bytes()?,
                Some(bytes(MIDDLE, revision).as_slice())
            );
            assert!(result.is_value_loaded());
        }
        if let Some(mut rows) = cursor {
            let row = rows.next().unwrap()?;
            assert_eq!(row.key, 1);
            let value = row.value()?.unwrap();
            let rev = u32::from_le_bytes(value[..4].try_into().unwrap());
            assert!(rev <= 1);
            assert_eq!(value, bytes(1, rev));
            println!("CURSOR {rev}");
        }
        assert_eq!(select()?.value_bytes()?, Some(bytes(MIDDLE, 1).as_slice()));
    }
    sample("released", 64)
}
