use dbreeze::{
    Configuration, DBreezeEngine, Result, Transaction,
    text_search::{
        Net8TextBlock as Block, Net8TextSearchTable as Table, TextSearchConfiguration,
        WabiStreamCrypto,
    },
    utils::FieldError,
};
use std::sync::Arc;
fn read(s: &mut Table<'_, '_>, b: &Block) -> Result<String> {
    Ok(s.document_ids(b)?
        .map(|v| v.map(|id| id[0].to_string()))
        .collect::<Result<Vec<_>>>()?
        .join(","))
}
fn show(out: Result<String>) -> String {
    match out {
        Ok(ids) => format!("[{ids}]"),
        Err(e) => match FieldError::from_io(&e) {
            Some(kind) => kind.exception_name().into(),
            None if e.to_string().contains("TextSearchTable constructor") => "Exception".into(),
            None => panic!("unexpected error {e}"),
        },
    }
}
fn result(s: &mut Table<'_, '_>, b: &Block) -> String {
    format!("{} {}", show(read(s, b)), s.search_criteria_is_noisy as u8)
}
fn data(db: &DBreezeEngine) -> Result<()> {
    let mut t = db.get_transaction()?;
    for (id, words) in [
        (11, "all alpha red"),
        (23, "all alphabet green"),
        (35, "all alpine blue"),
        (47, "all alpha green red"),
        (59, "all alphabet blue"),
        (71, "all alps blue red"),
        (83, "all betamax green"),
        (95, "all beta red"),
        (107, "all alp"),
    ] {
        t.text_insert("s", &[id], "", words)?;
    }
    t.commit()
}
fn groups(t: &Transaction<'_>, m: &str) -> Result<()> {
    let words = [
        None,
        Some(""),
        Some("ab"),
        Some("alp"),
        Some("alpha"),
        Some("ALP   beta"),
        Some("blue alps"),
        Some("none"),
        Some("alp\t"),
        Some("two words"),
    ];
    for and in [true, false] {
        let mut n = 0;
        for prefix in words {
            for exact in words {
                let mut s = t.text_search_table_net8("s")?;
                let a = s.block(prefix, exact, and, false);
                let b = if and {
                    s.block_and(prefix, exact, false)
                } else {
                    s.block_or(prefix, exact, false)
                };
                let c = if and {
                    s.block_and_words([prefix, None], [exact, None], false)
                } else {
                    s.block_or_words([prefix, None], [exact, None], false)
                };
                println!(
                    "group {m} {} {n} {} {} {}",
                    and as u8,
                    result(&mut s, &a),
                    result(&mut s, &b),
                    result(&mut s, &c)
                );
                n += 1;
            }
        }
    }
    for op in 0..4 {
        for left in 0..3 {
            for right in 0..7 {
                for skip in [false, true] {
                    for and in [false, true] {
                        let mut s = t.text_search_table_net8("s")?;
                        let a = s.block(
                            None,
                            Some(if left == 0 { "red" } else { "x" }),
                            true,
                            left == 2,
                        );
                        let b = match right {
                            0 => Some(s.block(Some("alp"), Some("green"), and, false)),
                            1 => Some(s.block(Some("x"), None, and, true)),
                            2 => {
                                let first = s.block(None, Some("blue"), true, false);
                                Some(s.or_words(&first, Some(""), Some("green"), true, false)?)
                            }
                            3 => Some(if and {
                                Block::block_and(Some("alp"), Some("green"))
                            } else {
                                Block::block_or(Some("alp"), Some("green"))
                            }),
                            _ => None,
                        };
                        let out = if right >= 5 {
                            let text = Some(if right == 5 { "alp" } else { "x" });
                            let full = Some(if right == 5 { "green" } else { "" });
                            match op {
                                0 => s.and_words(&a, text, full, and, skip),
                                1 => s.or_words(&a, text, full, and, skip),
                                2 => s.xor_words(&a, text, full, and, skip),
                                _ => s.exclude_words(&a, text, full, and, skip),
                            }
                        } else {
                            match op {
                                0 => s.and(&a, b.as_ref(), skip),
                                1 => s.or(&a, b.as_ref(), skip),
                                2 => s.xor(&a, b.as_ref(), skip),
                                _ => s.exclude(&a, b.as_ref(), skip),
                            }
                        };
                        let ids = show(out.and_then(|b| read(&mut s, &b)));
                        println!(
                            "join {m} {op} {left} {right} {} {} {ids} {}",
                            skip as u8, and as u8, s.search_criteria_is_noisy as u8
                        );
                    }
                }
            }
        }
    }
    Ok(())
}
fn state(t: &Transaction<'_>, m: &str) -> Result<()> {
    for direct in [false, true] {
        for limit in [-1, 0, 1, 2, 3, 4, 99] {
            let mut s = if direct {
                Table::new(Some(t), Some("s"))?
            } else {
                t.text_search_table_net8("s")?
            };
            let tag = format!("{m} {} {limit}", direct as u8);
            println!(
                "initial {tag} {} {} {} {} {}",
                s.descending as u8,
                s.search_criteria_is_noisy as u8,
                s.noisy_quantity,
                s.external_document_id_start.is_none() as u8,
                s.external_document_id_stop.is_none() as u8
            );
            s.noisy_quantity = limit;
            let exact = s.block_and(None, Some("alp"), false);
            let prefix = s.block_or(Some("alp"), None, false);
            let all = s.block_and(None, Some("all"), false);
            println!(
                "origin {tag} {} {} {}",
                result(&mut s, &all),
                result(&mut s, &exact),
                result(&mut s, &prefix)
            );
            s.external_document_id_start = Some(vec![84]);
            s.external_document_id_stop = Some(vec![35]);
            println!(
                "late {tag} {} {}",
                result(&mut s, &all),
                result(&mut s, &prefix)
            );
            s.search_criteria_is_noisy = false;
            s.noisy_quantity = 100;
            let repeated = s.block_and(Some("alp"), None, false);
            println!(
                "repeat {tag} {} {} {}",
                result(&mut s, &all),
                result(&mut s, &prefix),
                result(&mut s, &repeated)
            );
            s.external_document_id_start = None;
            s.external_document_id_stop = None;
            s.descending = false;
            println!(
                "ascending {tag} {} {} {}",
                result(&mut s, &all),
                result(&mut s, &prefix),
                result(&mut s, &repeated)
            );
            let mut second = t.text_search_table_net8("s")?;
            second.noisy_quantity = limit;
            let ex = second.block_and(None, Some("alp"), false);
            let before = result(&mut second, &ex);
            let pr = second.block_or(Some("alp"), None, false);
            println!(
                "promote {tag} {before} {} {}",
                result(&mut second, &pr),
                result(&mut second, &ex)
            );
        }
    }
    for desc in [false, true] {
        let ranges = [-1, 1, 11, 22, 47, 83, 107, 115];
        for start in ranges {
            for stop in ranges {
                let mut s = t.text_search_table_net8("s")?;
                s.descending = desc;
                if start >= 0 {
                    s.external_document_id_start = Some(vec![start as u8]);
                }
                if stop >= 0 {
                    s.external_document_id_stop = Some(vec![stop as u8]);
                }
                let all = s.block_and(None, Some("all"), false);
                let x = result(&mut s, &all);
                let prefix = s.block_or(Some("alp"), None, false);
                println!(
                    "range {m} {} {start} {stop} {x} {}",
                    desc as u8,
                    result(&mut s, &prefix)
                );
            }
        }
    }
    Ok(())
}
fn invalid(t: &Transaction<'_>, m: &str) -> Result<()> {
    let mut s = t.text_search_table_net8("missing")?;
    let a = s.block(Some("alp"), None, true, false);
    println!(
        "absent {m} {} {} {}",
        show(read(&mut s, &a)),
        show(t.text_search_table_net8("").map(|_| String::new())),
        show(Table::new(None, Some("s")).map(|_| String::new()))
    );
    for and in [true, false] {
        let mut s = t.text_search_table_net8("s")?;
        let a = s.block(Some("alp"), None, true, false);
        let mut second = t.text_search_table_net8("s")?;
        let other = second.block(Some("alp"), None, true, false);
        let make = if and {
            Block::block_and
        } else {
            Block::block_or
        };
        let detached = make(Some(""), Some("red"));
        let invalid = make(None, Some(""));
        let r1 = show(read(&mut s, &detached));
        let r2 = show(s.or(&a, Some(&other), false).and_then(|b| read(&mut s, &b)));
        let r3 = show(
            s.and(&a, Some(&detached), false)
                .and_then(|b| read(&mut s, &b)),
        );
        let r4 = show(read(&mut s, &detached));
        let r5 = show(
            second
                .and(&other, Some(&detached), false)
                .and_then(|b| read(&mut second, &b)),
        );
        let r6 = show(
            s.or(&a, Some(&invalid), false)
                .and_then(|b| read(&mut s, &b)),
        );
        println!("ownership {m} {} {r1} {r2} {r3} {r4} {r5} {r6}", and as u8);
    }
    Ok(())
}
fn main() -> Result<()> {
    for encrypted in [false, true] {
        let db = DBreezeEngine::with_config(Configuration {
            text_search_config: TextSearchConfiguration {
                maximal_word_size: 50,
                quantity_of_words_in_block: 3,
                minimal_block_reserve_in_bytes: 128,
                use_text_encryptor: encrypted,
                text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[0; 16], [0; 16])?)),
            },
            ..Default::default()
        })?;
        data(&db)?;
        let t = db.get_transaction()?;
        let m = if encrypted { "e" } else { "p" };
        state(&t, m)?;
        invalid(&t, m)?;
        groups(&t, m)?;
    }
    Ok(())
}
