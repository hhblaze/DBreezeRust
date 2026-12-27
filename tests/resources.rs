use dbreeze::{DBreezeEngine, ResourceSettings as Settings, Result};

#[test]
fn memory_overrides_prefix_and_reopen() -> Result<()> {
    let path = format!(
        ".artifacts/test/resources-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let defaults = Settings::default();
    let memory = Settings {
        hold_on_disk: false,
        ..defaults
    };
    let disk = Settings {
        hold_in_memory: false,
        ..defaults
    };
    {
        let engine = DBreezeEngine::open(&path)?;
        let r = engine.resources();
        r.insert_many([("", 1), ("k1", 1), ("k2", 2), ("k2", 3)], defaults)?;
        r.insert_many([("k1", 11), ("k3", 33)], memory)?;
        assert_eq!(r.select_with_settings::<i32>("k1", disk)?, Some(11));
        assert_eq!(r.select::<i32>("k3")?, Some(33));
        assert_eq!(
            r.select_starts_with::<i32>(
                "k",
                Settings {
                    sorting_ascending: false,
                    ..defaults
                }
            )?,
            [("k2".into(), Some(3)), ("k1".into(), Some(11))]
        );
        assert!(r.select_starts_with::<i32>("", defaults)?.is_empty());
        r.insert_with_settings("k1", 1, disk)?;
        assert_eq!(r.select::<i32>("k1")?, Some(1));
        r.insert_with_settings("k2", 13, memory)?;
        r.insert_with_settings("k2", 13, disk)?;
        r.insert("k4", None::<i32>)?;
        r.insert("k5", [])?;
        r.remove_many(["k1", "k1", "unknown", ""])?;
        assert_eq!(
            r.select_many::<i32>(["k1", "k2", "k2", "k3", ""], defaults)?,
            [
                ("k1".into(), None),
                ("k2".into(), Some(13)),
                ("k3".into(), Some(33))
            ]
            .into()
        );
    }
    let engine = DBreezeEngine::open(&path)?;
    assert_eq!(
        engine
            .resources()
            .select_starts_with::<Vec<u8>>("k", disk)?,
        [
            ("k2".into(), Some(vec![128, 0, 0, 13])),
            ("k4".into(), None),
            ("k5".into(), Some(vec![]))
        ]
    );
    Ok(())
}

#[test]
fn batch_failure_preserves_prior_values() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let r = engine.resources();
    r.insert("first", 1)?;
    let bad = "z".repeat(65536);
    assert!(
        r.insert_many([("first", 2), (&bad, 3)], Settings::default())
            .is_err()
    );
    assert_eq!(r.select::<i32>("first")?, Some(1));
    r.insert("second", 2)?;
    assert_eq!(r.select::<i32>("first")?, Some(1));
    Ok(())
}

#[test]
fn eviction_preserves_overrides_and_durable_rows() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let r = e.resources();
    let s = Settings::default();
    r.insert_with_settings(
        "a",
        7,
        Settings {
            hold_on_disk: false,
            ..s
        },
    )?;
    r.insert_many((0..4200).map(|i| (format!("p{i}"), i)), s)?;
    assert_eq!(r.select::<i32>("a")?, Some(7));
    assert_eq!(r.select::<i32>("p0")?, Some(0));
    assert_eq!(r.select_starts_with::<i32>("p", s)?.len(), 4200);
    Ok(())
}

#[test]
fn concurrent_prefix_readers_observe_whole_batches() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let s = Settings::default();
    engine.resources().insert_many([("p1", 0), ("p2", 0)], s)?;
    std::thread::scope(|scope| {
        let mut threads = Vec::new();
        for i in 0..4 {
            let engine = &engine;
            threads.push(scope.spawn(move || -> Result<()> {
                for j in 1..100 {
                    if i < 2 {
                        let n = i * 100 + j;
                        engine.resources().insert_many([("p1", n), ("p2", n)], s)?;
                    } else {
                        let rows = engine.resources().select_starts_with::<i32>("p", s)?;
                        assert_eq!(rows.len(), 2);
                        assert_eq!(rows[0].1, rows[1].1);
                    }
                }
                Ok(())
            }));
        }
        for thread in threads {
            thread.join().unwrap()?;
        }
        Ok(())
    })
}

