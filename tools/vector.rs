use dbreeze::{
    DBreezeEngine, Result, Scan,
    utils::gunzip,
    vector::{NeighbourSelection, VectorTableParameters},
};
fn data(n: i32, width: usize) -> impl Iterator<Item = i32> {
    let mut s = n as u32 + 11;
    (0..width).map(move |_| {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s >> 16) as i32 - 32768
    })
}
fn hex(v: &[u8]) -> String {
    use std::fmt::Write;
    v.iter().fold(String::new(), |mut s, b| {
        write!(&mut s, "{b:02X}").unwrap();
        s
    })
}
mod vector_external;
mod vector_modes;
fn repeated(engine: &DBreezeEngine, mode: &str) -> Result<()> {
    use dbreeze::vector::{Net8TurboQuantParams, Net8VectorTableParameters};
    for (quant, bits) in
        std::iter::once((0, 4)).chain((1..=2).flat_map(|q| (1..=8).map(move |w| (q, w))))
    {
        let single = format!("f{quant}{bits}");
        let double = format!("d{quant}{bits}");
        let settings = Net8TurboQuantParams {
            mode: quant,
            bit_width: bits,
            random_seed: 42,
        };
        let f = Net8VectorTableParameters::<f32> {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        };
        let d = Net8VectorTableParameters::<f64> {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        };
        f.turbo_quant.as_ref().unwrap().set(settings);
        d.turbo_quant.as_ref().unwrap().set(settings);
        if mode != "read" {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&[single.as_str(), double.as_str()])?;
            let ids = if mode == "create" {
                [1, 2, 1]
            } else {
                [2, 3, 3]
            };
            let mut points = ids
                .into_iter()
                .zip([[1., 2.], [2., 1.], [3., 0.]])
                .map(|(id, v)| (id, v.to_vec()))
                .collect::<Vec<_>>();
            let mut wide = points
                .clone()
                .into_iter()
                .map(|(id, v)| (id, v.into_iter().map(f64::from).collect()))
                .collect::<Vec<_>>();
            tx.vectors_insert_repeated_net8(&single, &mut points, Some(&f))?;
            tx.vectors_insert_repeated_net8(&double, &mut wide, Some(&d))?;
            for (_, v) in points {
                println!(
                    "{single} input {:08X} {:08X}",
                    v[0].to_bits(),
                    v[1].to_bits()
                );
            }
            tx.commit()?;
        }
        let mut tx = engine.get_transaction()?;
        for name in [single.as_str(), double.as_str()] {
            for row in tx.scan::<Vec<u8>, Vec<u8>>(name, Scan::default())? {
                let row = row?;
                println!("{name} {} {}", hex(&row.key), hex(&row.value()?.unwrap()));
            }
            if name == single {
                for (id, dist) in
                    tx.vectors_search_similar_net8(name, &mut [0., 1.], 10, Some(&f), true)?
                {
                    println!("{name} {id} {:08X}", dist.to_bits());
                }
            } else {
                for (id, dist) in
                    tx.vectors_search_similar_net8(name, &mut [0., 1.], 10, Some(&d), true)?
                {
                    println!("{name} {id} {:016X}", dist.to_bits());
                }
            }
        }
    }
    Ok(())
}

fn parallel_repeats(engine: &DBreezeEngine, mode: &str) -> Result<()> {
    let distinct = mode.starts_with("distinct-");
    let mode = mode.strip_prefix("distinct-").unwrap_or(mode);
    for workers in [2, 3, 4] {
        for replace in [false, true] {
            let p = dbreeze::vector::Net8VectorTableParameters::<f32> {
                quantity_of_logical_processors_to_compute: workers,
                bucket_size: 4,
                ..Default::default()
            };
            let name = format!("w{workers}{}", u8::from(replace));
            if mode != "read" {
                let mut tx = engine.get_transaction()?;
                if mode == "create" {
                    let mut input = (0..workers * 4)
                        .map(|i| {
                            if i % 4 == 0 {
                                let lane = if distinct { i / 4 } else { 0 };
                                (
                                    7,
                                    [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]][lane as usize]
                                        .to_vec(),
                                )
                            } else {
                                (i64::from(i) + 100, vec![0., 1.])
                            }
                        })
                        .collect::<Vec<_>>();
                    tx.vectors_insert_repeated_net8(&name, &mut input, Some(&p))?;
                } else if replace {
                    tx.vectors_insert_repeated_net8(&name, &mut [(7, vec![-1., 0.])], Some(&p))?;
                } else {
                    tx.vectors_remove_net8(&name, Some(&[7]), Some(&p))?;
                }
                tx.commit()?;
            }
            let mut tx = engine.get_transaction()?;
            let live = tx.vectors_count_net8(&name, Some(&p), false)?;
            let deleted = tx.vectors_count_net8(&name, Some(&p), true)?;
            let mut rows = tx
                .vectors_get_all_net8(&name, Some(&p), true)?
                .map(|r| r.map(|(id, _)| id))
                .collect::<Result<Vec<_>>>()?;
            rows.sort_unstable();
            let rows = rows
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let mut hits = tx
                .vectors_search_similar_net8(&name, &mut [1., 0.], 128, Some(&p), true)?
                .into_iter()
                .map(|(id, d)| format!("{id}/{:08X}", d.to_bits()))
                .collect::<Vec<_>>();
            hits.sort_unstable();
            if distinct {
                let key = dbreeze::data_types::to_index(5, &[&7_i64])?;
                let payload = tx.select::<_, Vec<u8>>(&name, key)?.value()?.unwrap();
                let coords = gunzip(&payload, 8)?;
                println!("{name} coords {}", hex(&coords));
            }
            println!("{name} {live} {deleted} {rows} {}", hits.join(","));
        }
    }
    Ok(())
}

