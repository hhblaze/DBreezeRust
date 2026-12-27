use dbreeze::*;
fn main() -> Result<()> {
    let n = std::env::args()
        .nth(1)
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(10000);
    for run in -1..5 {
        let e = DBreezeEngine::memory()?;
        let mut tx = e.get_transaction()?;
        let start = std::time::Instant::now();
        for i in 0..n {
            tx.insert("perf", i, i)?;
        }
        tx.commit()?;
        let writes = start.elapsed().as_micros();
        let start = std::time::Instant::now();
        let mut sum = 0i64;
        for i in 0..n {
            sum += tx.select::<_, i32>("perf", i)?.value()?.unwrap() as i64;
        }
        if run >= 0 {
            println!("{n},{run},{writes},{},{sum}", start.elapsed().as_micros());
        }
    }
    Ok(())
}