fn cold() -> Settings {
    Settings {
        hold_in_memory: false,
        ..Settings::default()
    }
}
fn transient() -> Settings {
    Settings {
        hold_on_disk: false,
        ..Settings::default()
    }
}

#[test]
fn clr_defaults_order_and_error_sources() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let r = db.resources();
    let s = Settings::default();
    assert_eq!(r.select_net8::<i32>(None, s)?, 0);
    assert_eq!(r.select_net8::<Option<i32>>("", s)?, None);
    assert_eq!(r.select_net8::<String>("missing", s)?, None);
    r.insert_bytes_many(
        [
            ("raw", Some(&[][..])),
            ("null", None),
            ("bad", Some(&[1][..])),
            ("", None),
        ],
        cold(),
    )?;
    assert_eq!(r.select_net8::<Vec<u8>>("raw", s)?, Some(Vec::new()));
    assert_eq!(r.select_net8::<i32>("null", s)?, 0);
    assert_eq!(r.select_net8::<Option<i32>>("null", s)?, None);
    r.insert("cached", 77)?;
    let names = [
        Some("z"),
        None,
        Some("cached"),
        Some("missing"),
        Some(""),
        Some("\u{e000}"),
        Some("😀"),
        Some("a"),
        Some("cached"),
    ];
    let rows = r.select_many_net8::<i32>(names, s)?;
    assert_eq!(
        rows.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        ["cached", "missing", "a", "z", "😀", "\u{e000}"]
    );
    assert_eq!(rows[0].1, 77);
    assert_eq!(r.select_many_net8::<i32>(names, s)?[0], ("z".to_owned(), 0));
    for op in ["point", "batch", "prefix"] {
        r.insert_with_settings("bad", [1], cold())?;
        for _ in 0..2 {
            let error = match op {
                "point" => r.select_net8::<i32>("bad", s).unwrap_err(),
                "batch" => r.select_many_net8::<i32>(["bad"], s).unwrap_err(),
                _ => {
                    let mut cursor = r.select_starts_with_net8::<i32>("bad", s);
                    let err = cursor.next().unwrap().unwrap_err();
                    assert!(cursor.next().is_none());
                    err
                }
            };
            let db_error = DBreezeException::from_io(&error).unwrap();
            assert_eq!(db_error.code, DBreezeErrorCode::Resources);
            let source = std::error::Error::source(db_error)
                .unwrap()
                .downcast_ref::<std::io::Error>()
                .unwrap();
            assert_eq!(
                FieldError::from_io(source),
                Some(FieldError::IndexOutOfRange)
            );
        }
        assert_eq!(r.select::<Vec<u8>>("bad")?, Some(vec![1]));
    }
    Ok(())
}

