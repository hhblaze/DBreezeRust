use dbreeze::{BlockAddress, DBreezeEngine, Result};
use std::time::Instant;
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let committed = args[2] == "journal";
    for run in -1..5 {
        let path = std::path::Path::new(&args[1]).join(run.to_string());
        let start = Instant::now();
        let db = DBreezeEngine::open(path)?;
        let t = db.get_transaction()?;
        let first = t.select::<_, String>("users", 1)?.value()?.unwrap();
        let ptr = t
            .select::<_, BlockAddress>("слова", "block")?
            .value()?
            .unwrap();
        let block = t.select_data_block_with_fixed_address::<String>("слова", ptr)?;
        let us = start.elapsed().as_micros();
        assert_eq!(first, if committed { "Боб" } else { "Alice" });
        assert_eq!(block, if committed { "updated" } else { "hello" });
        if run >= 0 {
            println!("{run},{us}");
        }
    }
    Ok(())
}
