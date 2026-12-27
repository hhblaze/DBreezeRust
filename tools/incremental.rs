use dbreeze::{DBreezeEngine, Result};
use std::time::Instant;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let n: i32 = args[2].parse().unwrap();
    let key = n / 2;
    for run in -1..5 {
        let dir = std::path::Path::new(&args[1]).join(run.to_string());
        {
            let e = DBreezeEngine::open(&dir)?;
            let mut t = e.get_transaction()?;
            for i in 0..n {
                t.insert("t", i, vec![i as u8; 32])?;
            }
            t.commit()?;
        }
        let bytes = || -> Result<u64> {
            std::fs::read_dir(&dir)?
                .filter_map(|f| f.ok())
                .filter(|f| f.file_name().to_string_lossy().parse::<u64>().is_ok())
                .map(|f| Ok(f.metadata()?.len()))
                .sum()
        };
        let before = bytes()?;
        let (open, rollback, commits) = {
            let start = Instant::now();
            let e = DBreezeEngine::open(&dir)?;
            let mut t = e.get_transaction()?;
            assert_eq!(
                t.select::<_, Vec<u8>>("t", key)?.value()?,
                Some(vec![key as u8; 32])
            );
            let open = start.elapsed().as_micros();
            let start = Instant::now();
            t.insert("t", key, vec![12u8; 32])?;
            t.rollback();
            let rollback = start.elapsed().as_micros();
            assert_eq!(
                t.select::<_, Vec<u8>>("t", key)?.value()?,
                Some(vec![key as u8; 32])
            );
            let start = Instant::now();
            for i in 0..10u8 {
                t.insert("t", key, vec![i; 32])?;
                t.commit()?;
            }
            (open, rollback, start.elapsed().as_micros())
        };
        let growth = bytes()? - before;
        let e = DBreezeEngine::open(&dir)?;
        let t = e.get_transaction()?;
        assert_eq!(t.count("t")?, n as u64);
        assert_eq!(
            t.select::<_, Vec<u8>>("t", key)?.value()?,
            Some(vec![9u8; 32])
        );
        if run >= 0 {
            println!("{run},{open},{rollback},{commits},{before},{growth}");
        }
    }
    Ok(())
}
