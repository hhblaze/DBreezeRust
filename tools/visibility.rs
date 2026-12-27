#[path = "support/scan_store.rs"]
mod scan_store;
use dbreeze::{DBreezeEngine, Result, Row, Scan, Transaction};
fn rows<'a>(
    tag: &str,
    method: &str,
    iter: impl IntoIterator<Item = Result<Row<'a, String, i32>>>,
) -> Result<()> {
    let mut items = vec![];
    for row in iter {
        let r = row?;
        items.push(format!(
            "{}:{}={}",
            r.table_name.as_deref().unwrap_or("-"),
            r.key,
            r.value()?.unwrap()
        ));
    }
    println!("{tag} {method} {}", items.join(","));
    Ok(())
}
fn read(t: &mut Transaction<'_>, phase: &str, role: &str) -> Result<()> {
    for bits in 0..8 {
        t.read_visibility_scope_modifier_generate_new_table_for_read = bits & 1 != 0;
        t.read_visibility_scope_modifier_dirty_read = bits & 2 != 0;
        t.values_lazy_loading_is_on = bits & 4 != 0;
        // The default scan corresponds to both the short overload and
        // the longer overload with an explicit false scope.
        for scope in 0..3 {
            let tag = format!("{phase} {role} {bits} {scope}");
            let child = t.select_table("parent", 7, 0)?;
            for nested in [false, true] {
                if scope == 2 && !nested {
                    continue;
                }
                let owner = if nested { "child" } else { "main" };
                let label = format!("{tag} {owner}");
                for (backward, suffix, from, to) in
                    [(false, "F", "ab", "cc"), (true, "B", "cc", "ab")]
                {
                    let emit = |name: &str, q: Scan| -> Result<()> {
                        let method = format!("{name}{suffix}");
                        if nested {
                            rows(&label, &method, child.scan(q))
                        } else if name == "merge" {
                            rows(&label, &method, t.multi_scan(&["a", "b"], q)?)
                        } else {
                            rows(&label, &method, t.scan("a", q)?)
                        }
                    };
                    let mut scan = Scan::default();
                    if backward {
                        scan = scan.backward()
                    }
                    if scope == 1 {
                        scan = scan.with_read_visibility_scope()
                    }
                    emit("all", scan.clone())?;
                    emit("StartFrom", scan.clone().start(from, false)?)?;
                    let range = scan.clone().start(from, true)?.stop(to, false)?;
                    if nested {
                        emit("FromTo", range.leading(2))?;
                    } else {
                        emit("FromTo", range.clone())?;
                        emit("FromToLeading", range.clone().leading(2))?;
                        emit("merge", range)?;
                    }
                    emit("Skip", scan.clone().skip(2))?;
                    emit("SkipFrom", scan.clone().start(from, false)?.skip(1))?;
                    emit("StartsWith", scan.clone().prefix("b")?)?;
                    emit("StartsWithClosestToPrefix", scan.closest_prefix("bzz")?)?;
                }
            }
        }
    }
    Ok(())
}
fn check(e: &DBreezeEngine, t: &mut Transaction<'_>, phase: &str) -> Result<()> {
    read(t, phase, "owner")?;
    std::thread::scope(|s| {
        s.spawn(|| read(&mut e.get_transaction()?, phase, "reader"))
            .join()
            .unwrap()
    })
}
fn edit(t: &mut Transaction<'_>, delta: i32) -> Result<()> {
    t.insert("a", "bb", delta)?;
    t.insert("a", "be", delta + 1)?;
    t.remove_key("a", "bc")?;
    t.insert("b", "aa", delta + 2)?;
    t.insert("b", "bb", delta + 3)?;
    t.remove_key("b", "ab")?;
    let mut sub = t.insert_table("parent", 7, 0)?;
    sub.insert("bb", delta + 100)?;
    sub.insert("be", delta + 101)?;
    sub.remove_key("bc")?;
    Ok(())
}
fn widths(path: &str) -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    let e = scan_store::open(path)?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["m*"])?;
    t.insert("m1", "a", 11)?;
    t.insert("m1", "bb", 12)?;
    t.insert("m2", "c", 21)?;
    t.insert("m3", "y", 31)?;
    t.insert("m3", "z", 32)?;
    t.insert("m4", [0xc2_u8], 41)?;
    t.insert("m5", "€", 51)?;
    t.insert("m6", "�", 61)?;
    t.insert("m7", "a", 71)?;
    t.insert("m7", "z", 72)?;
    use dbreeze::data_types::{DbAscii, DbUnicode, DbUtf8, Decimal, DecimalBits};
    t.insert("m8", [65u8, 128], 81)?;
    t.insert("m9", "A?", 91)?;
    t.insert("m10", [0u8, 216], 101)?;
    t.insert("m11", DbUnicode::new("�"), 111)?;
    t.insert("m12", [0xadu8, 0x98, 0x96, 0x80], 121)?;
    t.insert("m13", 1f32, 131)?;
    t.insert("m14", [0x81u8, 0x44, 0, 0, 0, 0, 0, 0, 1], 141)?;
    t.insert("m15", 1f64, 151)?;
    let dec = |coefficient, scale| Decimal { coefficient, scale };
    t.insert("m16", dec(120, 2), 161)?;
    t.insert("m17", dec(12, 1), 171)?;
    t.insert(
        "m18",
        [
            0xdeu8, 3, 0x3b, 0x2e, 0x3c, 0x9f, 0xd0, 0x80, 0x3c, 0xe8, 0, 0, 1, 0, 1,
        ],
        181,
    )?;
    t.insert("m19", dec(1, 0), 191)?;
    t.insert("m20", DecimalBits([0, 0, 0, 1 << 31]), 201)?;
    t.insert("m21", dec(0, 0), 211)?;
    t.commit()?;
    scan_store::check_mixed(&e, path, "m1", "m2")?;
    for (name, tables) in [
        ("empty", &[][..]),
        ("missing", &["missing", "missing2"]),
        ("single", &["m1"]),
        ("mixed", &["m1", "m2"]),
        ("mixed2", &["m2", "m1"]),
        ("alias", &["m4", "m6"]),
        ("alias2", &["m6", "m4"]),
        ("order", &["m4", "m5"]),
        ("width", &["m2", "m4"]),
        ("dup", &["m3", "m7", "m7", "m3"]),
    ] {
        for (dir, q) in [
            (
                "F",
                Scan::default().start("a", true)?.stop("\u{10ffff}", true)?,
            ),
            (
                "B",
                Scan::default()
                    .backward()
                    .start("\u{10ffff}", true)?
                    .stop("a", true)?,
            ),
        ] {
            let mut rows = t.multi_scan::<String, i32>(tables, q)?;
            let mut result = Vec::new();
            for row in rows.by_ref() {
                match row {
                    Ok(r) => result.push(format!(
                        "{}:{}={}",
                        r.table_name.as_deref().unwrap(),
                        r.key,
                        r.value()?.unwrap()
                    )),
                    Err(e) => {
                        assert_eq!(
                            DBreezeException::from_io(&e).unwrap().code,
                            DBreezeErrorCode::DifferentKeySizes
                        );
                        result.push(format!("error={e}"));
                        break;
                    }
                }
            }
            assert!(rows.next().is_none());
            println!("{name} {dir} {}", result.join(","));
        }
    }
    fn typed<K: dbreeze::Key + dbreeze::Decode>(
        tx: &Transaction<'_>,
        label: &str,
        left: &str,
        right: &str,
        lo: K,
        hi: K,
    ) -> Result<()> {
        for (dir, q) in [
            ("F", Scan::default().start(&lo, true)?.stop(&hi, true)?),
            (
                "B",
                Scan::default().backward().start(hi, true)?.stop(lo, true)?,
            ),
        ] {
            let mut out = vec![];
            for row in tx.multi_scan::<K, i32>(&[left, right], q)? {
                let r = row?;
                out.push(format!(
                    "{}={}",
                    r.table_name.as_deref().unwrap(),
                    r.value()?.unwrap()
                ));
            }
            assert_eq!(out.len(), 2);
            println!("{label} {dir} {}", out.join(","));
        }
        Ok(())
    }
    typed(
        &t,
        "utf8",
        "m6",
        "m4",
        DbUtf8::new("a"),
        DbUtf8::new("\u{10ffff}"),
    )?;
    typed(
        &t,
        "ascii",
        "m8",
        "m9",
        DbAscii::new("A"),
        DbAscii::new("B"),
    )?;
    typed(
        &t,
        "utf16",
        "m11",
        "m10",
        DbUnicode::new("\0"),
        DbUnicode::new("\u{ffff}"),
    )?;
    typed(&t, "single1", "m12", "m13", 0f32, 10f32)?;
    typed(&t, "single2", "m13", "m12", 0f32, 10f32)?;
    typed(&t, "double1", "m14", "m15", 0f64, 10f64)?;
    typed(&t, "double2", "m15", "m14", 0f64, 10f64)?;
    typed(&t, "decimal", "m16", "m17", dec(0, 0), dec(2, 0))?;
    typed(&t, "decimal1", "m18", "m19", dec(0, 0), dec(2, 0))?;
    typed(&t, "decimal2", "m19", "m18", dec(0, 0), dec(2, 0))?;
    typed(
        &t,
        "zero1",
        "m20",
        "m21",
        DecimalBits::try_from(dec(-1, 0))?,
        DecimalBits::try_from(dec(1, 0))?,
    )?;
    typed(
        &t,
        "zero2",
        "m21",
        "m20",
        DecimalBits::try_from(dec(-1, 0))?,
        DecimalBits::try_from(dec(1, 0))?,
    )?;
    Ok(())
}
fn flags(t: &mut Transaction<'_>, phase: &str, role: &str) -> Result<()> {
    fn bits(t: &Transaction<'_>) -> u8 {
        u8::from(t.read_visibility_scope_modifier_generate_new_table_for_read)
            | u8::from(t.read_visibility_scope_modifier_dirty_read) << 1
            | u8::from(t.values_lazy_loading_is_on) << 2
    }
    fn set(t: &mut Transaction<'_>, flags: u8) {
        t.read_visibility_scope_modifier_generate_new_table_for_read = flags & 1 != 0;
        t.read_visibility_scope_modifier_dirty_read = flags & 2 != 0;
        t.values_lazy_loading_is_on = flags & 4 != 0;
    }
    fn observe(t: &Transaction<'_>) -> Result<String> {
        let mut result = vec![];
        for name in ["a", "b"] {
            for scoped in [false, true] {
                for k in [1i32, 2, 3] {
                    let r = if scoped {
                        t.select_with_read_visibility_scope::<_, i32>(name, k)?
                    } else {
                        t.select::<_, i32>(name, k)?
                    };
                    result.push(r.value()?.map_or_else(|| "-".into(), |v| v.to_string()));
                }
                let s = if scoped {
                    Scan::default().with_read_visibility_scope()
                } else {
                    Scan::default()
                };
                let mut rows = Vec::new();
                for r in t.scan::<i32, i32>(name, s)? {
                    let r = r?;
                    rows.push(format!("{}={}", r.key, r.value()?.unwrap()));
                }
                result.push(rows.join(","));
            }
        }
        Ok(result.join(";"))
    }
    println!("flags {phase} {role} initial {}", bits(t));
    for start in 0..8 {
        for next in 0..8 {
            set(t, start);
            let before = observe(t)?;
            set(t, next);
            println!(
                "flags {phase} {role} {start} {next} {} {before} {}",
                bits(t),
                observe(t)?
            );
        }
    }
    Ok(())
}
fn transitions(path: &str) -> Result<()> {
    let e = scan_store::open(path)?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["a", "b"])?;
    let compare = |t: &mut Transaction<'_>, phase: &str| -> Result<()> {
        flags(t, phase, "owner")?;
        std::thread::scope(|s| {
            s.spawn(|| flags(&mut e.get_transaction()?, phase, "reader"))
                .join()
                .unwrap()
        })
    };
    let edit = |t: &mut Transaction<'_>, mut n: i32| -> Result<()> {
        for name in ["a", "b"] {
            t.insert(name, 1, n)?;
            t.remove_key(name, 2)?;
            t.insert(name, 3, n + 1)?;
            n += 10;
        }
        Ok(())
    };
    compare(&mut t, "empty")?;
    for name in ["a", "b"] {
        t.insert(name, 1, 1)?;
        t.insert(name, 2, 2)?;
    }
    t.commit()?;
    scan_store::check_mixed(&e, path, "a", "b")?;
    compare(&mut t, "base")?;
    edit(&mut t, 30)?;
    compare(&mut t, "pending")?;
    t.rollback();
    compare(&mut t, "rolled")?;
    edit(&mut t, 50)?;
    compare(&mut t, "pending2")?;
    t.commit()?;
    compare(&mut t, "committed")
}
fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    if std::env::args().nth(2).as_deref() == Some("flags") {
        return transitions(&path);
    }
    if std::env::args().nth(2).as_deref() == Some("width") {
        return widths(&path);
    }
    let e = scan_store::open(&path)?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["a", "b", "parent"])?;
    for (i, k) in [
        "aa", "ab", "ac", "ba", "bb", "bc", "bd", "ca", "cb", "cc", "da",
    ]
    .into_iter()
    .enumerate()
    {
        t.insert("a", k, 1 + i as i32)?;
        t.insert_table("parent", 7, 0)?.insert(k, 101 + i as i32)?;
    }
    for (k, v) in [("ab", 201), ("bb", 202), ("be", 203), ("cb", 204)] {
        t.insert("b", k, v)?;
    }
    t.commit()?;
    scan_store::check_mixed(&e, &path, "a", "b")?;
    scan_store::check_mixed(&e, &path, "a", "parent")?;
    check(&e, &mut t, "base")?;
    edit(&mut t, 300)?;
    check(&e, &mut t, "pending")?;
    t.rollback();
    check(&e, &mut t, "rolled")?;
    edit(&mut t, 500)?;
    check(&e, &mut t, "pending2")?;
    t.commit()?;
    check(&e, &mut t, "committed")
}