#[test]
fn lazy_scan_resumes_after_the_delivered_key_and_honours_overrides() -> Result<()> {
    let dir = format!(
        ".artifacts/test/resource-prefix-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for memory in [true, false] {
        for ascending in [true, false] {
            let db = if memory {
                DBreezeEngine::memory()?
            } else {
                DBreezeEngine::open(format!("{dir}/{ascending}"))?
            };
            let r = db.resources();
            for op in [
                "same",
                "update",
                "append",
                "delete",
                "insert",
                "equal",
                "equal-batch",
                "unrelated",
            ] {
                let s = Settings {
                    sorting_ascending: ascending,
                    ..Settings::default()
                };
                r.remove_many(["p1", "p2", "p3", "p21"])?;
                let mut scan = r.select_starts_with_net8::<i32>("p", s);
                r.insert_many([("p1", 1), ("p2", 2), ("p3", 3)], cold())?;
                r.insert_with_settings("p2", 202, transient())?;
                assert_eq!(scan.next().unwrap()?.1, if ascending { 1 } else { 3 });
                match op {
                    "same" => (),
                    "update" => r.insert_with_settings("p2", 203, cold())?,
                    "append" => r.insert_with_settings(
                        "p2",
                        203,
                        Settings {
                            fast_updates: true,
                            ..s
                        },
                    )?,
                    "delete" => r.remove("p2")?,
                    "insert" => r.insert("p21", 99)?,
                    "equal" => r.insert_with_settings("p2", 202, transient())?,
                    "equal-batch" => r.insert_many([("p2", 202)], transient())?,
                    "unrelated" => r.remove("absent")?,
                    _ => unreachable!(),
                }
                let mut expected = Vec::new();
                if !ascending && op == "insert" {
                    expected.push(("p21".to_owned(), 99));
                }
                if op != "delete" {
                    let value = if matches!(op, "append" | "update") {
                        203
                    } else {
                        202
                    };
                    expected.push(("p2".to_owned(), value));
                }
                if ascending && op == "insert" {
                    expected.push(("p21".to_owned(), 99));
                }
                expected.push(if ascending {
                    ("p3".into(), 3)
                } else {
                    ("p1".into(), 1)
                });
                assert_eq!(scan.by_ref().collect::<Result<Vec<_>>>()?, expected, "{op}");
                assert!(scan.next().is_none());
            }
            let mut bad = r.select_starts_with_net8::<i32>("bad", Default::default());
            r.insert("bad/1", [1])?;
            assert!(bad.next().unwrap().is_err());
            assert!(bad.next().is_none());
        }
    }
    Ok(())
}

#[test]
fn explicit_resource_disposal_is_shared_and_keeps_user_tables_open() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let a = db.resources();
    let b = db.resources();
    let s = Settings::default();
    a.insert_many([("k1", 1), ("k2", 2)], s)?;
    let mut scan = b.select_starts_with_net8::<i32>("k", s);
    assert_eq!(scan.next().unwrap()?.1, 1);
    a.dispose()?;
    a.dispose()?;
    assert!(scan.next().unwrap().is_err());
    assert!(scan.next().is_none());
    assert!(b.select_starts_with_net8::<i32>(None, s).next().is_none());
    assert_eq!(b.select_net8::<i32>("", s)?, 0);
    b.remove("")?;
    b.insert("", 7)?;
    b.remove_many(Vec::<String>::new())?;
    b.insert_many(Vec::<(String, i32)>::new(), s)?;
    assert!(b.select_many_net8::<i32>(Vec::<&str>::new(), s)?.is_empty());
    assert!(b.remove_many([""]).is_err());
    assert!(b.select_many_net8::<i32>([None], s).is_err());
    assert!(b.insert_many([("", 1)], s).is_err());
    assert!(b.insert_bytes_many([("", None)], s).is_err());
    for err in [
        b.remove("k1").unwrap_err(),
        b.select::<i32>("k2").unwrap_err(),
        db.resources().insert("k3", 3).unwrap_err(),
    ] {
        assert!(err.get_ref().unwrap().is::<dbreeze::ResourcesDisposed>());
    }
    let mut tx = db.get_transaction()?;
    tx.insert("t", 1, 2)?;
    tx.commit()?;
    assert_eq!(tx.select::<i32, i32>("t", 1)?.value()?, Some(2));
    Ok(())
}

#[test]
fn lazy_scan_reseeks_independently_of_previously_split_children() -> Result<()> {
    for asc in [true, false] {
        for split in [true, false] {
            for op in ["p29", "p21", "p19", "p01", "delete", "fast"] {
                let db = DBreezeEngine::memory()?;
                let r = db.resources();
                let s = Settings {
                    sorting_ascending: asc,
                    ..Settings::default()
                };
                r.insert_many([("p1", 1), ("p2", 2), ("p3", 3)], cold())?;
                r.insert_with_settings("p2", 202, transient())?;
                if split {
                    r.insert("p21", 88)?;
                    r.remove("p21")?;
                }
                let mut scan = r.select_starts_with_net8::<i32>("p", s);
                let mut actual = vec![scan.next().unwrap()?.1];
                match op {
                    "delete" => r.remove("p2")?,
                    "fast" => r.insert_with_settings(
                        "p2",
                        203,
                        Settings {
                            fast_updates: true,
                            ..s
                        },
                    )?,
                    _ => r.insert(op, 99)?,
                }
                actual.extend(
                    scan.map(|r| r.map(|(_, v)| v))
                        .collect::<Result<Vec<_>>>()?,
                );
                let mut expected = match op {
                    "delete" => vec![1, 3],
                    "fast" => vec![1, 203, 3],
                    "p21" | "p29" => vec![1, 202, 99, 3],
                    "p19" => vec![1, 99, 202, 3],
                    "p01" if !asc => vec![99, 1, 202, 3],
                    _ => vec![1, 202, 3],
                };
                if !asc {
                    expected.reverse();
                }
                assert_eq!(actual, expected, "asc={asc}, split={split}, op={op}");
            }
        }
    }
    Ok(())
}

