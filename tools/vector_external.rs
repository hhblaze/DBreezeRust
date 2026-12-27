use dbreeze::{DBreezeEngine, Result, Scan, vector::VectorTableParameters};
use std::cell::Cell;
use std::rc::Rc;
pub fn run(db: &DBreezeEngine, mode: &str, multi: bool) -> Result<()> {
    match mode {
        "bounds-write" | "bounds-read" => boundary(db, mode == "bounds-write"),
        "edge" => mutable(db),
        _ => graph(db, mode, multi),
    }
}
const IDS: [i64; 7] = [
    i64::MIN,
    -1,
    0,
    4294967294,
    4294967295,
    4294967296,
    i64::MAX,
];
fn one() -> VectorTableParameters {
    VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    }
}
fn boundary(db: &DBreezeEngine, write: bool) -> Result<()> {
    for id in IDS {
        for single in [true, false] {
            for position in [0, 1] {
                let table = format!("x{}{id}p{position}", if single { "f" } else { "d" });
                let mut t = db.get_transaction()?;
                t.set_vector_table_parameters(&table, one())?;
                if write {
                    let mut pair = [(id, vec![1f32, 0.]), (17, vec![0., 1.])];
                    if position == 1 {
                        pair.reverse();
                    }
                    if single {
                        t.vectors_insert(&table, &pair)?;
                    } else {
                        t.vectors_insert(
                            &table,
                            &pair.map(|(i, v)| (i, v.into_iter().map(f64::from).collect())),
                        )?;
                    }
                    t.commit()?;
                    continue;
                }
                let mut types = [0; 6];
                for row in t.scan::<Vec<u8>, Vec<u8>>(&table, Scan::default())? {
                    types[row?.key[0] as usize] += 1;
                }
                assert_eq!(&types[3..], &[1, 2, 2]);
                let count = t.vectors_count(&table, false)?;
                assert_eq!(count, 2);
                macro_rules! read {
                    ($ty:ty) => {
                        (
                            t.vectors_get_all::<$ty>(&table, true)?
                                .map(|r| r.map(|(k, _)| k))
                                .collect::<Result<Vec<_>>>(),
                            t.vectors_search_similar::<$ty>(&table, &[1., 0.], 1, true)
                                .map(|v| v[0].0),
                        )
                    };
                }
                let (ids, hit) = if single { read!(f32) } else { read!(f64) };
                assert_eq!(types[2], 2);
                assert_eq!(t.verify_vector_table(&table)?.ids, 2);
                assert_eq!(ids?, [id.min(17), id.max(17)]);
                assert_eq!(hit?, id);
                println!("{table} 2 ok");
            }
        }
    }
    Ok(())
}
fn mutable(db: &DBreezeEngine) -> Result<()> {
    let attempts = Rc::new(Cell::new(0));
    for id in [7, 8] {
        let mut t = db.get_transaction()?;
        t.set_vector_table_parameters(
            "separate",
            VectorTableParameters {
                bucket_size: 1,
                ..one()
            },
        )?;
        let calls = attempts.clone();
        let available = Rc::new(Cell::new(false));
        let active = available.clone();
        t.set_nullable_vector_loader::<f32>("separate", move |_| {
            calls.set(calls.get() + 1);
            Ok(active.get().then(|| vec![1., 0.]))
        });
        if id == 8 {
            let error = t
                .vectors_insert("separate", &[(id, vec![1f32, 0.])])
                .unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            println!(
                "unavailable {} {}",
                t.vectors_count("separate", false)?,
                attempts.get()
            );
            available.set(true);
        }
        t.vectors_insert("separate", &[(id, vec![1f32, 0.])])?;
        t.commit()?;
    }
    {
        let t = db.get_transaction()?;
        println!(
            "separate {} {}",
            t.vectors_count("separate", false)?,
            attempts.get()
        );
    }
    let flip = Rc::new(Cell::new(0));
    let state = flip.clone();
    let load = move |id| {
        if id == 7 && state.get() == 2 {
            Ok(None)
        } else {
            Ok(Some(if (id == 7) ^ (state.get() == 1) {
                vec![1f32, 0.]
            } else {
                vec![0., 1.]
            }))
        }
    };
    {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&["moving", "also"])?;
        t.set_nullable_vector_loader("moving", load.clone());
        t.set_vector_loader("also", |id| {
            Ok(if id == 7 {
                vec![1f64, 0.]
            } else {
                vec![0., 1.]
            })
        });
        t.set_vector_table_parameters("moving", one())?;
        t.set_vector_table_parameters("also", one())?;
        t.vectors_insert("moving", &[(7, vec![1f32, 0.]), (8, vec![0., 1.])])?;
        t.vectors_insert("also", &[(7, vec![1f64, 0.]), (8, vec![0., 1.])])?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        t.set_nullable_vector_loader("moving", load);
        for i in [0, 1, 2, 0] {
            flip.set(i);
            let describe = |v: Option<Vec<f32>>| v.map_or("null".to_owned(), |p| p[0].to_string());
            for row in
                t.vectors_get_by_external_id_nullable::<f32>("moving", &[7, 0, 8, 7], true)?
            {
                let (id, v) = row?;
                println!("point {i} {id} {}", describe(v));
            }
            for row in t.vectors_get_all_nullable::<f32>("moving", true)? {
                let (id, v) = row?;
                println!("list {i} {id} {}", describe(v));
            }
            let hit = t.vectors_search_similar("moving", &[1f32, 0.], 1, true);
            if i == 2 {
                assert_eq!(hit.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
                println!("hit InvalidDataException");
            } else {
                println!("hit {i} {}", hit?[0].0);
            }
        }
    }
    let t = db.get_transaction()?;
    assert_eq!(
        t.vectors_get_all_nullable::<f32>("moving", true)?
            .next()
            .unwrap()?,
        (7, None)
    );
    println!("absent float null");
    assert_eq!(
        t.vectors_get_all_nullable::<f64>("also", true)?
            .next()
            .unwrap()?,
        (7, None)
    );
    println!("absent double null");
    Ok(())
}
fn code(id: i64, changed: bool) -> i64 {
    let shift = if changed && matches!(id, 7 | 46) {
        500
    } else {
        0
    };
    ((id + 30 + shift) * 40503 + 27) & 65535
}
fn coords(id: i64, changed: bool) -> Vec<f32> {
    (0..16)
        .map(|i| {
            if code(id, changed) & (1 << i) != 0 {
                0.25
            } else {
                -0.25
            }
        })
        .collect()
}
fn mask<T: Into<f64>>(values: Vec<T>) -> u16 {
    assert_eq!(values.len(), 16);
    values.into_iter().enumerate().fold(0, |bits, (i, x)| {
        let x = x.into();
        assert_eq!(x.abs(), 0.25);
        bits | (u16::from(x > 0.) << i)
    })
}
fn graph(db: &DBreezeEngine, mode: &str, multi: bool) -> Result<()> {
    use dbreeze::vector::{Net8VectorTableParameters, TurboQuantMode, TurboQuantParams};
    let deferred = mode.starts_with("draft-");
    let mode = mode.strip_prefix("draft-").unwrap_or(mode);
    // For switch-* the flag identifies the writer of the initial graph.
    let switching = mode.starts_with("switch-");
    let mode = mode.strip_prefix("switch-").unwrap_or(mode);
    let alternate = mode == "alternate";
    let mode = if alternate { "seed" } else { mode };
    let initial = if multi { 3 } else { 1 };
    let workers = if switching && matches!(mode, "before" | "edit" | "undo") {
        4 - initial
    } else {
        initial
    };
    assert!(std::thread::available_parallelism()?.get() >= workers);
    let params = VectorTableParameters {
        quantity_of_logical_processors_to_compute: workers,
        bucket_size: if switching || multi { 20 } else { 100000 },
        ..Default::default()
    };
    let changed = matches!(mode, "edit" | "after" | "undo");
    let single = move |id| coords(id, changed);
    let double = move |id| single(id).into_iter().map(f64::from).collect::<Vec<_>>();
    let mut t = db.get_transaction()?;
    t.set_vector_table_parameters(
        "ef",
        VectorTableParameters {
            turbo_quant: TurboQuantParams {
                mode: TurboQuantMode::Mse,
                bit_width: 3,
                random_seed: 42,
            },
            ..params
        },
    )?;
    t.set_vector_table_parameters("ed", params)?;
    t.set_vector_loader("ef", move |id| Ok(single(id)));
    t.set_vector_loader("ed", move |id| Ok(double(id)));
    if matches!(mode, "seed" | "edit" | "undo") {
        t.synchronize_tables(&["ef", "ed"])?;
        let ids: Vec<i64> = if !changed {
            (-15..51).collect()
        } else {
            (51..67).chain([7, 46]).collect()
        };
        let mut f: Vec<_> = ids
            .iter()
            .map(|&id| (id, single(if alternate { 0 } else { id })))
            .collect();
        let mut d: Vec<_> = ids
            .iter()
            .map(|&id| (id, double(if alternate { 0 } else { id })))
            .collect();
        let removed = [-7, 39, 66, 1000];
        if deferred {
            let fp = Net8VectorTableParameters {
                get_item: Some(Rc::new(move |id| Ok(Some(single(id))))),
                quantity_of_logical_processors_to_compute: workers as i32,
                bucket_size: params.bucket_size as i32,
                ..Default::default()
            };
            let dp = Net8VectorTableParameters {
                get_item: Some(Rc::new(move |id| Ok(Some(double(id))))),
                quantity_of_logical_processors_to_compute: workers as i32,
                bucket_size: params.bucket_size as i32,
                ..Default::default()
            };
            t.vectors_insert_net8("ef", Some(&mut f), Some(&fp))?;
            t.vectors_insert_net8("ed", Some(&mut d), Some(&dp))?;
            // Only the external ID rows and the previously committed
            // graph are visible through LTrie before removal or commit.
            for table in ["ef", "ed"] {
                assert_eq!(t.count(table)?, if changed { 82 + 66 + 1 } else { 66 });
                assert_eq!(
                    t.verify_vector_table(table)?.nodes,
                    if changed { 84 } else { 66 }
                );
            }
            if changed {
                t.vectors_remove_net8("ef", Some(&removed), Some(&fp))?;
                t.vectors_remove_net8("ed", Some(&removed), Some(&dp))?;
            }
        } else {
            t.vectors_insert("ef", &f)?;
            t.vectors_insert("ed", &d)?;
            if changed {
                for table in ["ef", "ed"] {
                    t.vectors_remove(table, &removed)?;
                }
            }
        }
        if mode == "undo" {
            t.rollback();
        } else {
            t.commit()?;
        }
        return Ok(());
    }
    for table in ["ef", "ed"] {
        let mut counts = [0; 8];
        for row in t.select_forward::<Vec<u8>, Vec<u8>>(table)? {
            let row = row?;
            counts[row.key[0] as usize] += 1;
            if mode == "raw" {
                println!(
                    "{table} {} {}",
                    super::hex(&row.key),
                    super::hex(row.value_bytes()?.unwrap())
                );
            }
        }
        if mode == "raw" {
            continue;
        }
        assert_eq!(
            counts,
            [
                0,
                0,
                if changed { 84 } else { 66 },
                if switching && changed {
                    4
                } else if multi {
                    if changed { 6 } else { 3 }
                } else {
                    1
                },
                if changed { 82 } else { 66 },
                0,
                0,
                0
            ]
        );
        let stats = t.verify_vector_table(table)?;
        assert_eq!(stats.ids_without_payload, stats.ids);
        assert_eq!(stats.ids_with_multiple_payloads, 0);
        assert_eq!(stats.nodes, counts[2] as u64);
        assert_eq!(stats.buckets, counts[3] as u64);
        assert_eq!(stats.deleted, if changed { 5 } else { 0 });
        println!(
            "{table} {} {}",
            t.vectors_count(table, false)?,
            t.vectors_count(table, true)?
        );
        for skip in [false, true] {
            let ids = [7, -7, 7, -15, 66, 46, 99, 1];
            macro_rules! describe {
                ($ty:ty) => {
                    let pick = t
                        .vectors_get_by_external_id::<$ty>(table, &ids, skip)?
                        .into_iter()
                        .map(|(id, v)| format!("{id}/{}", mask(v)))
                        .collect::<Vec<_>>();
                    println!("pick {}", pick.join(","));
                    let all = t
                        .vectors_get_all::<$ty>(table, skip)?
                        .map(|row| {
                            let (id, v) = row?;
                            Ok(format!("{id}/{}", mask(v)))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    println!("all {}", all.join(","));
                };
            }
            if table == "ef" {
                describe!(f32);
            } else {
                describe!(f64);
            }
            for n in [1, 17, 26, 93] {
                for k in [1, 7, 128] {
                    let q = (0..16)
                        .map(|i| {
                            ((1 << i)
                                * if code(n, false) & (1 << i) != 0 {
                                    1
                                } else {
                                    -1
                                }) as f32
                        })
                        .collect::<Vec<_>>();
                    let hits = if table == "ef" {
                        t.vectors_search_similar(table, &q, k, skip)?
                            .into_iter()
                            .map(|(id, d)| format!("{id}/{:08X}", d.to_bits()))
                            .collect::<Vec<_>>()
                    } else {
                        t.vectors_search_similar(
                            table,
                            &q.into_iter().map(f64::from).collect::<Vec<_>>(),
                            k,
                            skip,
                        )?
                        .into_iter()
                        .map(|(id, d)| format!("{id}/{:016X}", d.to_bits()))
                        .collect::<Vec<_>>()
                    };
                    println!("hit {n} {k} {}", hits.join(","));
                }
            }
        }
    }
    Ok(())
}
