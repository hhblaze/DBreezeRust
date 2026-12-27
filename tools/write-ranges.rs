//! Timed direct StorageLayer cycles. Verification is excluded from all four phases.
use dbreeze::{
    Configuration, Result,
    storage::{Storage, StorageLayer, TrieSettings},
};
use std::{path::Path, time::Instant};

#[cfg(measure_alloc)]
use bench_alloc::allocated;
#[cfg(not(measure_alloc))]
fn allocated() -> usize {
    0
}

fn run(folder: &Path, mode: &str, pass: i32) -> Result<()> {
    let repeated = mode.ends_with("one");
    let file = folder.join(pass.to_string()).join("10000001");
    let config = Configuration {
        folder: mode
            .starts_with("disk")
            .then(|| file.parent().unwrap().to_owned()),
        ..Default::default()
    };
    let mut store = StorageLayer::new(file, TrieSettings::default(), config)?;
    let mut base = [0u8; 4096];
    store.table_write_to_the_end(&base)?;
    store.commit()?;
    for turn in 0..16 {
        let edit = [turn + 1, 41, 52];
        let offset = |i: usize| if repeated { 0 } else { i * 197 % 501 * 5 };
        let mut next = base;
        for i in 0..501 {
            let at = offset(i);
            next[at..at + 3].copy_from_slice(&edit);
        }
        let bytes = allocated();
        let start = Instant::now();
        for i in 0..500 {
            store.table_write_by_offset(64 + offset(i), &edit)?;
        }
        let staged = start.elapsed().as_nanos();
        let start = Instant::now();
        store.table_write_by_offset(64 + offset(500), &edit)?;
        let flushed = start.elapsed().as_nanos();
        let start = Instant::now();
        store.transactional_commit()?;
        let prepared = start.elapsed().as_nanos();
        let mut used = allocated() - bytes;
        assert_eq!(store.table_read(false, 64, next.len())?, next);
        assert_eq!(store.table_read(true, 64, base.len())?, base);
        let bytes = allocated();
        let start = Instant::now();
        if turn % 2 == 0 {
            store.transactional_rollback()?;
        } else {
            store.transactional_commit_is_finished()?;
        }
        let finish = start.elapsed().as_nanos();
        used += allocated() - bytes;
        if turn % 2 != 0 {
            base = next;
        }
        assert_eq!(store.table_read(false, 64, base.len())?, base);
        assert_eq!(store.table_read(true, 64, base.len())?, base);
        let sum: u64 = base.iter().map(|&b| u64::from(b)).sum();
        println!("{pass},{turn},{staged},{flushed},{prepared},{finish},{used},{sum}");
    }
    Ok(())
}

// Sample separately from timings, including capacity retained between cycles
// and after closing a layer whose public metadata is still accessible.
#[cfg(measure_alloc)]
fn lifetime() -> Result<()> {
    use bench_alloc::allocation_totals;
    use dbreeze::storage::Net8StorageLayer;
    let live = || {
        let (allocated, freed) = allocation_totals();
        allocated - freed
    };
    for trial in 0..=5 {
        let start = live();
        let mut layer = Net8StorageLayer::new(
            "memory",
            Some(TrieSettings::default()),
            Some(Configuration::default()),
        )?;
        layer.table_write_to_the_end(Some(&[0; 16384]))?;
        layer.commit()?;
        let initial = live();
        let mut retained = [0; 3];
        for (index, batches) in [1, 4, 1].into_iter().enumerate() {
            for batch in 0..batches {
                for i in 0..501 {
                    let pos = 64 + (batch * 501 + i * 197 % 501) * 5;
                    layer.table_write_by_offset(i64::from(pos), Some(&[1, 2, 3]))?;
                }
            }
            if index == 1 {
                layer.rollback()?;
            } else {
                layer.commit()?;
            }
            retained[index] = live() - initial;
        }
        layer.try_table_dispose_net8()?;
        let closed = live() - start;
        drop(layer);
        let dropped = live() - start;
        if trial != 0 {
            let [first, large, reused] = retained;
            println!("{trial},{first},{large},{reused},{closed},{dropped}");
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    #[cfg(measure_alloc)]
    if args.get(1).map(String::as_str) == Some("--lifetime") {
        return lifetime();
    }
    for pass in 0..=5 {
        run(Path::new(&args[1]), &args[2], pass)?;
    }
    Ok(())
}