#[test]
fn prefix_resumes_after_removed_position_and_keeps_current_cache_on_all_backends() -> Result<()> {
    use dbreeze::remote::{Remote, RemoteTablesHandler};
    use std::sync::Arc;
    let home = std::path::PathBuf::from(".artifacts/test").join(format!(
        "resource-cursor-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for mode in 0..3 {
        let engine = match mode {
            0 => DBreezeEngine::memory()?,
            1 => DBreezeEngine::open(home.join("disk"))?,
            _ => DBreezeEngine::with_config(dbreeze::Configuration {
                folder: Some("db".into()),
                remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                    home.join("server"),
                )?))),
                ..Default::default()
            })?,
        };
        let r = engine.resources_net8()?;
        for ascending in [true, false] {
            for fast in [true, false] {
                let p = format!("r-{ascending}-{fast}-я");
                let key = |n: &str| format!("{p}{n}");
                let settings = Settings {
                    fast_updates: fast,
                    sorting_ascending: ascending,
                    ..Default::default()
                };
                let disk = Settings {
                    hold_in_memory: false,
                    ..settings
                };
                let (first, last, added, behind) = if ascending {
                    (key("1"), key("3"), key("21"), key("0"))
                } else {
                    (key("3"), key("1"), key("19"), key("4"))
                };
                r.insert_many([(first.clone(), 1), (key("2"), 2), (last.clone(), 3)], disk)?;
                r.insert_with_settings(&last, 303, transient())?;
                r.insert_with_settings(&key("25"), 25, transient())?;
                let mut scan = r.select_starts_with_net8::<i32>(p.as_str(), settings);
                assert_eq!(scan.next().unwrap()?, (first.clone(), 1));
                scan.settings_mut().sorting_ascending = !ascending;
                r.remove_many([first, key("2")])?;
                r.insert_many([(behind, 0), (added.clone(), 21)], disk)?;
                assert_eq!(scan.next().unwrap()?, (added, 21));
                r.insert("unrelated", p.as_str())?;
                assert_eq!(scan.next().unwrap()?, (last.clone(), 303));
                assert!(scan.next().is_none());
                assert_eq!(r.select::<i32>(&last)?, Some(303));
                assert_eq!(r.select::<i32>(&key("25"))?, Some(25));
                assert_eq!(r.select::<i32>(&key("2"))?, None);
            }
        }
    }
    Ok(())
}

#[test]
fn lazy_scan_handles_terminal_rows_utf8_and_long_shared_prefixes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let r = db.resources();
    let long = "p".repeat(64000);
    let inputs = [
        "p".into(),
        "pp".into(),
        "p😀".into(),
        "p😁".into(),
        "p🔥".into(),
        "pp\0".into(),
        format!("{long}x"),
        format!("{long}y"),
        long,
        "z".into(),
    ];
    r.insert_many(
        inputs.into_iter().enumerate().map(|(i, k)| (k, i as i32)),
        cold(),
    )?;
    for sorting_ascending in [true, false] {
        let s = Settings {
            sorting_ascending,
            ..Settings::default()
        };
        for prefix in ["p", "pp", "p😀", "pa", "z"] {
            let rows = r
                .select_starts_with::<i32>(prefix, s)?
                .into_iter()
                .map(|(n, v)| (n, v.unwrap()))
                .collect::<Vec<_>>();
            assert_eq!(
                r.select_starts_with_net8::<i32>(prefix, s)
                    .collect::<Result<Vec<_>>>()?,
                rows
            );
        }
    }
    Ok(())
}

