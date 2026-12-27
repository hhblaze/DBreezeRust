//! Allocation traffic for a transactional MEMORY update and commit.
use bench_alloc::allocated;
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    for count in [10_000_i32, 100_000, 1_000_000] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        let seed = [7u8; 32];
        for i in 0..count {
            tx.insert("t", i, seed.as_slice())?;
        }
        tx.commit()?;
        for (index, op) in ["full", "part", "growth"].into_iter().enumerate() {
            let key = count / 2 + index as i32;
            let mut link = tx
                .select::<i32, Vec<u8>>("t", key)?
                .link_to_value()
                .unwrap();
            let mut expected = seed.to_vec();
            for run in 0..6 {
                let size = match op {
                    "part" => 1,
                    "growth" => 33 + run,
                    _ => 32,
                };
                let data = vec![run as u8; size];
                let before = allocated();
                let result = if op == "part" {
                    tx.insert_part("t", key, data.as_slice(), 15)?
                } else {
                    tx.insert("t", key, data.as_slice())?
                };
                tx.commit()?;
                let bytes = allocated() - before;
                if op == "part" {
                    expected[15] = data[0];
                } else {
                    expected = data;
                }
                assert!(result.was_updated);
                assert_eq!(result.pointer == link, op != "growth");
                link = result.pointer;
                let row = tx.select::<_, Vec<u8>>("t", key)?;
                assert_eq!(row.link_to_value(), Some(link));
                assert_eq!(row.value_bytes()?, Some(expected.as_slice()));
                assert_eq!(tx.count("t")?, count as u64);
                if run > 0 {
                    println!("{count},{op},{},{bytes}", run - 1);
                }
            }
        }
        assert_eq!(
            tx.select::<_, Vec<u8>>("t", count / 2 + 3)?.value_bytes()?,
            Some(seed.as_slice())
        );
    }
    Ok(())
}
