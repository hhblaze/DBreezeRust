//! Allocation volume for WABI writes. Keep the fixture and validation
//! outside the counter interval. No elapsed time is measured here.
use dbreeze::{DBreezeEngine, Result, text_search::Document};

fn bytes() -> usize {
    bench_alloc::allocated()
}

fn main() -> Result<()> {
    let count = 10_000u32;
    let ids = (0..count).map(u32::to_be_bytes).collect::<Vec<_>>();
    let common = (1..=16)
        .map(|i| format!("token{i:02}"))
        .collect::<Vec<_>>()
        .join(" ");
    let old = format!("{common} old");
    let new = format!("{common} fresh");
    let batch = ids
        .iter()
        .map(|id| Document::new(id, "", &old))
        .collect::<Vec<_>>();
    for run in -1..5 {
        let engine = DBreezeEngine::memory()?;
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["w"])?;
        for phase in ["insert", "same", "replace", "batch", "clear"] {
            let start = bytes();
            match phase {
                "insert" | "same" => {
                    for id in &ids {
                        tx.text_insert("w", id, "", &old)?;
                    }
                }
                "replace" => {
                    for id in &ids {
                        tx.text_insert("w", id, "", &new)?;
                    }
                }
                "batch" => tx.text_batch("w", &batch)?,
                "clear" => {
                    for id in &ids {
                        tx.text_remove_all("w", id)?;
                    }
                }
                _ => unreachable!(),
            }
            tx.commit()?;
            let allocated = bytes() - start;
            let (before, after) = match phase {
                "replace" => (0, count),
                "clear" => (0, 0),
                _ => (count, 0),
            };
            for (word, n) in [
                ("old", before),
                ("fresh", after),
                ("token01", before + after),
            ] {
                let got = tx.text_search("w", "", word, false)?.document_ids().count();
                assert_eq!(got, n as usize, "{phase} {word}");
            }
            let terms = tx.text_get_searchables("w", &ids[0])?;
            assert_eq!(terms.len(), if phase == "clear" { 0 } else { 17 });
            assert!(allocated > 0);
            if run >= 0 {
                println!("{phase},{run},{count},{allocated}");
            }
        }
    }
    Ok(())
}
