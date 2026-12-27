use dbreeze::{DBreezeEngine, Result};
use std::time::Instant;

#[cfg(measure_alloc)]
fn memory() -> usize {
    bench_alloc::allocated()
}
#[cfg(not(measure_alloc))]
fn memory() -> usize {
    0
}

fn main() -> Result<()> {
    let mut seed = 11u32;
    let vectors = (0..10000i64)
        .map(|id| {
            (
                id,
                (0..16)
                    .map(|_| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        (seed >> 16) as f32 - 32768.
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    let data = (0..10000i32)
        .map(|i| ((i ^ i32::MIN).to_be_bytes(), format!("category{}", i % 100)))
        .collect::<Vec<_>>();
    for run in -1..5 {
        let e = DBreezeEngine::memory()?;
        let mut t = e.get_transaction()?;
        t.synchronize_tables(&["s", "v"])?;
        t.set_vector_table_parameters(
            "v",
            dbreeze::vector::VectorTableParameters {
                quantity_of_logical_processors_to_compute: 1,
                ..Default::default()
            },
        )?;
        let mut exact = [0u128; 100];
        let mut nearest = [0u128; 100];
        let before = memory();
        let start = Instant::now();
        for (id, text) in &data {
            t.text_insert("s", id, "", text)?;
        }
        t.commit()?;
        let text = start.elapsed().as_micros();
        let indexed = memory();
        let start = Instant::now();
        let mut matches = 0;
        for (i, sample) in exact.iter_mut().enumerate() {
            let since = Instant::now();
            let count = t
                .text_search("s", "", &format!("category{i}"), false)?
                .document_ids()
                .count();
            *sample = since.elapsed().as_nanos();
            assert_eq!(count, 100);
            matches += count;
        }
        let search = start.elapsed().as_micros();
        let searched = memory();
        let start = Instant::now();
        t.vectors_insert("v", &vectors)?;
        t.commit()?;
        let insert = start.elapsed().as_micros();
        let built = memory();
        let start = Instant::now();
        let mut found = 0;
        for (i, sample) in nearest.iter_mut().enumerate() {
            let k = i * 97;
            let since = Instant::now();
            let id = t.vectors_search_similar("v", &vectors[k].1, 1, true)?[0].0;
            *sample = since.elapsed().as_nanos();
            if id == k as i64 {
                found += 1;
            }
        }
        let query = start.elapsed().as_micros();
        let finished = memory();
        exact.sort_unstable();
        nearest.sort_unstable();
        if run >= 0 {
            println!(
                "rust,{run},{text},{search},{matches},{insert},{query},{found},{},{},{},{},{},{},{},{},{},{}",
                exact[49],
                exact[94],
                exact[98],
                nearest[49],
                nearest[94],
                nearest[98],
                indexed - before,
                searched - indexed,
                built - searched,
                finished - built
            );
        }
    }
    Ok(())
}
