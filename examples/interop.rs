use dbreeze::*;
fn verify(t: &Transaction<'_>, extended: bool) -> Result<()> {
    assert_eq!(t.count("users")?, 4);
    let user = if extended { "Боб" } else { "Alice" };
    let expected = [
        (i32::MIN, "min"),
        (if extended { 256 } else { -2 }, "☃"),
        (1, user),
        (i32::MAX, if extended { "MAX" } else { "max" }),
    ];
    for (k, v) in expected {
        assert_eq!(
            t.select::<_, String>("users", k)?.value()?.as_deref(),
            Some(v)
        );
    }
    let mut keys = expected.map(|(k, _)| k);
    keys.sort();
    assert_eq!(
        t.select_forward::<i32, String>("users")?
            .map(|r| r.map(|r| r.key))
            .collect::<Result<Vec<_>>>()?,
        keys
    );
    for k in ["a", "ab", "abc", "b", "я"] {
        assert_eq!(
            t.select::<_, String>("слова", k)?.value()?.as_deref(),
            Some(k)
        );
    }
    assert_eq!(
        t.select::<_, Vec<u8>>("слова", "empty")?.value()?,
        Some(vec![])
    );
    let null = t.select::<_, Vec<u8>>("слова", "null")?;
    assert!(null.exists() && null.value()?.is_none());
    let p = t
        .select::<_, BlockAddress>("слова", "block")?
        .value()?
        .unwrap();
    assert_eq!(
        t.select_data_block_with_fixed_address::<String>("слова", p)?,
        if extended { "updated" } else { "hello" }
    );
    Ok(())
}
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    if args[1] == "restore" {
        return dbreeze::backup::restore(args[3].as_ref(), args[2].as_ref());
    }
    if args[1] == "backup" {
        return dbreeze::backup::write_changes(
            args[2].as_ref(),
            None,
            &std::path::Path::new(&args[3]).join("dbreeze_ibp_20261214000000.ibp"),
        );
    }
    let engine = if args.get(3).is_some_and(|v| v == "remote") {
        DBreezeEngine::with_config(Configuration {
            folder: Some("tenant/db".into()),
            remote: Some(remote::Remote(std::sync::Arc::new(
                remote::RemoteTablesHandler::new(&args[2])?,
            ))),
            ..Default::default()
        })?
    } else if args[1].starts_with("crypto") {
        DBreezeEngine::with_config(Configuration {
            folder: Some(args[2].clone().into()),
            text_encryptor: Some(std::sync::Arc::new(text_search::WabiStreamCrypto::new(
                &[0; 32], [0; 16],
            )?)),
            encrypt_new_text_tables: true,
            ..Default::default()
        })?
    } else {
        DBreezeEngine::open(&args[2])?
    };
    let mut t = engine.get_transaction()?;
    match args[1].as_str() {
        "nullable-create" => {
            t.insert("nullable", 1, None::<i32>)?;
            t.insert("nullable", 2, Some(-1i32))?;
            t.insert("nullable", 3, None::<bool>)?;
            t.insert("nullable", 4, Vec::<u8>::new())?;
            t.insert_random_key_sorter("nullable", 5, None::<i32>)?;
            t.insert("nullable", 6, 10)?;
            t.remove_random_key_sorter("nullable", 6)?;
            t.insert("nullable", 7, Some(false))?;
            {
                let mut nested = t.insert_table("nullable", 8, 0)?;
                nested.insert(1, None::<i64>)?;
                nested.insert(2, Some(42i64))?;
            }
            t.commit()?;
        }
        "nullable-check" => {
            assert_eq!(t.count("nullable")?, 7);
            for k in [1, 3, 5] {
                let r = t.select::<_, Vec<u8>>("nullable", k)?;
                assert!(r.exists() && r.value_bytes()?.is_none());
            }
            assert_eq!(
                t.select::<_, Option<i32>>("nullable", 2)?.value()?,
                Some(Some(-1))
            );
            assert_eq!(
                t.select::<_, Vec<u8>>("nullable", 4)?.value()?,
                Some(vec![])
            );
            assert!(!t.select::<_, Vec<u8>>("nullable", 6)?.exists());
            assert_eq!(
                t.select::<_, Option<bool>>("nullable", 7)?.value()?,
                Some(Some(false))
            );
            let nested = t.select_table("nullable", 8, 0)?;
            let values = nested.select_dictionary::<i32, Option<i64>>()?;
            assert_eq!(values[&1], None);
            assert_eq!(values[&2], Some(Some(42)));
        }
        "deep-create" => {
            {
                let mut top = t.insert_table("deep", "root", 1)?;
                top.insert(5, "five")?;
                top.get_table(7, 0)?.insert(1, "sibling")?;
                let mut child = top.get_table(7, 2)?;
                child.insert(1, "one")?;
                child.insert(2, "two")?;
                let mut leaf = child.get_table(9, 0)?;
                let ptr = leaf.insert_data_block(None, b"nested data".as_slice())?;
                leaf.insert(42, ptr)?;
            }
            t.commit()?;
        }
        "deep-edit" | "deep-verify" => {
            let modified = args[1] == "deep-verify";
            {
                let top = t.select::<_, Vec<u8>>("deep", "root")?.get_table(1)?;
                assert_eq!(top.select::<String>(5)?.as_deref(), Some("five"));
                assert_eq!(
                    top.get_table(7, 0)?.select::<String>(1)?.as_deref(),
                    Some("sibling")
                );
                let child = top.get_table(7, 2)?;
                assert_eq!(child.count(), 3);
                assert_eq!(
                    child.select::<String>(1)?.as_deref(),
                    Some(if modified { "ONE" } else { "one" })
                );
                assert_eq!(
                    child
                        .select::<String>(if modified { 3 } else { 2 })?
                        .as_deref(),
                    Some("two")
                );
                let row = child.get_table(9, 0)?.select_row::<_, BlockAddress>(42)?;
                assert_eq!(
                    row.get_data_block(0)?.as_deref(),
                    Some(b"nested data".as_slice())
                );
            }
            if !modified {
                {
                    let mut top = t.insert_table("deep", "root", 1)?;
                    let mut child = top.get_table(7, 2)?;
                    child.insert_part(1, "ONE", 0)?;
                    child.change_key(2, 3)?;
                }
                t.commit()?;
            }
        }
        "trie-seed" => {
            for k in 0..4096i32 {
                t.insert("trie", k, vec![k as u8; 100])?;
            }
            t.commit()?;
        }
        "trie-edit" => {
            for k in 0..4096i32 {
                match k % 5 {
                    0 => assert!(t.remove_key("trie", k)?),
                    1 => {
                        let old = t.select::<_, Vec<u8>>("trie", k)?.link_to_value().unwrap();
                        assert_eq!(t.insert("trie", k, vec![42u8; 90])?.pointer, old);
                        assert_eq!(t.insert("trie", k, vec![43u8; 96])?.pointer, old);
                        assert_eq!(
                            t.select_direct::<i32, Vec<u8>>("trie", old)?.value()?,
                            Some(vec![43u8; 96])
                        );
                    }
                    2 => {
                        t.insert("trie", k, vec![44u8; 135])?;
                    }
                    3 => {
                        t.insert_part("trie", k, vec![1u8, 2, 3], 12)?;
                    }
                    _ => {
                        assert!(t.change_key("trie", k, k + 10000)?.is_some());
                    }
                }
            }
            t.commit()?;
        }
        "trie-verify" => {
            assert_eq!(t.verify_table("trie")?, 3276);
            for k in 0..4096i32 {
                let expected = match k % 5 {
                    0 => None,
                    1 => Some(vec![43u8; 96]),
                    2 => Some(vec![44u8; 135]),
                    3 => {
                        let mut b = vec![k as u8; 100];
                        b[12..15].copy_from_slice(&[1, 2, 3]);
                        Some(b)
                    }
                    _ => {
                        assert_eq!(
                            t.select::<_, Vec<u8>>("trie", k + 10000)?.value()?,
                            Some(vec![k as u8; 100])
                        );
                        None
                    }
                };
                let row = t.select::<_, Vec<u8>>("trie", k)?;
                assert_eq!(row.exists(), expected.is_some());
                assert_eq!(row.value()?, expected);
            }
        }
        "quant" | "check-quant" => {
            use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
            let input = vec![1f32, 0., 0., 0., 0.];
            if args[1] == "quant" {
                t.synchronize_tables(&["quant*"])?;
            }
            for prefix in [6u8, 7] {
                for bit_width in 1..=8u8 {
                    let name = format!("quant{prefix}_{bit_width}");
                    let p = TurboQuantParams {
                        mode: if prefix == 6 {
                            TurboQuantMode::Mse
                        } else {
                            TurboQuantMode::InnerProduct
                        },
                        bit_width,
                        random_seed: bit_width as i32 * 13 - 52,
                    };
                    t.set_turbo_quant(&name, p)?;
                    if args[1] == "quant" {
                        t.vectors_insert(&name, &[(42, input.clone())])?;
                    } else {
                        let raw = t
                            .select::<_, Vec<u8>>(&name, data_types::to_index(prefix, &[&42i64])?)?
                            .value()?
                            .unwrap();
                        assert_eq!(raw, p.encode(&input)?, "{name}");
                        let v = &t.vectors_get_by_external_id::<f32>(&name, &[42], true)?[0].1;
                        assert_eq!(v.len(), 5);
                        assert_eq!(t.vectors_search_similar(&name, &input, 1, true)?[0].0, 42);
                        println!(
                            "Q {name} {} {}",
                            raw.iter().map(|b| format!("{b:02X}")).collect::<String>(),
                            v.iter()
                                .map(|x| x.to_string())
                                .collect::<Vec<_>>()
                                .join(" ")
                        );
                    }
                }
            }
            if args[1] == "quant" {
                t.commit()?;
            }
        }
        "external" | "check-external" => {
            t.set_vector_loader("ext", |id| {
                Ok(if id == 100 {
                    vec![1f32, 0.]
                } else {
                    vec![0f32, 1.]
                })
            });
            if args[1] == "external" {
                t.vectors_insert("ext", &[(100, vec![1f32, 0.]), (101, vec![0., 1.])])?;
                t.commit()?;
            } else {
                assert_eq!(
                    t.vectors_search_similar("ext", &[1f32, 0.], 1, true)?[0].0,
                    100
                );
                assert!(
                    !t.select::<_, Vec<u8>>("ext", data_types::to_index(5, &[&100i64])?)?
                        .exists()
                );
            }
        }
        "graph" => {
            let batch = (0..512i64)
                .map(|i| (i, vec![i as f64 / 512., 1., 0.5]))
                .collect::<Vec<_>>();
            t.vectors_insert("graph", &batch)?;
            t.commit()?;
        }
        "check-graph" => {
            assert_eq!(t.vectors_count("graph", false)?, 512);
            assert_eq!(
                t.vectors_get_all::<f64>("graph", true)?
                    .collect::<Result<Vec<_>>>()?
                    .len(),
                512
            );
            assert!(
                t.vectors_search_similar("graph", &[0.5f64, 1., 0.5], 20, true)?
                    .iter()
                    .any(|(id, _)| *id == 256)
            );
        }
        "crypto-create" => {
            t.text_insert("secret", &[7], "brown fox", "abcdefghijklmnopqrstuv")?;
            t.commit()?;
        }
        "crypto-check" => {
            assert_eq!(
                t.text_search("secret", "row", "abcdefghijklmnopqrstuv", false)?
                    .document_ids()
                    .collect::<Vec<_>>(),
                [vec![7]]
            );
        }
        "create" => {
            t.synchronize_tables(&["users", "слова"])?;
            for (k, v) in [
                (1, "Alice"),
                (-2, "☃"),
                (i32::MAX, "max"),
                (i32::MIN, "min"),
            ] {
                t.insert("users", k, v)?;
            }
            for k in ["a", "ab", "abc", "b", "я"] {
                t.insert("слова", k, k)?;
            }
            t.insert("слова", "empty", [])?;
            t.insert_null("слова", "null")?;
            let p = t.insert_data_block_with_fixed_address("слова", None, "hello")?;
            t.insert("слова", "block", p)?;
            t.commit()?;
        }
        "extend" => {
            t.synchronize_tables(&["users", "слова"])?;
            verify(&t, false)?;
            t.insert("users", 1, "Боб")?;
            t.insert("users", i32::MAX, "MAX")?;
            t.remove_key("users", -2)?;
            t.insert("users", 256, "☃")?;
            let p = t
                .select::<_, BlockAddress>("слова", "block")?
                .value()?
                .unwrap();
            assert_eq!(
                p,
                t.insert_data_block_with_fixed_address("слова", Some(p), "updated")?
            );
            t.commit()?;
        }
        "indexes" => {
            use dbreeze::{objects::ObjectIndex, text_search::Document};
            t.synchronize_tables(&["text", "objects", "vectors", "nested"])?;
            t.text_batch(
                "text",
                &[
                    Document::new(&[7], "brown fox", "tag1"),
                    Document::new(&[8], "green fox", "tag2"),
                ],
            )?;
            t.vectors_insert(
                "vectors",
                &[
                    (11, vec![1f32, 0., 0.]),
                    (12, vec![0., 1., 0.]),
                    (13, vec![0., 0., 1.]),
                ],
            )?;
            t.object_insert(
                "objects",
                "Alice",
                ObjectIndex::new(1, 42)?,
                &[ObjectIndex::new(2, "alice")?],
            )?;
            let mut n = t.insert_table("nested", "parent", 1)?;
            n.insert(5, "five")?;
            n.insert(6, "six")?;
            t.commit()?;
        }
        "check-indexes" => {
            let ids = t
                .text_search("text", "row", "tag1", false)?
                .document_ids()
                .collect::<Vec<_>>();
            assert_eq!(ids, [vec![7]]);
            assert_eq!(t.vectors_count("vectors", false)?, 3);
            assert_eq!(
                t.vectors_search_similar("vectors", &[1f32, 0., 0.], 1, true)?[0].0,
                11
            );
            let addr = t
                .select::<_, BlockAddress>(
                    "objects",
                    dbreeze::data_types::to_index(2, &[&"alice", &42])?,
                )?
                .value()?
                .unwrap();
            assert_eq!(
                t.object_get_by_fixed_address::<String>("objects", addr)?
                    .entity,
                "Alice"
            );
            assert_eq!(
                t.select_table("nested", "parent", 1)?
                    .select::<String>(6)?
                    .unwrap(),
                "six"
            );
        }
        "mutate-indexes" => {
            use dbreeze::objects::ObjectIndex;
            t.synchronize_tables(&["text", "objects", "vectors", "nested"])?;
            t.text_insert("text", &[7], "yellow dog", "tag3")?;
            t.vectors_remove("vectors", &[12])?;
            t.object_insert(
                "objects",
                "Alice2",
                ObjectIndex::new(1, 42)?,
                &[ObjectIndex::new(2, "alice2")?],
            )?;
            t.insert_table("nested", "parent", 1)?.insert(6, "sechs")?;
            t.commit()?;
        }
        "changed" => {
            assert_eq!(
                t.text_search("text", "ell", "tag3", false)?
                    .document_ids()
                    .collect::<Vec<_>>(),
                [vec![7]]
            );
            assert_eq!(
                t.text_search("text", "row", "tag1", false)?
                    .document_ids()
                    .count(),
                0
            );
            assert_eq!(t.vectors_count("vectors", false)?, 2);
            assert_eq!(t.vectors_count("vectors", true)?, 1);
            assert!(
                !t.select::<_, BlockAddress>(
                    "objects",
                    dbreeze::data_types::to_index(2, &[&"alice", &42])?
                )?
                .exists()
            );
            let addr = t
                .select::<_, BlockAddress>(
                    "objects",
                    dbreeze::data_types::to_index(2, &[&"alice2", &42])?,
                )?
                .value()?
                .unwrap();
            assert_eq!(
                t.object_get_by_fixed_address::<String>("objects", addr)?
                    .entity,
                "Alice2"
            );
            assert_eq!(
                t.select_table("nested", "parent", 1)?
                    .select::<String>(6)?
                    .unwrap(),
                "sechs"
            );
        }
        "lost-participant" => println!("rows {} {}", t.count("users")?, t.count("слова")?),
        "base" => verify(&t, false)?,
        "verify" => verify(&t, true)?,
        _ => panic!("expected create, extend, base or verify"),
    }
    println!("PASS Rust {}", args[1]);
    Ok(())
}
