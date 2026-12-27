//! Windows MEMORY profile with the original 512-row transaction size.
use dbreeze::{DBreezeEngine, Result};
use std::time::Instant;

#[cfg(measure_alloc)]
use bench_alloc::allocated;
#[cfg(not(measure_alloc))]
fn allocated() -> usize {
    0
}

const SIZE: i32 = 512;
const WINDOW: usize = 128;
const VALUE: [u8; 8] = [7; 8];
const TABLE: &str = "work";

fn write(db: &DBreezeEngine, windows: usize, pass: usize) -> Result<()> {
    for w in 0..windows {
        let mut times = [0u64; WINDOW];
        let mut commits = 0u64;
        let mut inserts = 0u64;
        let before = allocated();
        let start = Instant::now();
        for (i, time) in times.iter_mut().enumerate() {
            let first = 1 + (w * WINDOW + i) as i32 * SIZE;
            let tick = Instant::now();
            let mut tx = db.get_transaction()?;
            let inserting = Instant::now();
            for key in first..first + SIZE {
                tx.insert(TABLE, key, VALUE.as_slice())?;
            }
            inserts += inserting.elapsed().as_nanos() as u64;
            let committing = Instant::now();
            tx.commit()?;
            commits += committing.elapsed().as_nanos() as u64;
            drop(tx);
            *time = tick.elapsed().as_nanos() as u64;
        }
        let total = start.elapsed().as_nanos();
        let bytes = allocated() - before;
        times.sort_unstable();
        let rows = (w + 1) * WINDOW * SIZE as usize;
        println!(
            "{pass},{rows},{total},{inserts},{commits},{},{},{},{bytes}",
            times[63], times[121], times[126]
        );
    }
    let fresh = db.get_transaction()?;
    let count = (windows * WINDOW) as i32 * SIZE;
    assert_eq!(fresh.count(TABLE)?, count as u64 + 2);
    for last in (SIZE..=count).step_by(SIZE as usize) {
        for key in [last - SIZE + 1, last] {
            assert_eq!(
                fresh.select::<_, Vec<u8>>(TABLE, key)?.value()?.unwrap(),
                VALUE
            );
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let hold = args.next().unwrap() == "held";
    let windows = args.next().unwrap().parse::<usize>().unwrap();
    for pass in 0..=5 {
        let db = DBreezeEngine::memory()?;
        {
            let mut seed = db.get_transaction()?;
            for key in [-1, 0] {
                seed.insert(TABLE, key, VALUE.as_slice())?;
            }
            seed.commit()?;
        }
        let reader = hold.then(|| db.get_transaction()).transpose()?;
        let mut scan = reader
            .as_ref()
            .map(|r| r.select_forward::<i32, Vec<u8>>(TABLE))
            .transpose()?;
        if let Some(rows) = scan.as_mut() {
            assert_eq!(rows.next().unwrap()?.key, -1);
        }
        std::thread::scope(|s| s.spawn(|| write(&db, windows, pass)).join().unwrap())?;
        if let Some(mut rows) = scan {
            let second = rows.next().unwrap()?;
            assert_eq!(second.key, 0);
            assert_eq!(second.value()?.unwrap(), VALUE);
            assert!(rows.next().is_none());
        }
    }
    Ok(())
}
