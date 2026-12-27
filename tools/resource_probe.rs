use dbreeze::{DBreezeEngine, ResourceSettings as Settings, Resources, Result};
fn settings(i: i32) -> Settings {
    Settings {
        hold_in_memory: i & 1 != 0,
        hold_on_disk: i & 2 != 0,
        fast_updates: i & 4 != 0,
        insert_with_verification: i & 8 != 0,
        sorting_ascending: i & 16 != 0,
    }
}
fn value(v: Option<Vec<u8>>) -> String {
    v.map_or_else(
        || "-".into(),
        |bytes| bytes.iter().map(|b| format!("{b:02X}")).collect(),
    )
}
fn render(rows: impl IntoIterator<Item = (String, Option<Vec<u8>>)>) -> String {
    rows.into_iter()
        .map(|(k, v)| format!("{k}={}", value(v)))
        .collect::<Vec<_>>()
        .join(",")
}
fn dump(r: &Resources, p: &str, s: Settings) -> Result<()> {
    let names = ["", "a", "b", "a", "c", "x", "ю", "z", "i", "j"].map(|v| {
        if v.is_empty() {
            String::new()
        } else {
            format!("{p}{v}")
        }
    });
    let batch = r.select_many(names, s)?;
    let rows = r.select_starts_with(p, s)?;
    println!(
        "{p} {} {} {} {}",
        value(r.select_with_settings(&format!("{p}a"), s)?),
        batch.len(),
        render(batch),
        render(rows)
    );
    Ok(())
}
fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    {
        let engine = DBreezeEngine::open(&path)?;
        let r = engine.resources();
        for i in 0..32 {
            let p = format!("{i}/");
            let s = settings(i);
            let name = |suffix: &str| format!("{p}{suffix}");
            r.insert_many(
                [
                    (name("b"), vec![]),
                    (name("a"), vec![1]),
                    (name("ю"), vec![2]),
                ],
                Settings::default(),
            )?;
            r.insert(&name("c"), None::<i32>)?;
            r.insert_with_settings(&name("a"), [3], s)?;
            r.insert_many(
                [
                    (String::new(), vec![0]),
                    (name("x"), vec![4]),
                    (name("c"), vec![]),
                    (name("ю"), vec![2]),
                ],
                s,
            )?;
            r.insert_with_settings(&name("b"), None::<i32>, s)?;
            dump(&r, &p, s)?;
            r.insert_with_settings(&name("a"), [1], settings(10))?;
            r.insert_with_settings(&name("z"), None::<i32>, s)?;
            dump(&r, &p, s)?;
            r.insert_many(
                [
                    (String::new(), 1),
                    (name("i"), -i - 1),
                    (name("j"), i32::MAX - i),
                ],
                s,
            )?;
            dump(&r, &p, s)?;
            r.remove(&name("i"))?;
            r.remove_many([String::new(), name("a"), name("x"), name("a")])?;
            dump(&r, &p, s)?;
        }
    }
    let engine = DBreezeEngine::open(path)?;
    for i in 0..32 {
        dump(&engine.resources(), &format!("{i}/"), settings(i))?;
    }
    Ok(())
}
