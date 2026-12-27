use dbreeze::{DBreezeEngine, Result, Row, Scan};

fn emit<'a>(name: &str, rows: impl Iterator<Item = Result<Row<'a, i32, i32>>>) -> Result<()> {
    let v = rows
        .map(|r| {
            let r = r?;
            Ok(format!(
                "{}:{}={}",
                r.table_name.as_deref().unwrap_or("-"),
                r.key,
                r.value()?.unwrap()
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    println!("{name} {}", v.join(","));
    Ok(())
}
fn main() -> Result<()> {
    let e = match std::env::args().nth(1) {
        None => DBreezeEngine::memory()?,
        Some(path) => DBreezeEngine::open(path)?,
    };
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["a", "b"])?;
    for k in [-2, -1, 0, 1, 3, 4, 5, 8, 16, 256, 257] {
        t.insert("a", k, k + 20)?;
    }
    for k in [2, 6, 7, 9] {
        t.insert("b", k, k + 40)?;
    }
    t.commit()?;
    for (name, reverse, from, to) in [("forward", false, 1, 8), ("backward", true, 8, 1)] {
        let scan = || {
            if reverse {
                Scan::default().backward()
            } else {
                Scan::default()
            }
        };
        let bounded = || scan().start(from, true)?.stop(to, false);
        for (op, q) in [
            ("all", scan()),
            ("from", scan().start(from, false)?),
            ("range", bounded()?),
            ("leading", bounded()?.leading(2)),
            ("skip", scan().skip(2)),
            ("skip-from", scan().start(from, false)?.skip(2)),
            ("prefix", scan().prefix(vec![128u8, 0, 0])?),
            ("closest", scan().closest_prefix(vec![128u8, 0, 0, 19])?),
        ] {
            emit(&format!("{name}-{op}"), t.scan("a", q)?)?;
        }
        emit(
            &format!("{name}-merge"),
            t.multi_scan(&["a", "b"], bounded()?)?,
        )?;
    }
    Ok(())
}
