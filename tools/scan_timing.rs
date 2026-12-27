#[path = "support/scan_store.rs"]
mod scan_store;
use dbreeze::{DBreezeEngine, Result, Row, Scan};

type Stream<'a> = Box<dyn Iterator<Item = Result<Row<'a, i32, i32>>> + 'a>;

fn run(e: &DBreezeEngine, bits: i32) -> Result<()> {
    let [a, b, p, m, empty] = ["a", "b", "p", "m", "e"].map(|suffix| format!("s{bits}{suffix}"));
    {
        let mut t = e.get_transaction()?;
        t.synchronize_tables(&["s*"])?;
        for i in [1, 3, 5, 7] {
            t.insert(&a, i, i)?;
            t.insert_table(&p, 7, 0)?.insert(i, i + 10)?;
            t.insert(&b, i, i + 20)?;
        }
        t.insert(&empty, 1, 1)?;
        t.remove_key(&empty, 1)?;
        t.commit()?;
    }
    let mut r = e.get_transaction()?;
    r.read_visibility_scope_modifier_generate_new_table_for_read = bits & 1 != 0;
    r.read_visibility_scope_modifier_dirty_read = bits & 2 != 0;
    r.values_lazy_loading_is_on = bits & 4 != 0;
    let child = r.select_table(&p, 7, 0)?;
    let mut active = Vec::new();
    for scoped in [false, true] {
        let mut plain = Scan::default();
        if scoped {
            plain = plain.with_read_visibility_scope()
        }
        let reverse = plain.clone().backward();
        let forward = plain.clone().start(0, true)?.stop(9, true)?;
        let backward = reverse.clone().start(9, true)?.stop(0, true)?;
        for (name, q) in [
            ("allF", &plain),
            ("allB", &reverse),
            ("boundF", &forward),
            ("boundB", &backward),
            ("mergeF", &forward),
            ("mergeB", &backward),
            ("childF", &plain),
            ("childB", &reverse),
            ("empty", &plain),
            ("missing", &plain),
        ] {
            for steps in 0..=1 {
                let mut it: Stream<'_> = match name {
                    "childF" | "childB" => Box::new(child.scan(q.clone())),
                    "mergeF" | "mergeB" => Box::new(r.multi_scan(&[&a, &b], q.clone())?),
                    "empty" => Box::new(r.scan(&empty, q.clone())?),
                    "missing" => Box::new(r.scan(&m, q.clone())?),
                    _ => Box::new(r.scan(&a, q.clone())?),
                };
                if steps > 0 {
                    it.next().transpose()?;
                }
                active.push((format!("{bits} {} {steps} {name}", u8::from(scoped)), it));
            }
        }
    }
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut t = e.get_transaction()?;
            t.synchronize_tables(&["s*"])?;
            for i in [2, 3, 6] {
                t.insert(&a, i, i + 100)?;
                t.insert_table(&p, 7, 0)?.insert(i, i + 110)?;
                t.insert(&b, i, i + 120)?;
            }
            t.remove_key(&a, 5)?;
            t.remove_key(&b, 5)?;
            t.insert_table(&p, 7, 0)?.remove_key(5)?;
            t.insert(&empty, 1, 41)?;
            t.insert(&m, 1, 51)?;
            t.commit()
        })
        .join()
        .unwrap()
    })?;
    for (tag, it) in active {
        let mut data = vec![];
        for row in it {
            let row = row?;
            data.push(format!(
                "{}:{}={}",
                row.table_name.as_deref().unwrap_or("-"),
                row.key,
                row.value()?.unwrap()
            ));
        }
        println!("{tag} [{}]", data.join(","));
    }
    Ok(())
}
fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    let e = scan_store::open(&path)?;
    for bits in 0..8 {
        run(&e, bits)?;
        scan_store::check_mixed(&e, &path, &format!("s{bits}a"), &format!("s{bits}b"))?;
        scan_store::check_mixed(&e, &path, &format!("s{bits}a"), &format!("s{bits}p"))?;
    }
    Ok(())
}