#[test]
fn repeated_names_are_decoded_again_without_moving_the_result() -> Result<()> {
    use dbreeze::{Decode, data_types::FromDbValue};
    struct Tracked;
    thread_local! {
        static CALLS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
    }
    impl Decode for Tracked {
        fn decode(_: &[u8]) -> Result<Self> {
            Ok(Self)
        }
    }
    impl FromDbValue for Tracked {
        type Output = (u8, usize);
        fn from_db_value(raw: Option<&[u8]>) -> Result<Self::Output> {
            let next = CALLS.get() + 1;
            CALLS.set(next);
            Ok((raw.unwrap()[0], next))
        }
    }
    let engine = DBreezeEngine::memory()?;
    let store = engine.resources_net8()?;
    store.insert_many_net8(Some([("a", [1]), ("b", [2])]), cold())?;
    store.insert_net8("c", [3], Settings::default())?;
    let rows =
        store.select_many_net8::<Tracked>(["b", "c", "a", "b", "c", "a"], Settings::default())?;
    assert_eq!(
        rows,
        [
            ("c".into(), (3, 2)),
            ("a".into(), (1, 4)),
            ("b".into(), (2, 6))
        ]
    );
    assert_eq!(CALLS.get(), 6);
    Ok(())
}

#[test]
fn net8_order_survives_eviction_removal_and_override() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let store = engine.resources_net8()?;
    let s = Settings::default();
    store.insert_net8("z", 5, s)?;
    store.insert_net8("a", 2, cold())?;
    assert_eq!(store.select_net8::<i32>("missing", s)?, 0);
    store.insert_many_net8(Some((0..4100).map(|k| (format!("p{k}"), k))), s)?;
    let names = ["missing", "a", "z"];
    let rows = || engine.resources().select_many_net8::<i32>(names, cold());
    assert_eq!(
        rows()?,
        [("missing".into(), 0), ("z".into(), 5), ("a".into(), 2)]
    );
    store.remove("missing")?;
    store.insert_net8("z", 9, transient())?;
    assert_eq!(
        rows()?,
        [("z".into(), 9), ("a".into(), 2), ("missing".into(), 0)]
    );
    store.insert_net8("z", 5, cold())?;
    assert_eq!(
        rows()?,
        [("a".into(), 2), ("missing".into(), 0), ("z".into(), 5)]
    );
    Ok(())
}

#[test]
fn net8_name_boundary_counts_utf8_bytes_and_prefix() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let store = engine.resources_net8()?;
    let s = Settings::default();
    let name = "Я".repeat(32767);
    store.insert_net8(name.as_str(), 7, s)?;
    let invalid = format!("z{name}");
    assert!(
        store
            .insert_many_net8(Some([("a", 5), (&invalid, 4)]), s)
            .is_err()
    );
    assert_eq!(store.select::<i32>("a")?, None);
    assert_eq!(store.select::<i32>(&name)?, Some(7));
    store.dispose()?;
    store.insert_net8(None, 8, s)?;
    store.insert_bytes_many_net8(None::<Vec<(&str, Option<&[u8]>)>>, s)?;
    store.insert_many_net8(None::<Vec<(&str, i32)>>, s)?;
    Ok(())
}