fn cycle_rows(reader: &dbreeze::Transaction<'_>, name: &str) -> Result<()> {
    let fields = reader
        .scan::<Vec<u8>, Vec<u8>>(name, Scan::default())?
        .map(|r| {
            let r = r?;
            Ok(format!(
                "{}={}",
                hex(&r.key),
                hex(r.value_bytes()?.unwrap())
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    println!("{name} raw [{}]", fields.join(","));
    Ok(())
}

fn entry_cycles<T: dbreeze::vector::Component + Sync>(
    db: &DBreezeEngine,
    replay: bool,
    prefix: char,
    one: T,
    zero: T,
) -> Result<()> {
    let p = dbreeze::vector::Net8VectorTableParameters::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    for op in ["batch", "reuse", "restart", "search", "remove"] {
        for n in [2, 3, 7] {
            let name = format!("{prefix}-{op}-{n}");
            let open = || -> Result<_> {
                let mut t = db.get_transaction()?;
                if replay {
                    t.enable_vector_cache_replay_net8(&name, Some(&p))?;
                }
                Ok(t)
            };
            let add = |t: &mut dbreeze::Transaction<'_>, start: i64, end: i64| {
                let mut items = (start..=end)
                    .map(|id| {
                        (
                            id,
                            if id == 1 {
                                vec![one, zero]
                            } else {
                                vec![zero, one]
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                t.vectors_insert_net8(&name, Some(&mut items), Some(&p))
            };
            let query = |t: &mut dbreeze::Transaction<'_>, phase: &str| -> Result<()> {
                let ids = t
                    .vectors_search_similar_net8(&name, &mut [zero, one], 10, Some(&p), true)?
                    .into_iter()
                    .map(|(id, _)| id.to_string())
                    .collect::<Vec<_>>();
                println!("{name} {phase} [{}]", ids.join(","));
                Ok(())
            };
            if op == "restart" {
                let mut first = open()?;
                add(&mut first, 1, 1)?;
                first.commit()?;
            }
            {
                let mut t = open()?;
                if op == "batch" {
                    add(&mut t, 1, n)?;
                } else {
                    if op != "restart" {
                        add(&mut t, 1, 1)?;
                        match op {
                            "reuse" => t.commit()?,
                            "search" => query(&mut t, "trigger")?,
                            "remove" => t.vectors_remove_net8(&name, Some(&[99]), Some(&p))?,
                            _ => unreachable!(),
                        }
                    }
                    add(&mut t, 2, n)?;
                }
                t.commit()?;
                query(&mut t, "same")?;
            }
            let mut reader = db.get_transaction()?;
            query(&mut reader, "fresh")?;
            cycle_rows(&reader, &name)?;
        }
    }
    Ok(())
}

fn coordinate_cycles<T: dbreeze::vector::Component + Sync>(
    db: &DBreezeEngine,
    replay: bool,
    read_only: bool,
    prefix: char,
    one: T,
    zero: T,
) -> Result<()> {
    let p = dbreeze::vector::Net8VectorTableParameters::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    for warm in [false, true] {
        for flush in [false, true] {
            let name = format!(
                "{prefix}-{}-{}",
                if warm { "warm" } else { "cold" },
                if flush { "flush" } else { "pending" }
            );
            let rows = |t: &mut dbreeze::Transaction<'_>, phase: &str| -> Result<()> {
                let mut axes = Vec::new();
                for live in [true, false] {
                    for ids in [true, false] {
                        let values = if ids {
                            t.vectors_get_by_external_id_iter_net8(&name, &[1], Some(&p), live)
                                .collect::<Result<Vec<_>>>()?
                        } else {
                            t.vectors_get_all_iter_net8(&name, Some(&p), live)
                                .collect::<Result<Vec<_>>>()?
                        };
                        axes.push(match values.as_slice() {
                            [] => "-",
                            [(1, Some(v))] if v.len() == 2 => {
                                match (v[0].as_f64(), v[1].as_f64()) {
                                    (1., 0.) => "x",
                                    (0., 1.) => "y",
                                    _ => panic!("unexpected coordinates {name}"),
                                }
                            }
                            _ => panic!("unexpected ID {name}"),
                        });
                    }
                }
                println!("{name} {phase} {}", axes.join("/"));
                Ok(())
            };
            let search = |t: &mut dbreeze::Transaction<'_>, phase: &str| -> Result<()> {
                match t.vectors_search_similar_net8(&name, &mut [zero, one], 10, Some(&p), false) {
                    Ok(hits) => {
                        let axes = hits
                            .into_iter()
                            .map(|(id, d)| {
                                assert_eq!(id, 1);
                                match d.as_f64() {
                                    1. => "x",
                                    0. => "y",
                                    _ => panic!("unexpected distance {name}"),
                                }
                            })
                            .collect::<Vec<_>>();
                        println!("{name} {phase} [{}]", axes.join(","));
                    }
                    Err(e) => {
                        let missing = dbreeze::vector::Net8MissingVectorNode {
                            bucket: 0,
                            index: 1,
                        };
                        if e.get_ref().and_then(|v| v.downcast_ref()) != Some(&missing) {
                            return Err(e);
                        }
                        println!("{name} {phase} AggregateException/NullReferenceException");
                    }
                }
                Ok(())
            };
            if read_only {
                let mut reader = db.get_transaction()?;
                rows(&mut reader, "fresh")?;
                search(&mut reader, "reopen")?;
                cycle_rows(&reader, &name)?;
                continue;
            }
            {
                let mut seed = db.get_transaction()?;
                seed.vectors_insert_net8(&name, Some(&mut [(1, vec![one, zero])]), Some(&p))?;
                seed.commit()?;
            }
            {
                let mut t = db.get_transaction()?;
                if replay {
                    t.enable_vector_cache_replay_net8(&name, Some(&p))?;
                }
                if warm {
                    rows(&mut t, "seed")?;
                }
                t.vectors_insert_net8(&name, Some(&mut [(1, vec![zero, one])]), Some(&p))?;
                rows(&mut t, "draft")?;
                if flush {
                    search(&mut t, "trigger")?;
                }
                t.rollback_net8()?;
                rows(&mut t, "rollback")?;
                search(&mut t, "first")?;
                rows(&mut t, "after")?;
                search(&mut t, "second")?;
                t.commit()?;
                rows(&mut t, "commit")?;
            }
            let mut fresh = db.get_transaction()?;
            rows(&mut fresh, "fresh")?;
            search(&mut fresh, "reopen")?;
        }
    }
    Ok(())
}

fn cycles<T: dbreeze::vector::Component + Sync>(
    db: &DBreezeEngine,
    mode: Option<&str>,
    replay: bool,
    prefix: char,
    one: T,
    zero: T,
) -> Result<()> {
    use dbreeze::vector::Net8VectorTableParameters;
    for initial in 0..=2 {
        for draft in 1..=3 {
            for next in 0..=3 {
                let name = format!("{prefix}{initial}{draft}{next}");
                let p = Net8VectorTableParameters::<T> {
                    quantity_of_logical_processors_to_compute: 1,
                    ..Default::default()
                };
                let edit = |tx: &mut dbreeze::Transaction<'_>, op: i64| -> Result<()> {
                    match op {
                        0 => Ok(()),
                        3 => tx.vectors_remove_net8(&name, Some(&[1]), Some(&p)),
                        _ => tx.vectors_insert_net8(
                            &name,
                            Some(&mut [(op, vec![one, zero])]),
                            Some(&p),
                        ),
                    }
                };
                let state = |t: &mut dbreeze::Transaction<'_>, phase: &str| -> Result<()> {
                    let live = t.vectors_count_net8(&name, Some(&p), false)?;
                    let deleted = t.vectors_count_net8(&name, Some(&p), true)?;
                    let mut ids = t
                        .vectors_get_all_net8(&name, Some(&p), true)?
                        .map(|r| r.map(|(id, _)| id.to_string()))
                        .collect::<Result<Vec<_>>>()?;
                    ids.sort();
                    println!("{name} {phase} {live}/{deleted}:[{}]", ids.join(","));
                    Ok(())
                };
                if mode == Some("raw") {
                    cycle_rows(&db.get_transaction()?, &name)?;
                    continue;
                }
                if let Some(action @ ("replace" | "insert" | "remove")) = mode {
                    if initial == 0 || draft != 3 {
                        continue;
                    }
                    let mut writer = db.get_transaction()?;
                    let op = match action {
                        "replace" => 1,
                        "insert" => 2,
                        _ => 3,
                    };
                    edit(&mut writer, op)?;
                    writer.commit()?;
                    state(&mut writer, action)?;
                    continue;
                }
                if mode == Some("ids") {
                    for (phase, ignore) in [("live", true), ("all", false)] {
                        for (label, by_id) in [("ids", true), ("scan", false)] {
                            let mut t = db.get_transaction()?;
                            let ids = [2, -1, 1, 2, 1];
                            let encode =
                                |item: Result<dbreeze::vector::VectorEntry<T>>| -> Result<String> {
                                    let (id, values) = item?;
                                    let bits = values.map_or_else(
                                        || "null".to_owned(),
                                        |v| {
                                            v.into_iter()
                                                .map(|x| {
                                                    if prefix == 'f' {
                                                        format!(
                                                            "{:08X}",
                                                            (x.as_f64() as f32).to_bits()
                                                        )
                                                    } else {
                                                        format!("{:016X}", x.as_f64().to_bits())
                                                    }
                                                })
                                                .collect::<Vec<_>>()
                                                .join(".")
                                        },
                                    );
                                    Ok(format!("{id}/{bits}"))
                                };
                            let rows = if by_id {
                                t.vectors_get_by_external_id_iter_net8(
                                    &name,
                                    &ids,
                                    Some(&p),
                                    ignore,
                                )
                                .map(encode)
                                .collect::<Result<Vec<_>>>()?
                            } else {
                                t.vectors_get_all_iter_net8(&name, Some(&p), ignore)
                                    .map(encode)
                                    .collect::<Result<Vec<_>>>()?
                            };
                            println!("{name} {label}-{phase} [{}]", rows.join(","));
                        }
                    }
                    continue;
                }
                if mode == Some("search") {
                    for (phase, ignore) in [("live", true), ("all", false)] {
                        let mut t = db.get_transaction()?;
                        let hits = t.vectors_search_similar_net8(
                            &name,
                            &mut [one, zero],
                            10,
                            Some(&p),
                            ignore,
                        );
                        match hits {
                            Ok(values) => {
                                let rows = values
                                    .into_iter()
                                    .map(|(id, d)| {
                                        if prefix == 'f' {
                                            format!("{id}/{:08X}", (d.as_f64() as f32).to_bits())
                                        } else {
                                            format!("{id}/{:016X}", d.as_f64().to_bits())
                                        }
                                    })
                                    .collect::<Vec<_>>();
                                println!("{name} {phase} [{}]", rows.join(","));
                            }
                            Err(e) => {
                                let Some(cause) = e.get_ref().and_then(|v| {
                                    v.downcast_ref::<dbreeze::vector::Net8MissingCoordinates>()
                                }) else {
                                    return Err(e);
                                };
                                println!(
                                    "{name} {phase} AggregateException/{}",
                                    cause.inner.exception_name()
                                );
                            }
                        }
                    }
                    continue;
                }
                if mode == Some("read") {
                    state(&mut db.get_transaction()?, "fresh")?;
                    continue;
                }
                if initial > 0 {
                    let mut seed = db.get_transaction()?;
                    if replay {
                        seed.enable_vector_cache_replay_net8(&name, Some(&p))?;
                    }
                    edit(&mut seed, 1)?;
                    seed.commit()?;
                    if initial == 2 {
                        edit(&mut seed, 2)?;
                        seed.commit()?;
                    }
                }
                {
                    let mut t = db.get_transaction()?;
                    if replay {
                        t.enable_vector_cache_replay_net8(&name, Some(&p))?;
                    }
                    edit(&mut t, draft)?;
                    t.rollback_net8()?;
                    state(&mut t, "rollback")?;
                    edit(&mut t, next)?;
                    t.commit()?;
                    state(&mut t, "commit")?;
                }
                state(&mut db.get_transaction()?, "fresh")?;
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if matches!(args[1].as_str(), "cycles" | "cycles-replay") {
        let replay = args[1] == "cycles-replay";
        let db = match args.get(2) {
            Some(path) => DBreezeEngine::open(path)?,
            None => DBreezeEngine::memory()?,
        };
        let mode = args.get(3).map(String::as_str);
        if let Some(action @ ("coords" | "coords-read")) = mode {
            let read = action == "coords-read";
            coordinate_cycles(&db, replay, read, 'f', 1f32, 0f32)?;
            return coordinate_cycles(&db, replay, read, 'd', 1f64, 0f64);
        }
        if mode == Some("entry") {
            entry_cycles(&db, replay, 'f', 1f32, 0f32)?;
            return entry_cycles(&db, replay, 'd', 1f64, 0f64);
        }
        assert!(matches!(
            mode,
            None | Some("read" | "search" | "ids" | "raw" | "replace" | "insert" | "remove")
        ));
        cycles(&db, mode, replay, 'f', 1f32, 0f32)?;
        return cycles(&db, mode, replay, 'd', 1f64, 0f64);
    }
    if let Some(action) = args[1].strip_prefix("parallel-") {
        return parallel_repeats(&DBreezeEngine::open(&args[2])?, action);
    }
    if let Some(action) = args[1].strip_prefix("repeat-") {
        return repeated(&DBreezeEngine::open(&args[2])?, action);
    }
    if let Some(action) = args[1].strip_prefix("modes-") {
        return vector_modes::run(&DBreezeEngine::open(&args[2])?, action);
    }
    if let Some(action) = args[1].strip_prefix("ext-") {
        return vector_external::run(&DBreezeEngine::open(&args[2])?, action, args[3] == "true");
    }
    let wide = args[1] == "wide";
    let initial = args[1] == "initial";
    let mode = if wide || initial {
        "create"
    } else {
        args[1].as_str()
    };
    let single = |n| {
        data(n, if wide { 16 } else { 7 })
            .map(|v| v as f32)
            .collect::<Vec<_>>()
    };
    let double = |n| {
        data(n, if wide { 8 } else { 3 })
            .map(f64::from)
            .collect::<Vec<_>>()
    };
    let engine = DBreezeEngine::open(&args[2])?;
    let params = VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: if args[3] == "true" { 1 } else { 100000 },
        neighbour_selection: if args[3] == "true" {
            NeighbourSelection::Heuristic
        } else {
            NeighbourSelection::Simple
        },
        ..Default::default()
    };
    if matches!(mode, "create" | "extend" | "rollback") {
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["single", "double"])?;
        for table in ["single", "double"] {
            tx.set_vector_table_parameters(table, params)?;
        }
        if !initial && mode == "create" && args[3] == "true" {
            tx.vectors_insert("single", &[(-150, single(800))])?;
            tx.vectors_insert("double", &[(-150, double(800))])?;
        }
        let range = if mode == "create" { 0..257 } else { 257..296 };
        tx.vectors_insert(
            "single",
            &range
                .clone()
                .map(|n| (i64::from(n) - 10, single(n)))
                .collect::<Vec<_>>(),
        )?;
        tx.vectors_insert(
            "double",
            &range
                .map(|n| (i64::from(n) - 10, double(n)))
                .collect::<Vec<_>>(),
        )?;
        if mode != "create" {
            for table in ["single", "double"] {
                tx.vectors_remove(table, &[-9, 7, 100, 150, 99999])?;
            }
        }
        if mode == "rollback" {
            tx.rollback();
        } else {
            tx.commit()?;
        }
    }
    let mut tx = engine.get_transaction()?;
    for table in ["single", "double"] {
        tx.set_vector_table_parameters(table, params)?;
        for row in tx.scan::<Vec<u8>, Vec<u8>>(table, Scan::default())? {
            let row = row?;
            let mut value = row.value()?.unwrap();
            if row.key[0] == 5 {
                value = gunzip(&value, 1024)?;
            }
            println!("{table} {} {}", hex(&row.key), hex(&value));
        }
        println!(
            "count {} {}",
            tx.vectors_count(table, false)?,
            tx.vectors_count(table, true)?
        );
        for n in [1, 17, 88, 110, 160, 287, 1000, 1234] {
            for k in [0, 1, 7, 20] {
                for ignore in [false, true] {
                    let hits = if table == "single" {
                        tx.vectors_search_similar(table, &single(n), k, ignore)?
                            .into_iter()
                            .map(|(id, d)| format!("{id}/{:08X}", d.to_bits()))
                            .collect::<Vec<_>>()
                    } else {
                        tx.vectors_search_similar(table, &double(n), k, ignore)?
                            .into_iter()
                            .map(|(id, d)| format!("{id}/{:016X}", d.to_bits()))
                            .collect::<Vec<_>>()
                    };
                    println!("hit {n} {k} {} {}", u8::from(ignore), hits.join(","));
                }
            }
        }
    }
    Ok(())
}