#[test]
fn live_branch_growth_and_removed_child_survive_reopen() -> Result<()> {
    let path = format!(
        ".artifacts/test/resource-branches-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    {
        let db = DBreezeEngine::open(&path)?;
        let r = db.resources();
        r.insert_many(
            [
                ("p", 1),
                ("pA", 2),
                ("pA0", 3),
                ("pA1", 4),
                ("pB", 5),
                ("pB0", 6),
                ("pz", 7),
            ],
            cold(),
        )?;
        r.remove("pB0")?;
    }
    let db = DBreezeEngine::open(&path)?;
    let r = db.resources_net8()?;
    let mut scan = r.select_starts_with_net8::<i32>(
        "p",
        Settings {
            sorting_ascending: false,
            ..cold()
        },
    );
    scan.settings_mut().sorting_ascending = true;
    assert_eq!(scan.next().unwrap()?.1, 1);
    scan.settings_mut().sorting_ascending = false;
    scan.settings_mut().hold_in_memory = true;
    r.insert("pA2", 8)?;
    r.insert("pB1", 9)?;
    // Both branches must be visible even when only one grew in place.
    assert_eq!(
        scan.map(|row| row.map(|(_, v)| v))
            .collect::<Result<Vec<_>>>()?,
        [2, 3, 4, 8, 5, 9, 7]
    );
    assert_eq!(r.select::<i32>("pA2")?, Some(8));
    Ok(())
}

#[test]
fn fast_resource_path_is_local_to_the_modified_branch() -> Result<()> {
    for remove in ["pA0", "pB0"] {
        let db = DBreezeEngine::memory()?;
        let r = db.resources_net8()?;
        r.insert_many(
            [
                ("p", 1),
                ("pA", 2),
                ("pA0", 3),
                ("pB", 4),
                ("pB0", 5),
                ("pz", 6),
            ],
            Settings {
                fast_updates: true,
                ..cold()
            },
        )?;
        let mut scan = r.select_starts_with_net8::<i32>("p", Settings::default());
        assert_eq!(scan.next().unwrap()?.1, 1);
        r.remove(remove)?;
        let remaining = scan
            .map(|row| row.map(|(_, v)| v))
            .collect::<Result<Vec<_>>>()?;
        if remove == "pB0" {
            assert_eq!(remaining, [2, 3, 4, 6]);
        } else {
            assert_eq!(remaining, [2, 4, 5, 6]);
        }
        assert_eq!(r.select::<i32>(remove)?, None);
    }
    Ok(())
}

#[test]
fn resource_cursor_stops_after_every_row_is_removed() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let r = db.resources_net8()?;
    r.insert_many([("p", 1), ("pa", 2), ("pb", 3), ("pc", 4)], cold())?;
    let mut scan = r.select_starts_with_net8::<i32>("p", Settings::default());
    assert_eq!(scan.next().unwrap()?.1, 1);
    r.remove_many(["p", "pa", "pb", "pc"])?;
    assert!(scan.next().is_none());
    assert!(scan.next().is_none());
    assert!(
        r.select_starts_with::<i32>("p", Settings::default())?
            .is_empty()
    );
    Ok(())
}

#[test]
fn rebinding_resources_closes_only_the_last_assigned_table() -> Result<()> {
    for final_binding in 0..3 {
        let donor = DBreezeEngine::memory()?;
        let mut receiver = DBreezeEngine::memory()?.into_net8_engine()?;
        let status = receiver.status();
        donor.resources().insert("marker", 1i32)?;
        receiver.resources().unwrap().insert("marker", 2i32)?;
        receiver.set_resources(None);
        assert!(receiver.resources().is_none());
        receiver.set_resources(Some(donor.resources()));
        receiver.resources().unwrap().insert("marker", 3i32)?;
        assert_eq!(donor.resources().select::<i32>("marker")?, Some(3));
        assert_eq!(
            receiver.original_resources().select::<i32>("marker")?,
            Some(2)
        );
        if final_binding == 0 {
            receiver.restore_resources();
            assert_eq!(
                receiver.resources().unwrap().select::<i32>("marker")?,
                Some(2)
            );
        } else if final_binding == 1 {
            receiver.set_resources(None);
        }
        drop(receiver);
        assert!(status.disposed());
        let result = donor.resources().select::<i32>("marker");
        if final_binding == 2 {
            assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::NotConnected);
        } else {
            assert_eq!(result?, Some(3));
        }
        let mut tx = donor.get_transaction()?;
        tx.insert("still-open", 1, 2)?;
        tx.commit()?;
    }
    Ok(())
}
