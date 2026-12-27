use dbreeze::{
    DBreezeEngine, Result, Transaction,
    vector::{Net8TurboQuantParams as Quant, Net8VectorTableParameters as Params},
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};
#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

fn show(q: Quant) -> String {
    format!(
        "{},{},{},{}",
        q.mode,
        q.bit_width,
        q.random_seed,
        q.is_enabled() as u8
    )
}
fn one(v: Option<Vec<f32>>) -> String {
    v.map_or_else(
        || "null".to_owned(),
        |v| v.iter().map(|x| format!("{:08X}", x.to_bits())).collect(),
    )
}
fn two(v: Option<Vec<f64>>) -> String {
    v.map_or_else(
        || "null".to_owned(),
        |v| v.iter().map(|x| format!("{:016X}", x.to_bits())).collect(),
    )
}
fn objects() -> Result<()> {
    let f = Params::<f32>::default();
    let d = Params::<f64>::default();
    println!(
        "defaults f {} {} {} {} {}",
        f.quantity_of_logical_processors_to_compute,
        f.bucket_size,
        f.neighbour_selection,
        f.get_item.is_none() as u8,
        show(f.turbo_quant.as_ref().unwrap().get())
    );
    println!(
        "defaults d {} {} {} {} {}",
        d.quantity_of_logical_processors_to_compute,
        d.bucket_size,
        d.neighbour_selection,
        d.get_item.is_none() as u8,
        show(d.turbo_quant.as_ref().unwrap().get())
    );
    for mode in [i32::MIN, -1, 0, 1, 2, 3, i32::MAX] {
        for bit_width in [i32::MIN, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 256, i32::MAX] {
            for random_seed in [i32::MIN, -42, 0, 42, i32::MAX] {
                let q = f.turbo_quant.as_ref().unwrap();
                q.set(Quant {
                    mode,
                    bit_width,
                    random_seed,
                });
                let copy = Clone::clone(&q.get());
                q.set(Quant {
                    mode: 0,
                    bit_width: -7,
                    random_seed: 16,
                });
                println!(
                    "clone {} {} {}",
                    show(copy),
                    show(q.get()),
                    show(d.turbo_quant.as_ref().unwrap().get())
                );
            }
        }
    }
    for cpu in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
        for size in [i32::MIN, -1, 0, 1, 17, 100000, i32::MAX] {
            for selection in [-1, 0, 1, 2] {
                let f = Params {
                    get_item: Some(Rc::new(move |k| {
                        Ok((k >= 0).then(|| vec![k as f32, size as f32]))
                    })),
                    quantity_of_logical_processors_to_compute: cpu,
                    bucket_size: size,
                    neighbour_selection: selection,
                    ..Default::default()
                };
                let d = Params {
                    get_item: Some(Rc::new(move |k| {
                        Ok((k != 0).then(|| vec![k as f64, cpu as f64]))
                    })),
                    quantity_of_logical_processors_to_compute: cpu,
                    bucket_size: size,
                    neighbour_selection: selection,
                    ..Default::default()
                };
                for id in [i64::MIN, -1, 0, 1, i64::MAX] {
                    let a = one(f.get_item.as_ref().unwrap()(id)?);
                    let b = two(d.get_item.as_ref().unwrap()(id)?);
                    println!(
                        "params {} {} {} {a} {} {} {} {b}",
                        f.quantity_of_logical_processors_to_compute,
                        f.bucket_size,
                        f.neighbour_selection,
                        d.quantity_of_logical_processors_to_compute,
                        d.bucket_size,
                        d.neighbour_selection
                    );
                }
            }
        }
    }
    Ok(())
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|x| format!("{x:02X}")).collect()
}
fn stored(t: &Transaction<'_>, table: &str) -> Result<String> {
    let mut list = Vec::new();
    for row in t.select_forward::<Vec<u8>, Vec<u8>>(table)? {
        let r = row?;
        list.push(match r.key[0] {
            3 => format!("3/{}", hex(&r.key)),
            k @ (4 | 6 | 7) => format!("{k}/{}", hex(r.value_bytes()?.unwrap())),
            k => k.to_string(),
        });
    }
    Ok(list.join(","))
}
fn lazy<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    fn consume<T>(it: impl Iterator<Item = Result<T>>, take: usize) -> Result<String> {
        it.take(take)
            .try_fold(0, |n, row| row.map(|_| n + 1))
            .map(|n| n.to_string())
    }
    let table = &format!("deferred{kind}");
    let point = || vec![T::from_f64(3.), T::from_f64(4.)];
    {
        let mut seed = db.get_transaction()?;
        let p = Params::<T> {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        };
        seed.vectors_insert_net8(table, Some(&mut [(3, point())]), Some(&p))?;
        seed.commit()?;
    }
    for op in 0..6 {
        for owner in [0, 1] {
            for take in 0..3 {
                if op >= 3 && (owner == 1 || take != 1) {
                    continue;
                }
                let mut tx = db.get_transaction()?;
                let original = tx.managed_thread_id_net8;
                if owner == 0 {
                    // In 1.145 the public field does not change the actual owner.
                    tx.managed_thread_id_net8 = -1;
                }
                let loader = |a, b| Params::<T> {
                    get_item: Some(Rc::new(move |_| {
                        Ok(Some(vec![T::from_f64(a), T::from_f64(b)]))
                    })),
                    ..Default::default()
                };
                let p = loader(1., 0.);
                let mut q = point();
                let ids = [3, 3];
                let stage = if op < 3 { "next" } else { "call" };
                let outcome = match op {
                    0 => consume(tx.vectors_get_all_iter_net8(table, Some(&p), true), take),
                    1 => consume(
                        tx.vectors_get_by_external_id_iter_net8(table, &ids, Some(&p), true),
                        take,
                    ),
                    2 => consume(
                        tx.vectors_search_similar_iter_net8(table, &mut q, 10, Some(&p), true),
                        take,
                    ),
                    3 => tx
                        .vectors_count_net8(table, Some(&p), false)
                        .map(|n| n.to_string()),
                    4 => {
                        let mut items = [(4, q)];
                        let result = tx.vectors_insert_net8(table, Some(&mut items), Some(&p));
                        [(_, q)] = items;
                        result.map(|_| "ok".to_owned())
                    }
                    _ => tx
                        .vectors_remove_net8(table, Some(&ids), Some(&p))
                        .map(|_| "ok".to_owned()),
                };
                tx.managed_thread_id_net8 = original;
                let result = match outcome {
                    Ok(s) => s,
                    Err(e) if dbreeze::exceptions::DBreezeException::from_io(&e).is_some() => {
                        "DBreezeException".to_owned()
                    }
                    Err(e) => return Err(e),
                };
                let selected =
                    entries(tx.vectors_get_all_net8(table, Some(&loader(0., 1.)), true)?)?;
                println!(
                    "defer{op} {m} {kind} {owner} {take} {stage} {result} {} {selected}",
                    show_point(&q)
                );
            }
        }
    }
    Ok(())
}
fn bind(db: &DBreezeEngine, m: &str) -> Result<()> {
    for variant in 0..9 {
        let table = &format!("load{variant}");
        {
            let mut t = db.get_transaction()?;
            t.vectors_insert_net8(
                table,
                Some(&mut [(3, vec![3f32, 4.])]),
                Some(&Params {
                    quantity_of_logical_processors_to_compute: 1,
                    ..Default::default()
                }),
            )?;
            t.commit()?;
        }
        let mut tx = db.get_transaction()?;
        let mut f = Params {
            get_item: Some(Rc::new(|_| Ok(Some(vec![5f32, 6.])))),
            ..Default::default()
        };
        let mut d = Params {
            get_item: Some(Rc::new(|_| Ok(Some(vec![7f64, 8.])))),
            ..Default::default()
        };
        let f2 = Params {
            get_item: Some(Rc::new(|_| Ok(Some(vec![9f32, 10.])))),
            ..Default::default()
        };
        let d2 = Params {
            get_item: Some(Rc::new(|_| Ok(Some(vec![11f64, 12.])))),
            ..Default::default()
        };
        tx.vectors_count_net8(
            table,
            match variant % 3 {
                0 => Some(&f),
                1 => Some(&f2),
                _ => None,
            },
            false,
        )?;
        tx.vectors_count_net8(table, Some(&d), false)?;
        d.get_item = Some(Rc::new(|_| Ok(None)));
        f.get_item = Some(Rc::new(|_| Ok(None)));
        if variant / 3 == 1 {
            tx.commit()?;
        }
        if variant / 3 == 2 {
            tx.rollback();
        }
        let a = one(tx
            .vectors_get_all_net8(table, Some(&f), true)?
            .next()
            .unwrap()?
            .1);
        let b = two(tx
            .vectors_get_all_net8(table, Some(&d2), true)?
            .next()
            .unwrap()?
            .1);
        let c = one(tx
            .vectors_get_by_external_id_net8(table, &[3], Some(&f2), true)?
            .next()
            .unwrap()?
            .1);
        println!("bind {m} {variant} {a} {b} {c}");
    }
    Ok(())
}
fn quant(db: &DBreezeEngine, m: &str) -> Result<()> {
    let mut n = 0;
    for mode in [0, 1, 2] {
        for bit_width in [0, 1, 4, 8] {
            for change in 0..5 {
                let table = &format!("quant{n}");
                n += 1;
                {
                    let mut tx = db.get_transaction()?;
                    let q = Rc::new(Cell::new(Quant {
                        mode,
                        bit_width,
                        random_seed: -33,
                    }));
                    let mut p = Params::<f32> {
                        quantity_of_logical_processors_to_compute: 1,
                        turbo_quant: Some(q.clone()),
                        ..Default::default()
                    };
                    tx.vectors_count_net8(table, Some(&p), false)?;
                    let mut v = q.get();
                    match change {
                        1 => v.bit_width = 6,
                        2 => v.mode = if mode == 1 { 2 } else { 1 },
                        3 => v.random_seed = 115,
                        4 => p.turbo_quant = Some(Rc::default()),
                        _ => {}
                    }
                    q.set(v);
                    tx.vectors_insert_net8(
                        table,
                        Some(&mut [(12, vec![3f32, 0., -4., 0.])]),
                        Some(&Params::default()),
                    )?;
                    tx.commit()?;
                }
                let t = db.get_transaction()?;
                println!(
                    "quant {m} {mode} {bit_width} {change} {}",
                    stored(&t, table)?
                );
            }
        }
    }
    Ok(())
}
fn bounds(db: &DBreezeEngine, m: &str, action: &str) -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut n = 0;
    for mode in [-1, 0, 1, 2, 3] {
        for size in [0, -1, 1, 100000] {
            for width in [-1, 0, 1, 4, 8, 9, 10] {
                let table = &format!("inv{n}");
                n += 1;
                let p = Params::<f32> {
                    quantity_of_logical_processors_to_compute: 1,
                    bucket_size: size,
                    turbo_quant: Some(Rc::new(Cell::new(Quant {
                        mode,
                        bit_width: width,
                        ..Default::default()
                    }))),
                    ..Default::default()
                };
                if action == "bounds-write" {
                    let mut t = db.get_transaction()?;
                    let mut rows = [(1, vec![3f32, 0., -4., 0.])];
                    let before = t.vectors_count_net8(table, Some(&p), false)?;
                    let write = match t.vectors_insert_net8(table, Some(&mut rows), Some(&p)) {
                        Ok(()) => "ok",
                        Err(e)
                            if FieldError::from_io(&e) == Some(FieldError::ArgumentOutOfRange) =>
                        {
                            "ArgumentOutOfRangeException"
                        }
                        Err(e) => return Err(e),
                    };
                    let count = t.count(table)?;
                    t.commit()?;
                    println!(
                        "boundary {m} {mode} {size} {width} {before} {write} {} {count}",
                        show_point(&rows[0].1)
                    );
                } else if action == "bounds-add" {
                    let mut t = db.get_transaction()?;
                    let valid = Params::<f32> {
                        quantity_of_logical_processors_to_compute: 1,
                        ..Default::default()
                    };
                    t.vectors_insert_net8(
                        table,
                        Some(&mut [(2, vec![0., 1., 0., 0.])]),
                        Some(&valid),
                    )?;
                    t.commit()?;
                }
                let mut t = db.get_transaction()?;
                let count = t.vectors_count_net8::<f32>(table, None, false)?;
                let points = entries(t.vectors_get_all_net8::<f32>(table, None, true)?)?;
                println!(
                    "after {m} {mode} {size} {width} {count} [{points}] [{}]",
                    raw_rows(&t, table)?
                );
            }
        }
    }
    Ok(())
}
use dbreeze::vector::Component;
trait Bits: Component + Sync {
    fn bits(self) -> String;
}
impl Bits for f32 {
    fn bits(self) -> String {
        format!("{:08X}", self.to_bits())
    }
}
impl Bits for f64 {
    fn bits(self) -> String {
        format!("{:016X}", self.to_bits())
    }
}
fn show_point<T: Bits>(point: &[T]) -> String {
    point.iter().map(|x| x.bits()).collect()
}
fn entries<T: Bits>(rows: impl Iterator<Item = Result<(i64, Option<Vec<T>>)>>) -> Result<String> {
    rows.map(|row| {
        let (id, point) = row?;
        let bits = point
            .as_deref()
            .map_or_else(|| "null".to_owned(), show_point);
        Ok(format!("{id}/{bits}"))
    })
    .collect::<Result<Vec<_>>>()
    .map(|v| v.join(","))
}
fn check<T: Bits>(t: &mut Transaction<'_>, table: &str, p: &Params<T>, tag: &str) -> Result<()> {
    let ids = [2, 10, -7, 11, 2, 11, 12, 99, -7];
    println!(
        "counts {tag} {} {}",
        t.vectors_count_net8(table, Some(p), false)?,
        t.vectors_count_net8(table, Some(p), true)?
    );
    for ignore in [true, false] {
        println!(
            "all {tag} {} [{}]",
            ignore as u8,
            entries(t.vectors_get_all_net8(table, Some(p), ignore)?)?
        );
        println!(
            "ids {tag} {} [{}]",
            ignore as u8,
            entries(t.vectors_get_by_external_id_net8(table, &ids, Some(p), ignore)?)?
        );
        for k in [-1, 0, 1, 2, 10] {
            let mut query = [4., -2., 3., 7.].map(T::from_f64);
            let hits = t.vectors_search_similar_net8(table, &mut query, k, Some(p), ignore)?;
            let hits = hits
                .iter()
                .map(|(id, d)| format!("{id}/{}", d.bits()))
                .collect::<Vec<_>>()
                .join(",");
            println!(
                "query {tag} {} {k} {} [{hits}]",
                ignore as u8,
                show_point(&query)
            );
        }
    }
    Ok(())
}
fn insert<T: Bits>(
    t: &mut Transaction<'_>,
    table: &str,
    p: &Params<T>,
    step: i32,
    tag: &str,
) -> Result<()> {
    let rows = if step == 0 {
        vec![
            (-7, [0., 0., 0., 0.]),
            (2, [3., 4., 0., 0.]),
            (10, [2., 1., -1., 8.]),
            (11, [1e-14, 0., 1e-14, 0.]),
        ]
    } else {
        vec![(2, [3., 0., -1., -1.]), (12, [1., 3., -7., 5.])]
    };
    let mut points = rows
        .into_iter()
        .map(|(id, v)| (id, v.map(T::from_f64).to_vec()))
        .collect::<Vec<_>>();
    t.vectors_insert_net8(table, Some(&mut points), Some(p))?;
    println!(
        "insert {tag} {}",
        entries(points.into_iter().map(|(id, v)| Ok((id, Some(v)))))?
    );
    Ok(())
}
fn flow<T: Bits>(db: &DBreezeEngine, m: &str, table: &str, p: Params<T>) -> Result<()> {
    let tag = format!("{m} {table}");
    {
        let mut t = db.get_transaction()?;
        t.vectors_remove_net8(table, None, Some(&p))?;
        t.vectors_insert_net8(table, None, Some(&p))?;
        assert!(
            t.vectors_get_by_external_id_net8(table, &[], Some(&p), true)?
                .next()
                .is_none()
        );
        check(&mut t, table, &p, &format!("{tag} empty"))?;
        insert(&mut t, table, &p, 0, &format!("{tag} seed"))?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        check(&mut t, table, &p, &format!("{tag} seed"))?;
        t.vectors_remove_net8(table, Some(&[-7, 2, 2, 0]), Some(&p))?;
        check(&mut t, table, &p, &format!("{tag} undo"))?;
        t.rollback();
    }
    {
        let mut t = db.get_transaction()?;
        check(&mut t, table, &p, &format!("{tag} back"))?;
        t.vectors_remove_net8(table, Some(&[10, 2, 2, 99]), Some(&p))?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        check(&mut t, table, &p, &format!("{tag} remove"))?;
        insert(&mut t, table, &p, 1, &format!("{tag} change"))?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        check(&mut t, table, &p, &format!("{tag} change"))?;
        t.vectors_remove_net8(table, Some(&[]), Some(&p))?;
        t.vectors_remove_net8(table, Some(&[-7, 2, 10, 11, 12]), Some(&p))?;
        t.commit()?;
    }
    let mut t = db.get_transaction()?;
    check(&mut t, table, &p, &format!("{tag} final"))
}
fn flows(db: &DBreezeEngine, m: &str) -> Result<()> {
    flow(
        db,
        m,
        "f",
        Params::<f32> {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        },
    )?;
    flow(
        db,
        m,
        "d",
        Params::<f64> {
            quantity_of_logical_processors_to_compute: 1,
            turbo_quant: None,
            ..Default::default()
        },
    )?;
    for mode in [1, 2] {
        for bit_width in [1, 4, 8, 9] {
            if mode == 1 && bit_width == 9 {
                continue;
            }
            flow(
                db,
                m,
                &format!("q{mode}{bit_width}"),
                Params::<f32> {
                    quantity_of_logical_processors_to_compute: 1,
                    turbo_quant: Some(Rc::new(Cell::new(Quant {
                        mode,
                        bit_width,
                        random_seed: -555,
                    }))),
                    ..Default::default()
                },
            )?;
        }
    }
    Ok(())
}
fn entry(db: &DBreezeEngine, m: &str) -> Result<()> {
    let settings = Params {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    fn hit(t: &mut Transaction<'_>, table: &str, p: &Params<f32>) -> Result<String> {
        Ok(
            t.vectors_search_similar_net8(table, &mut [1., 0.], 10, Some(p), true)?
                .into_iter()
                .map(|(id, _)| id.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )
    }
    for variant in 0..7 {
        for id in [1, 2] {
            let table = &format!("entry{variant}x{id}");
            {
                let mut t = db.get_transaction()?;
                t.vectors_insert_net8(
                    table,
                    Some(&mut [(1, vec![1., 0.]), (2, vec![0., 1.])]),
                    Some(&settings),
                )?;
                t.commit()?;
            }
            {
                let mut t = db.get_transaction()?;
                match variant {
                    1 => {
                        t.vectors_count_net8(table, Some(&settings), false)?;
                    }
                    2 => {
                        t.vectors_get_all_net8(table, Some(&settings), true)?
                            .collect::<Result<Vec<_>>>()?;
                    }
                    3 => {
                        hit(&mut t, table, &settings)?;
                    }
                    4 => t.vectors_remove_net8(table, Some(&[9]), Some(&settings))?,
                    5 => {
                        t.vectors_count_net8(table, Some(&settings), false)?;
                        t.commit()?;
                    }
                    6 => {
                        t.vectors_count_net8(table, Some(&settings), false)?;
                        t.rollback();
                    }
                    _ => {}
                }
                t.vectors_remove_net8(table, Some(&[id]), Some(&settings))?;
                let current = t
                    .vectors_get_all_net8(table, Some(&settings), true)?
                    .map(|r| r.map(|(i, _)| i.to_string()))
                    .collect::<Result<Vec<_>>>()?
                    .join(",");
                println!(
                    "entry {m} {variant} {id} {} {current} {} {}",
                    t.vectors_count_net8(table, Some(&settings), false)?,
                    hit(&mut t, table, &settings)?,
                    hit(&mut t, table, &settings)?
                );
                assert_eq!(
                    t.vectors_search_similar(table, &[1f32, 0.], 10, true)?
                        .len(),
                    1
                );
                t.commit()?;
            }
            let mut fresh = db.get_transaction()?;
            println!(
                "fresh {m} {variant} {id} {}",
                hit(&mut fresh, table, &settings)?
            );
        }
    }
    Ok(())
}
fn coordinates<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str, step: u8) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 8,
        ..Default::default()
    };
    for n in [
        1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 63, 128, 384, 769, 1024,
    ] {
        let table = &format!("coords{kind}{n}");
        if step < 2 {
            let mut t = db.get_transaction()?;
            if step == 1 {
                t.vectors_remove_net8(table, Some(&[1]), Some(&p))?;
            }
            let ids: &[i64] = if step == 0 { &[1, 2] } else { &[3] };
            let mut rows = ids
                .iter()
                .map(|&id| {
                    (
                        id,
                        (0..n)
                            .map(|i| T::from_f64(((i * 17 + id * 13) % 31 - 15) as f64))
                            .collect(),
                    )
                })
                .collect::<Vec<_>>();
            t.vectors_insert_net8(table, Some(&mut rows), Some(&p))?;
            t.commit()?;
        }
        let mut read = db.get_transaction()?;
        let mut bytes = Vec::new();
        for row in read.select_forward::<Vec<u8>, Vec<u8>>(table)? {
            let r = row?;
            if r.key[0] == 5 {
                bytes.push(format!(
                    "{}/{}",
                    hex(&r.key),
                    hex(r.value_bytes()?.unwrap())
                ));
            }
        }
        let ids = read
            .vectors_get_by_external_id_net8(table, &[1, 2, 3], Some(&p), true)?
            .map(|r| r.map(|(id, v)| format!("{id}/{}", v.unwrap().len())))
            .collect::<Result<Vec<_>>>()?;
        println!(
            "coordinate-bytes {m} {kind} {step} {n} [{}] [{}]",
            ids.join(","),
            bytes.join(",")
        );
    }
    Ok(())
}

fn payload(db: &DBreezeEngine, m: &str, step: u8) -> Result<()> {
    coordinates::<f32>(db, m, "f", step)?;
    coordinates::<f64>(db, m, "d", step)
}

fn insert_finite<T: Bits>(
    tx: &mut Transaction<'_>,
    table: &str,
    rows: &mut [(i64, Option<Vec<T>>)],
    p: &Params<T>,
) -> Result<String> {
    let original = entries(rows.iter().cloned().map(Ok))?;
    let count = tx.count(table)?;
    let result = status(tx.vectors_insert_nullable_net8(table, Some(rows), Some(p)))?;
    assert_eq!(entries(rows.iter().cloned().map(Ok))?, original);
    if result != "ok" {
        assert_eq!(tx.count(table)?, count);
        for (_, point) in rows.iter_mut() {
            for x in point.iter_mut().flatten() {
                if !x.as_f64().is_finite() {
                    *x = T::from_f64(0.);
                }
            }
        }
        tx.vectors_insert_nullable_net8(table, Some(rows), Some(p))?;
    }
    Ok(format!(
        "{result} [{original}] [{}]",
        entries(rows.iter().cloned().map(Ok))?
    ))
}

fn stored_special<T: Bits>(
    db: &DBreezeEngine,
    action: &str,
    kind: &str,
    count: i64,
    pos: i64,
    mode: i64,
) -> Result<()> {
    let name = &format!("ie{kind}-{count}-{pos}-{mode}");
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 8,
        ..Default::default()
    };
    let mut tx = db.get_transaction()?;
    if matches!(action, "special-seed" | "special-extend") {
        let limits = if kind == "f" {
            f32::MAX as f64
        } else {
            f64::MAX
        };
        let indices = if action == "special-seed" {
            0..count
        } else {
            count..count + 1
        };
        let mut rows = indices
            .map(|i| {
                let pair = if i != pos {
                    [(i - 2) as f64, (3 - i) as f64]
                } else {
                    match mode {
                        0 => [f64::from_bits(0xfff8_0000_0000_0000), 1.],
                        1 => [f64::INFINITY, -2.],
                        2 => [f64::NEG_INFINITY, 2.],
                        3 => [limits, -3.],
                        _ => [f64::from_bits(1); 2],
                    }
                };
                (i + 1, Some(pair.map(T::from_f64).to_vec()))
            })
            .collect::<Vec<_>>();
        let state = insert_finite(&mut tx, name, &mut rows, &p)?;
        tx.commit()?;
        println!("ieee-insert {action} {name} {state}");
        return Ok(());
    }
    if matches!(action, "special-raw" | "special-added") {
        let mut rows = Vec::new();
        for r in tx.select_forward::<Vec<u8>, Vec<u8>>(name)? {
            let row = r?;
            rows.push(format!(
                "{}/{}",
                hex(&row.key),
                hex(row.value_bytes()?.unwrap())
            ));
        }
        println!("ieee-insert {action} {name} [{}]", rows.join(","));
        return Ok(());
    }
    if action == "special-delete" {
        tx.vectors_remove_net8(name, Some(&[pos + 1]), Some(&p))?;
        return tx.commit();
    }
    for filter in [false, true] {
        let points = entries(tx.vectors_get_all_net8(name, Some(&p), filter)?)?;
        for k in [1, 2, 4, 10] {
            let q = &mut [T::from_f64(3.), T::from_f64(4.)];
            let hits = tx
                .vectors_search_similar_net8(name, q, k, Some(&p), filter)?
                .into_iter()
                .map(|(i, d)| format!("{i}/{}", d.bits()))
                .collect::<Vec<_>>()
                .join(",");
            let group = if action == "special-extended" {
                "ieee-extend"
            } else {
                "stored-special"
            };
            println!(
                "{group} {action} {name} {} {k} [{points}] [{hits}]",
                filter as u8
            );
        }
    }
    Ok(())
}

fn ieee_edges<T: Bits>(db: &DBreezeEngine, kind: &str) -> Result<()> {
    for width in [3, 4, 7, 8, 9, 16, 17] {
        for selection in [0, 1] {
            let table = &format!("edges{kind}{width}{selection}");
            let p = Params::<T> {
                quantity_of_logical_processors_to_compute: 1,
                bucket_size: 1,
                neighbour_selection: selection,
                ..Default::default()
            };
            let point = |id: i64| {
                let mut a = (0..width)
                    .map(|i| ((id * 19 + i as i64 * 11) % 47 - 23) as f64)
                    .collect::<Vec<_>>();
                match id % 13 {
                    2 => a[0] = f64::from_bits(0x7ff8_4000_0000_0000),
                    4 => a[width - 1] = f64::INFINITY,
                    5 => {
                        a[width / 2] = if kind == "f" {
                            f32::MAX as f64
                        } else {
                            f64::MAX
                        }
                    }
                    6 => a[width / 2] = f64::NEG_INFINITY,
                    _ => {}
                }
                a.into_iter().map(T::from_f64).collect::<Vec<_>>()
            };
            {
                let mut tx = db.get_transaction()?;
                for (first, count) in [(0, 1), (1, 45)] {
                    let mut rows = (first..first + count)
                        .map(|i| (i, Some(point(i))))
                        .collect::<Vec<_>>();
                    let state = insert_finite(&mut tx, table, &mut rows, &p)?;
                    println!("ieee-edges {table} input{first} {state}");
                }
                tx.commit()?;
            }
            let mut read = db.get_transaction()?;
            for row in read.select_forward::<Vec<u8>, Vec<u8>>(table)? {
                let r = row?;
                println!(
                    "ieee-edges {table} {} {}",
                    hex(&r.key),
                    hex(r.value_bytes()?.unwrap())
                );
            }
            for k in [1, 3, 7, 16, 47] {
                let hits = read
                    .vectors_search_similar_net8(table, &mut point(0), k, Some(&p), true)?
                    .into_iter()
                    .map(|(i, d)| format!("{i}/{}", d.bits()))
                    .collect::<Vec<_>>()
                    .join(",");
                println!("ieee-edges {table} k{k} [{hits}]");
            }
        }
    }
    Ok(())
}

fn ieee_quant(db: &DBreezeEngine, action: &str) -> Result<()> {
    for mode in [1, 2] {
        for bits in 1..=8 {
            for width in [3_usize, 8, 17] {
                let p = Params::<f32> {
                    quantity_of_logical_processors_to_compute: 1,
                    turbo_quant: Some(Rc::new(Cell::new(Quant {
                        mode,
                        bit_width: bits,
                        random_seed: -33,
                    }))),
                    ..Default::default()
                };
                let table = &format!("quant{mode}_{bits}_{width}");
                let point = |id: usize| {
                    let mut a = (0..width)
                        .map(|i| ((id * 19 + i * 11) % 47) as f32 - 23.)
                        .collect::<Vec<_>>();
                    match id {
                        1 => a[0] = f32::from_bits(0x7fc2_0000),
                        2 => a[width - 1] = f32::INFINITY,
                        3 => a[width / 2] = f32::NEG_INFINITY,
                        4 => a[0] = f32::MAX,
                        5 => a.fill(f32::from_bits(1)),
                        _ => {}
                    }
                    a
                };
                let mut tx = db.get_transaction()?;
                let label = format!("ieee-quant {action} {table}");
                if matches!(action, "quant-seed" | "quant-add") {
                    let ids = if action == "quant-seed" { 0..6 } else { 6..8 };
                    let mut rows = ids.map(|i| (i as i64, Some(point(i)))).collect::<Vec<_>>();
                    let state = insert_finite(&mut tx, table, &mut rows, &p)?;
                    tx.commit()?;
                    println!("{label} input {state}");
                    continue;
                }
                for row in tx.select_forward::<Vec<u8>, Vec<u8>>(table)? {
                    let r = row?;
                    println!("{label} {} {}", hex(&r.key), hex(r.value_bytes()?.unwrap()));
                }
                println!(
                    "{label} all [{}]",
                    entries(tx.vectors_get_all_net8(table, Some(&p), true)?)?
                );
                println!(
                    "{label} ids [{}]",
                    entries(tx.vectors_get_by_external_id_net8(
                        table,
                        &[7, 3, 2, 1, 1, 0],
                        Some(&p),
                        true
                    )?)?
                );
                for k in [1, 3, 9] {
                    let hits = tx
                        .vectors_search_similar_net8(table, &mut point(0), k, Some(&p), true)?
                        .into_iter()
                        .map(|(i, d)| format!("{i}/{}", d.bits()))
                        .collect::<Vec<_>>()
                        .join(",");
                    println!("{label} k{k} [{hits}]");
                }
            }
        }
    }
    Ok(())
}

fn widths<T: Bits>(db: &DBreezeEngine, action: &str, kind: &str) -> Result<()> {
    let point = |id: usize, n: usize| {
        (0..n)
            .map(|i| T::from_f64(((id * 19 + i * 11) % 47) as f64 - 23.))
            .collect::<Vec<_>>()
    };
    if action == "width-try" {
        let lengths = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65];
        let p = Params::<T> {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        };
        for left in lengths {
            for right in lengths {
                let table = &format!("w{kind}_{left}_{right}");
                let mut tx = db.get_transaction()?;
                let mut rows = [
                    (1, point(1, left)),
                    (2, point(2, right)),
                    (3, point(3, if left == right { left } else { 65 })),
                ];
                let status = match tx.vectors_insert_net8(table, Some(&mut rows), Some(&p)) {
                    Ok(()) => "ok",
                    Err(e) => match dbreeze::utils::FieldError::from_io(&e) {
                        Some(kind) => kind.exception_name(),
                        None => return Err(e),
                    },
                };
                let values = entries(rows.into_iter().map(|(id, v)| Ok((id, Some(v)))))?;
                println!("width-try {kind} {left} {right} {status} [{values}]");
                tx.rollback();
            }
        }
        return Ok(());
    }
    let shapes = [1, 3, 7, 8, 16, 33, 65];
    for mode in 0..=if kind == "f" { 2 } else { 0 } {
        for (step, &dimension) in shapes.iter().enumerate() {
            for bucket in [1, 32] {
                let table = &format!("width{kind}_{mode}_{step}_{bucket}");
                let p = Params::<T> {
                    quantity_of_logical_processors_to_compute: 1,
                    bucket_size: bucket,
                    turbo_quant: Some(Rc::new(Cell::new(Quant {
                        mode,
                        bit_width: 4,
                        random_seed: -33,
                    }))),
                    ..Default::default()
                };
                let mut tx = db.get_transaction()?;
                let label = format!("width-file {action} {table}");
                if matches!(action, "width-seed" | "width-add") {
                    let seed = action == "width-seed";
                    let check = if seed {
                        "seed"
                    } else {
                        status(tx.vectors_insert_net8(
                            table,
                            Some(&mut [(4, point(4, dimension + 1))]),
                            Some(&p),
                        ))?
                    };
                    let mut rows = (if seed { 1..=3 } else { 4..=5 })
                        .map(|id| (id as i64, point(id, dimension)))
                        .collect::<Vec<_>>();
                    tx.vectors_insert_net8(table, Some(&mut rows), Some(&p))?;
                    tx.commit()?;
                    println!(
                        "{label} input {check} [{}]",
                        entries(rows.into_iter().map(|(id, v)| Ok((id, Some(v)))))?
                    );
                    continue;
                }
                let mut raw = Vec::new();
                for row in tx.select_forward::<Vec<u8>, Vec<u8>>(table)? {
                    let row = row?;
                    raw.push(format!(
                        "{}/{}",
                        hex(&row.key),
                        hex(row.value_bytes()?.unwrap())
                    ));
                }
                println!("{label} raw [{}]", raw.join(","));
                println!(
                    "{label} all [{}]",
                    entries(tx.vectors_get_all_net8(table, Some(&p), true)?)?
                );
                for (probe, n) in [
                    ("short", dimension - 1),
                    ("long", dimension + 1),
                    ("exact", dimension),
                    ("repeat", dimension),
                ] {
                    println!(
                        "{label} {probe} [{}]",
                        query_bits(&mut tx, table, &mut point(10, n), 9, &p)?
                    );
                }
                drop(tx);
                for (probe, n) in [("long-fresh", dimension + 1), ("fresh", dimension)] {
                    let mut fresh = db.get_transaction()?;
                    println!(
                        "{label} {probe} [{}]",
                        query_bits(&mut fresh, table, &mut point(10, n), 9, &p)?
                    );
                }
            }
        }
    }
    Ok(())
}

fn status(r: Result<()>) -> Result<&'static str> {
    match r {
        Ok(()) => Ok("ok"),
        Err(e) => match dbreeze::utils::FieldError::from_io(&e) {
            Some(field) => Ok(field.exception_name()),
            None if dbreeze::utils::LockError::from_io(&e)
                == Some(dbreeze::utils::LockError::Recursion) =>
            {
                Ok("LockRecursionException")
            }
            None if e.kind() == std::io::ErrorKind::InvalidData => Ok("InvalidDataException"),
            None => Err(e),
        },
    }
}

fn observed<T: ToString>(r: Result<T>) -> Result<String> {
    match r {
        Ok(v) => Ok(v.to_string()),
        Err(e) => Ok(status(Err(e))?.to_owned()),
    }
}

fn raw_rows(tx: &Transaction<'_>, table: &str) -> Result<String> {
    let mut raw = Vec::new();
    for row in tx.select_forward::<Vec<u8>, Vec<u8>>(table)? {
        let row = row?;
        raw.push(format!(
            "{}/{}",
            hex(&row.key),
            hex(row.value_bytes()?.unwrap())
        ));
    }
    Ok(raw.join(","))
}

fn interrupted_rows<T: Bits>(
    tx: &mut Transaction<'_>,
    table: &str,
    p: &Params<T>,
    query: &mut [T],
) -> Result<(String, String, String)> {
    let raw = raw_rows(tx, table)?;
    let all = entries(tx.vectors_get_all_net8(table, Some(p), true)?)?;
    let hits = match tx.vectors_search_similar_net8(table, query, 10, Some(p), true) {
        Ok(rows) => rows
            .iter()
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>()
            .join(","),
        Err(e) => match e
            .get_ref()
            .and_then(|v| v.downcast_ref::<dbreeze::vector::Net8MissingCoordinates>())
        {
            Some(missing) => missing.inner.exception_name().to_owned(),
            None => return Err(e),
        },
    };
    Ok((raw, all, hits))
}

fn interrupted_batches<T: Bits>(db: &DBreezeEngine, action: &str, kind: &str) -> Result<()> {
    let cases = [
        (999, false, 2000, false, false),
        (1000, true, 2000, false, false),
        (1000, false, 2000, false, false),
        (1001, true, 2000, false, false),
        (1001, false, 2000, false, false),
        (1001, false, 2000, true, false),
        (1001, false, 1000, false, false),
        (1001, true, 1000, false, false),
        (1002, false, 2000, false, true),
        (1000, true, 2000, false, true),
        (1000, false, 1000, false, false),
        (-1, false, 2000, false, false),
    ];
    for (variant, (pos, nil, capacity, undo, duplicate)) in cases.into_iter().enumerate() {
        let table = &format!("batch{kind}{variant:02}");
        let p = Params::<T> {
            quantity_of_logical_processors_to_compute: 1,
            bucket_size: capacity,
            ..Default::default()
        };
        let mut tx = db.get_transaction()?;
        if action == "batches-read" {
            let (raw, all, hits) = interrupted_rows(
                &mut tx,
                table,
                &p,
                &mut [T::from_f64(1.), T::from_f64(0.), T::from_f64(0.)],
            )?;
            println!(
                "batches-read {table} {} {} [{raw}] [{all}] [{hits}]",
                tx.vectors_count_net8(table, Some(&p), false)?,
                tx.vectors_count_net8(table, Some(&p), true)?
            );
            continue;
        }
        let mut rows = (0..1004)
            .map(|i| {
                let mut s = i as u32 + 11;
                let v = if i == pos && nil {
                    None
                } else {
                    Some(
                        (0..if i == pos { 1 } else { 3 })
                            .map(|_| {
                                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                                T::from_f64((s >> 16) as f64 - 32768.)
                            })
                            .collect::<Vec<_>>(),
                    )
                };
                (if duplicate && i == 1003 { 7 } else { i as i64 }, v)
            })
            .collect::<Vec<_>>();
        let error = status(tx.vectors_insert_nullable_net8(table, Some(&mut rows), Some(&p)))?;
        let live = tx.vectors_count_net8(table, Some(&p), false)?;
        let deleted = tx.vectors_count_net8(table, Some(&p), true)?;
        if undo {
            tx.rollback();
        }
        let finish = status(tx.commit())?;
        println!(
            "batches-write {table} {error} {live} {deleted} {finish} [{}]",
            entries(rows.into_iter().map(Ok))?
        );
    }
    Ok(())
}

fn empty_removals<T: Bits>(db: &DBreezeEngine, mode: &str, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let sets = [
        None,
        Some(&[][..]),
        Some(&[1][..]),
        Some(&[i64::MIN, 0, i64::MAX, 0][..]),
    ];
    for seed in 0..3 {
        for (test, ids) in sets.into_iter().enumerate() {
            for commit in [false, true] {
                let table = &format!("empty{kind}{seed}{test}{}", commit as u8);
                if seed > 0 {
                    let mut first = db.get_transaction()?;
                    if seed == 1 {
                        first.insert(table, 0_i32, 0_i32)?;
                        assert!(first.remove_key(table, 0_i32)?);
                    } else {
                        let mut points = [(1, vec![T::from_f64(1.), T::from_f64(3.)])];
                        first.vectors_insert_net8(table, Some(&mut points), Some(&p))?;
                    }
                    first.commit()?;
                }
                let exists = || db.scheme().if_user_table_exists(table).map(u8::from);
                let start = exists()?;
                let mut tx = db.get_transaction()?;
                tx.vectors_remove_net8(table, ids, Some(&p))?;
                let during = exists()?;
                let live = tx.vectors_count_net8(table, Some(&p), false)?;
                let deleted = tx.vectors_count_net8(table, Some(&p), true)?;
                if commit {
                    tx.commit()?;
                } else {
                    tx.rollback();
                }
                drop(tx);
                let mut fresh = db.get_transaction()?;
                println!(
                    "marks-empty {mode} {table} {start} {during} {live} {deleted} {} {} {}",
                    exists()?,
                    fresh.vectors_count_net8(table, Some(&p), false)?,
                    fresh.vectors_count_net8(table, Some(&p), true)?
                );
            }
        }
    }
    Ok(())
}

fn removal_addresses<T: Bits>(db: &DBreezeEngine, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let key = vec![4u8, 128, 0, 0, 0, 0, 0, 0, 2];
    let address = vec![128u8, 0, 0, 0, 128, 0, 0, 1];
    let mut cases = vec![None];
    cases.extend((0..=8).map(|n| Some(address[..n].to_vec())));
    cases.extend([
        Some([address.as_slice(), &[99]].concat()),
        Some([address.as_slice(), address.as_slice()].concat()),
        Some(vec![128, 0, 0, 0, 128, 0, 0, 8]),
        Some(vec![128, 0, 0, 0, 127, 255, 255, 255]),
        Some(vec![128, 0, 0, 1, 128, 0, 0, 1]),
        Some(vec![127, 255, 255, 255, 128, 0, 0, 1]),
    ]);
    for (test, malformed) in cases.into_iter().enumerate() {
        for step in 0..3 {
            let table = &format!("addr{kind}{test:02}{step}");
            {
                let mut seed = db.get_transaction()?;
                let mut points = (1..=3)
                    .map(|id| (id, vec![T::from_f64(id as f64), T::from_f64(3.)]))
                    .collect::<Vec<_>>();
                seed.vectors_insert_net8(table, Some(&mut points), Some(&p))?;
                seed.commit()?;
            }
            let all = |t: &mut Transaction<'_>| -> Result<String> {
                t.vectors_get_all_net8(table, Some(&p), true)?
                    .map(|r| r.map(|(id, _)| id.to_string()))
                    .collect::<Result<Vec<_>>>()
                    .map(|v| v.join(","))
            };
            let mut tx = db.get_transaction()?;
            tx.insert(table, key.clone(), malformed.clone())?;
            let first = status(tx.vectors_remove_net8(table, Some(&[1, 2, 3]), Some(&p)))?;
            tx.insert(table, key.clone(), address.clone())?;
            let deleted = observed(
                tx.vectors_count_net8(table, Some(&p), true)
                    .map(|n| n.to_string()),
            )?;
            let visible = observed(all(&mut tx))?;
            let second = if step == 1 {
                status(tx.vectors_remove_net8(table, Some(&[3]), Some(&p)))?
            } else {
                "none"
            };
            let finish = if step == 2 {
                tx.rollback();
                "none"
            } else {
                status(tx.commit())?
            };
            drop(tx);
            let mut read = db.get_transaction()?;
            let ids = all(&mut read)?;
            let mut flags = Vec::new();
            for row in read.select_forward::<Vec<u8>, Vec<u8>>(table)? {
                let row = row?;
                if row.key[0] <= 3 {
                    flags.push(hex(row.value_bytes()?.unwrap()));
                }
            }
            println!(
                "marks-address {table} {first} {deleted} [{visible}] {second} {finish} {} [{ids}] [{}]",
                read.vectors_count_net8(table, Some(&p), true)?,
                flags.join(",")
            );
        }
    }
    Ok(())
}

fn removal_chain<T: Bits, U: Bits>(db: &DBreezeEngine, action: &str, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let other = Params::<U> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    fn remove<T: Bits>(
        tx: &mut Transaction<'_>,
        table: &str,
        p: &Params<T>,
        id: i64,
        fail: bool,
    ) -> Result<&'static str> {
        let bad = vec![4u8, 128, 0, 0, 0, 0, 0, 0, 45];
        if fail {
            tx.insert(table, bad.clone(), vec![128u8, 0, 0, 0, 128, 0, 0, 8])?;
        }
        let ids = [id, 45];
        let result =
            status(tx.vectors_remove_net8(table, Some(&ids[..1 + usize::from(fail)]), Some(p)))?;
        if fail {
            tx.remove_key(table, bad)?;
        }
        Ok(result)
    }
    for id in [1, 2] {
        for op in 0..7 {
            for undo in 0..3 {
                let table = &format!("chain{kind}{id}{op}{undo}");
                if action == "chain-read" {
                    let mut tx = db.get_transaction()?;
                    let ids = tx
                        .vectors_get_all_net8(table, Some(&p), true)?
                        .map(|r| r.map(|(id, _)| id.to_string()))
                        .collect::<Result<Vec<_>>>()?
                        .join(",");
                    println!(
                        "{action} {table} {} {} [{ids}] [{}]",
                        tx.vectors_count_net8(table, Some(&p), false)?,
                        tx.vectors_count_net8(table, Some(&p), true)?,
                        raw_rows(&tx, table)?
                    );
                    continue;
                }
                {
                    let mut seed = db.get_transaction()?;
                    let mut rows = (1..=4)
                        .map(|id| (id, vec![T::from_f64(id as f64), T::from_f64(3.)]))
                        .collect::<Vec<_>>();
                    seed.vectors_insert_net8(table, Some(&mut rows), Some(&p))?;
                    seed.commit()?;
                }
                let mut tx = db.get_transaction()?;
                let error = remove(&mut tx, table, &p, id, true)?;
                if undo == 1 {
                    tx.rollback();
                }
                let next = match op {
                    0 | 3 | 5 => id,
                    2 => 5,
                    _ => 3,
                };
                let follow = if op < 3 {
                    let mut values = [(next, vec![T::from_f64(5.), T::from_f64(12.)])];
                    status(tx.vectors_insert_net8(table, Some(&mut values), Some(&p)))?
                } else {
                    remove(&mut tx, table, &other, next, op >= 5)?
                };
                if undo == 2 {
                    tx.rollback();
                }
                let second = if op < 3 {
                    "-1".to_owned()
                } else {
                    observed(tx.vectors_count_net8(table, Some(&other), true))?
                };
                let live = observed(tx.vectors_count_net8(table, Some(&p), false))?;
                let deleted = observed(tx.vectors_count_net8(table, Some(&p), true))?;
                let finish = status(tx.commit())?;
                println!("{action} {table} {error} {follow} {live} {deleted} {second} {finish}");
            }
        }
    }
    Ok(())
}

fn interrupted_removal<T: Bits>(db: &DBreezeEngine, action: &str, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let prefixes: [&[i64]; 3] = [&[1], &[2], &[1, 3]];
    for warm in [false, true] {
        for (batch, first) in prefixes.into_iter().enumerate() {
            for step in 0..12 {
                let table = &format!("marks{kind}{}{batch}{step:02}", warm as u8);
                let search = |tx: &mut Transaction<'_>| -> Result<String> {
                    let hits = tx.vectors_search_similar_net8(
                        table,
                        &mut [T::from_f64(1.), T::from_f64(0.)],
                        10,
                        Some(&p),
                        true,
                    )?;
                    Ok(hits
                        .iter()
                        .map(|(id, _)| id.to_string())
                        .collect::<Vec<_>>()
                        .join(","))
                };
                let show = |tx: &mut Transaction<'_>, phase: &str, result: &str| -> Result<()> {
                    let all = observed(tx.vectors_get_all_net8(table, Some(&p), true).and_then(
                        |it| {
                            it.map(|r| r.map(|(id, _)| id.to_string()))
                                .collect::<Result<Vec<_>>>()
                                .map(|v| v.join(","))
                        },
                    ))?;
                    let some = observed(
                        tx.vectors_get_by_external_id_net8(table, &[4, 3, 2, 1, 2], Some(&p), true)
                            .and_then(|it| {
                                it.map(|r| r.map(|(id, _)| id.to_string()))
                                    .collect::<Result<Vec<_>>>()
                                    .map(|v| v.join(","))
                            }),
                    )?;
                    let raw = raw_rows(tx, table)?;
                    println!(
                        "{action} {table} {phase} [{result}] {} {} [{all}] [{some}] [{raw}]",
                        observed(tx.vectors_count_net8(table, Some(&p), false))?,
                        observed(tx.vectors_count_net8(table, Some(&p), true))?
                    );
                    Ok(())
                };
                if action == "marks-read" {
                    let mut tx = db.get_transaction()?;
                    let hits = search(&mut tx)?;
                    show(&mut tx, "fresh", &hits)?;
                    continue;
                }
                {
                    let mut seed = db.get_transaction()?;
                    let mut rows = (1..=4)
                        .map(|id| (id, vec![T::from_f64(id as f64), T::from_f64(3.)]))
                        .collect::<Vec<_>>();
                    seed.vectors_insert_net8(table, Some(&mut rows), Some(&p))?;
                    seed.commit()?;
                }
                let mut tx = db.get_transaction()?;
                let fail = |tx: &mut Transaction<'_>, ids: &[i64]| -> Result<&'static str> {
                    let key = vec![4u8, 128, 0, 0, 0, 0, 0, 0, 45];
                    tx.insert(table, key.clone(), vec![128u8, 0, 0, 0, 128, 0, 0, 8])?;
                    let result = status(tx.vectors_remove_net8(
                        table,
                        Some(&[ids, &[45, 4]].concat()),
                        Some(&p),
                    ))?;
                    tx.remove_key(table, key)?;
                    Ok(result)
                };
                if warm {
                    tx.vectors_remove_net8(table, None, Some(&p))?;
                }
                let error = fail(&mut tx, first)?;
                show(&mut tx, "first", error)?;
                let mut follow = String::from("ok");
                if matches!(step, 1 | 8 | 10) {
                    follow = fail(&mut tx, &[2, 3, 2])?.to_owned();
                }
                if matches!(step, 2 | 10) {
                    follow = status(tx.vectors_remove_net8(table, None, Some(&p)))?.to_owned();
                }
                if matches!(step, 3 | 7) {
                    follow =
                        status(tx.vectors_remove_net8(table, Some(&[4]), Some(&p)))?.to_owned();
                }
                if step == 4 {
                    follow = observed(search(&mut tx))?;
                }
                if matches!(step, 5..=9 | 11) {
                    tx.rollback();
                }
                if step == 6 {
                    tx.vectors_remove_net8(table, Some(&[4]), Some(&p))?;
                }
                if step == 9 {
                    follow = search(&mut tx)?;
                }
                show(&mut tx, "next", &follow)?;
                if step != 11 {
                    println!("marks-commit {table} {}", status(tx.commit())?);
                }
            }
        }
    }
    Ok(())
}

fn retry_insert<T: Bits>(db: &DBreezeEngine, action: &str, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let point = |values: &[f64]| Some(values.iter().copied().map(T::from_f64).collect::<Vec<_>>());
    let ids = (1..=9).collect::<Vec<i64>>();
    for seed in [0, 1, 3] {
        for good in 0..=2 {
            for nil in 0..=1 {
                if seed + good == 0 && nil == 0 {
                    continue;
                }
                for retry in 0..=2 {
                    for undo in 0..=1 {
                        let table = &format!("retry{kind}{seed}{good}{nil}{retry}{undo}");
                        if matches!(action, "retry-remove" | "retry-removed") {
                            if seed == 0 || nil != 0 || retry == 2 {
                                continue;
                            }
                            let mut tx = db.get_transaction()?;
                            if action == "retry-remove" {
                                let remove: &[i64] = if undo != 0 { &[6, 7, 6] } else { &[6] };
                                tx.vectors_remove_net8(table, Some(remove), Some(&p))?;
                                tx.commit()?;
                                println!(
                                    "{action} {table} {} {}",
                                    tx.vectors_count_net8(table, Some(&p), false)?,
                                    tx.vectors_count_net8(table, Some(&p), true)?
                                );
                            } else {
                                let raw = raw_rows(&tx, table)?;
                                let all =
                                    entries(tx.vectors_get_all_net8(table, Some(&p), true)?)?;
                                let some = entries(tx.vectors_get_by_external_id_net8(
                                    table,
                                    &[6, 7],
                                    Some(&p),
                                    true,
                                )?)?;
                                let both = entries(tx.vectors_get_by_external_id_net8(
                                    table,
                                    &[6, 7],
                                    Some(&p),
                                    false,
                                )?)?;
                                println!(
                                    "{action} {table} {} {} [{raw}] [{all}] [{some}] [{both}]",
                                    tx.vectors_count_net8(table, Some(&p), false)?,
                                    tx.vectors_count_net8(table, Some(&p), true)?
                                );
                            }
                            continue;
                        }
                        if action == "retry-read" {
                            let mut tx = db.get_transaction()?;
                            let (raw, all, hits) = interrupted_rows(
                                &mut tx,
                                table,
                                &p,
                                &mut [T::from_f64(1.), T::from_f64(0.)],
                            )?;
                            let by_id = entries(tx.vectors_get_by_external_id_net8(
                                table,
                                &ids,
                                Some(&p),
                                true,
                            )?)?;
                            println!(
                                "retry-read {table} {} [{raw}] [{all}] [{by_id}] [{hits}]",
                                tx.vectors_count_net8(table, Some(&p), false)?
                            );
                            continue;
                        }
                        if seed > 0 {
                            let mut first = db.get_transaction()?;
                            let mut initial = (1..=seed)
                                .map(|i| (i, point(&[i as f64, 3.])))
                                .collect::<Vec<_>>();
                            first.vectors_insert_nullable_net8(
                                table,
                                Some(&mut initial),
                                Some(&p),
                            )?;
                            first.commit()?;
                        }
                        let mut tx = db.get_transaction()?;
                        let mut rows = (4..4 + good)
                            .map(|i| (i, point(&[i as f64, 4.])))
                            .collect::<Vec<_>>();
                        rows.push((6, if nil != 0 { None } else { point(&[8.]) }));
                        let error = status(tx.vectors_insert_nullable_net8(
                            table,
                            Some(&mut rows),
                            Some(&p),
                        ))?;
                        let count = tx.vectors_count_net8(table, Some(&p), false)?;
                        if undo != 0 {
                            tx.rollback();
                        }
                        let mut again = vec![
                            (if retry == 2 { 6 } else { 7 }, point(&[5., 12.])),
                            (8, point(&[-4., 3.])),
                            (9, point(&[3., -4.])),
                        ];
                        if retry == 0 {
                            again.truncate(1);
                        }
                        let second = status(tx.vectors_insert_nullable_net8(
                            table,
                            Some(&mut again),
                            Some(&p),
                        ))?;
                        let live = tx.vectors_count_net8(table, Some(&p), false)?;
                        let finish = status(tx.commit())?;
                        println!(
                            "retry-write {table} {error} {count} {second} {live} {finish} [{}] [{}]",
                            entries(rows.into_iter().map(Ok))?,
                            entries(again.into_iter().map(Ok))?
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn failed_insert<T: Bits>(db: &DBreezeEngine, action: &str, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let point = |values: &[f64]| Some(values.iter().copied().map(T::from_f64).collect::<Vec<_>>());
    for seed in 0..=2 {
        for variant in 0..6 {
            for end in 0..=2 {
                let table = &format!("fail{kind}{seed}{variant}{end}");
                if action == "failed-write" {
                    if seed > 0 {
                        let mut first = db.get_transaction()?;
                        let mut rows = (1..=seed)
                            .map(|id| (id, point(&[id as f64, 3.])))
                            .collect::<Vec<_>>();
                        first.vectors_insert_nullable_net8(table, Some(&mut rows), Some(&p))?;
                        first.commit()?;
                    }
                    let mut tx = db.get_transaction()?;
                    let mut rows = vec![
                        (3, point(&[3., 4.])),
                        (4, point(&[8.])),
                        (5, point(&[4., 3.])),
                    ];
                    if variant % 3 == 1 {
                        rows[1].1 = None;
                    }
                    if variant % 3 == 2 {
                        rows[2].1 = None;
                    }
                    if variant >= 3 {
                        rows.remove(0);
                    }
                    let error =
                        status(tx.vectors_insert_nullable_net8(table, Some(&mut rows), Some(&p)))?;
                    let count = tx.vectors_count_net8(table, Some(&p), false)?;
                    if end != 0 {
                        tx.rollback();
                    }
                    let finish = if end != 1 { status(tx.commit())? } else { "ok" };
                    println!(
                        "failed-write {table} {error} {count} {finish} [{}]",
                        entries(rows.into_iter().map(Ok))?
                    );
                } else {
                    let mut tx = db.get_transaction()?;
                    let (raw, all, hits) = interrupted_rows(
                        &mut tx,
                        table,
                        &p,
                        &mut [T::from_f64(1.), T::from_f64(0.)],
                    )?;
                    println!(
                        "failed-read {table} {} [{}] [{all}] [{hits}]",
                        tx.vectors_count_net8(table, Some(&p), false)?,
                        raw
                    );
                }
            }
        }
    }
    Ok(())
}

mod vector_counts;
mod vector_drafts;
mod vector_inputs;
mod vector_sources;

fn persisted(action: &str, path: &str) -> Result<()> {
    if matches!(action, "bounds-write" | "bounds-add" | "bounds-read") {
        return bounds(&DBreezeEngine::open(path)?, "d", action);
    }
    if let Some(action) = action.strip_prefix("counts-") {
        return vector_counts::run(action, path);
    }
    if matches!(action, "chain-write" | "chain-read") {
        let db = DBreezeEngine::open(path)?;
        removal_chain::<f32, f64>(&db, action, "f")?;
        return removal_chain::<f64, f32>(&db, action, "d");
    }
    if action == "marks-empty" {
        for (mode, location) in [
            ("m", "memory".into()),
            ("d", format!("{path}/d")),
            ("r", format!("remote={path}/r")),
        ] {
            let db = scan_store::open(&location)?;
            empty_removals::<f32>(&db, mode, "f")?;
            empty_removals::<f64>(&db, mode, "d")?;
        }
        return Ok(());
    }
    if action == "marks-address" {
        let db = DBreezeEngine::open(path)?;
        removal_addresses::<f32>(&db, "f")?;
        return removal_addresses::<f64>(&db, "d");
    }
    if matches!(action, "marks-write" | "marks-read") {
        let db = DBreezeEngine::open(path)?;
        interrupted_removal::<f32>(&db, action, "f")?;
        return interrupted_removal::<f64>(&db, action, "d");
    }
    if matches!(
        action,
        "retry-write" | "retry-read" | "retry-remove" | "retry-removed"
    ) {
        let db = DBreezeEngine::open(path)?;
        retry_insert::<f32>(&db, action, "f")?;
        return retry_insert::<f64>(&db, action, "d");
    }
    if matches!(action, "batches-write" | "batches-read") {
        let db = DBreezeEngine::open(path)?;
        interrupted_batches::<f32>(&db, action, "f")?;
        return interrupted_batches::<f64>(&db, action, "d");
    }
    if action.starts_with("failed-") {
        let db = DBreezeEngine::open(path)?;
        failed_insert::<f32>(&db, action, "f")?;
        return failed_insert::<f64>(&db, action, "d");
    }
    if action.starts_with("width-") {
        let db = if action == "width-try" {
            DBreezeEngine::memory()?
        } else {
            DBreezeEngine::open(path)?
        };
        widths::<f32>(&db, action, "f")?;
        return widths::<f64>(&db, action, "d");
    }
    let db = DBreezeEngine::open(path)?;
    if action.starts_with("quant-") {
        return ieee_quant(&db, action);
    }
    if action == "edges" {
        ieee_edges::<f32>(&db, "f")?;
        return ieee_edges::<f64>(&db, "d");
    }
    if action.starts_with("special-") {
        for count in [1, 3, 7] {
            for pos in if count == 1 {
                vec![0]
            } else {
                vec![0, count / 2, count - 1]
            } {
                for mode in 0..5 {
                    stored_special::<f32>(&db, action, "f", count, pos, mode)?;
                    stored_special::<f64>(&db, action, "d", count, pos, mode)?;
                }
            }
        }
        return Ok(());
    }
    if let Some(step) = action.strip_prefix("payload-") {
        return payload(&db, "file", step.parse().unwrap());
    }
    let p = Params::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    for variant in 0..9 {
        let table = &format!("reuse{variant}");
        if action == "write" {
            if variant > 0 {
                let mut t = db.get_transaction()?;
                t.vectors_insert_net8(
                    table,
                    Some(&mut [(1, vec![1., 0.]), (2, vec![0., 1.])]),
                    Some(&p),
                )?;
                t.commit()?;
            }
            let mut t = db.get_transaction()?;
            if variant <= 1 {
                t.vectors_insert_net8(
                    table,
                    Some(&mut [(1, vec![-1., 0.]), (1, vec![0., -1.])]),
                    Some(&p),
                )?;
            } else if variant <= 4 {
                t.vectors_remove_net8(table, Some(&[if variant == 2 { 1 } else { 2 }]), Some(&p))?;
                if variant < 4 {
                    t.rollback();
                }
            } else {
                t.vectors_insert_net8(
                    table,
                    Some(&mut [(if variant < 7 { 3 } else { 2 }, vec![-1., 0.])]),
                    Some(&p),
                )?;
                if variant % 2 != 0 {
                    t.rollback();
                }
            }
            t.commit()?;
            continue;
        }
        let mut t = db.get_transaction()?;
        assert_eq!(action, "read");
        t.verify_vector_table(table)?;
        let count = t.vectors_count_net8(table, Some(&p), false)?;
        let deleted = t.vectors_count_net8(table, Some(&p), true)?;
        let ids = t
            .vectors_get_all_net8(table, Some(&p), true)?
            .map(|r| r.map(|(i, _)| i.to_string()))
            .collect::<Result<Vec<_>>>()?
            .join(",");
        let hits = match t.vectors_search_similar_net8(table, &mut [1., 0.], 10, Some(&p), true) {
            Ok(rows) => rows
                .into_iter()
                .map(|(i, _)| i.to_string())
                .collect::<Vec<_>>()
                .join(","),
            Err(e) if e.to_string() == "missing vector, check loader and quantization mode" => {
                "missing".into()
            }
            Err(e) => return Err(e),
        };
        println!("{variant} {count}/{deleted} [{ids}] [{hits}]");
    }
    Ok(())
}
// The CLR search can delegate a bucket to a non-owner. The Rust
// transaction uses the same draft for every bucket, including when
// the execution policy used independent workers to build the graph.
fn schedule(db: &DBreezeEngine, m: &str) -> Result<()> {
    let mut p = Params::<f32> {
        quantity_of_logical_processors_to_compute: 2,
        ..Default::default()
    };
    let table = "vectors";
    {
        let mut t = db.get_transaction()?;
        t.vectors_insert_net8(
            table,
            Some(&mut [
                (1, vec![1., 0.]),
                (2, vec![0., 1.]),
                (3, vec![1., 0.]),
                (4, vec![0., 1.]),
            ]),
            Some(&p),
        )?;
        t.commit()?;
    }
    p.get_item = Some(Rc::new(|id| {
        Ok(Some(if id % 2 == 1 {
            vec![1., 0.]
        } else {
            vec![0., 1.]
        }))
    }));
    for dirty in [false, true] {
        let mut t = db.get_transaction()?;
        t.read_visibility_scope_modifier_dirty_read = dirty;
        t.vectors_remove_net8(table, Some(&[2, 4]), Some(&p))?;
        let mut hits = t
            .vectors_search_similar_net8(table, &mut [0., 1.], 10, Some(&p), true)?
            .into_iter()
            .map(|x| x.0)
            .collect::<Vec<_>>();
        let mut ids = t
            .vectors_get_all_net8(table, Some(&p), true)?
            .map(|x| x.map(|v| v.0))
            .collect::<Result<Vec<_>>>()?;
        let mut direct = t
            .vectors_search_similar(table, &[0f32, 1.], 10, true)?
            .into_iter()
            .map(|x| x.0)
            .collect::<Vec<_>>();
        hits.sort_unstable();
        ids.sort_unstable();
        direct.sort_unstable();
        assert_eq!(hits, [1, 3]);
        assert_eq!(ids, hits);
        assert_eq!(direct, hits);
        t.rollback();
        drop(t);
        let mut check = db.get_transaction()?;
        let mut restored = check
            .vectors_search_similar_net8(table, &mut [0., 1.], 10, Some(&p), true)?
            .into_iter()
            .map(|x| x.0)
            .collect::<Vec<_>>();
        restored.sort_unstable();
        assert_eq!(restored, [1, 2, 3, 4]);
        println!("schedule {m} {dirty} {hits:?} {ids:?} {restored:?}");
    }
    Ok(())
}

fn lifetimes<T: Bits, U: Bits>(db: &DBreezeEngine, m: &str, kind: &str, size: i32) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: size,
        ..Default::default()
    };
    let other = Params::<U> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: size,
        ..Default::default()
    };
    for variant in 0..8 {
        let table = &format!("life{kind}{size}_{variant}");
        let add = |t: &mut Transaction<'_>, id| {
            t.vectors_insert_net8(
                table,
                Some(&mut [(id, vec![T::from_f64(3.), T::from_f64(4.)])]),
                Some(&p),
            )
        };
        let report = |t: &mut Transaction<'_>, step: &str| -> Result<()> {
            let n = t.vectors_count_net8(table, Some(&p), false)?;
            let d = t.vectors_count_net8(table, Some(&p), true)?;
            let b = t.vectors_count_net8(table, Some(&other), false)?;
            let e = t.vectors_count_net8(table, Some(&other), true)?;
            println!("life {m} {kind} {size} {variant} {step} {n}/{d} {b}/{e}");
            Ok(())
        };
        {
            let mut t = db.get_transaction()?;
            if variant % 2 == 0 {
                t.vectors_remove_net8(table, None, Some(&other))?;
            }
            add(&mut t, i64::MIN)?;
            add(&mut t, 0)?;
            add(&mut t, i64::MAX)?;
            t.vectors_remove_net8(table, Some(&[0, 0, 9]), Some(&p))?;
            t.commit()?;
            report(&mut t, "base")?;
            add(&mut t, -1)?;
            report(&mut t, "again")?;
            t.commit()?;
            report(&mut t, "saved")?;
        }
        {
            let mut t = db.get_transaction()?;
            report(&mut t, "new")?;
            match variant / 2 {
                0 => t.vectors_remove_net8(table, Some(&[-1, 0, i64::MAX, -1, 42]), Some(&p))?,
                1 => add(&mut t, 0)?,
                2 => add(&mut t, i64::MIN)?,
                _ => add(&mut t, 17)?,
            }
            report(&mut t, "edit")?;
            t.rollback();
            report(&mut t, "undo")?;
            t.rollback();
            report(&mut t, "twice")?;
        }
        report(&mut db.get_transaction()?, "fresh")?;
    }
    Ok(())
}
fn query_bits<T: Bits>(
    t: &mut Transaction<'_>,
    name: &str,
    q: &mut [T],
    k: i32,
    p: &Params<T>,
) -> Result<String> {
    match t.vectors_search_similar_net8(name, q, k, Some(p), true) {
        Ok(hits) => Ok(hits
            .iter()
            .map(|(id, d)| format!("{id}/{}", d.bits()))
            .collect::<Vec<_>>()
            .join(",")),
        Err(e) => match dbreeze::utils::FieldError::from_io(&e) {
            Some(kind) => Ok(kind.exception_name().to_owned()),
            None => Err(e),
        },
    }
}
fn array_inputs<T: Bits, U: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    fn outcome(result: Result<&'static str>) -> Result<String> {
        match result {
            Ok(msg) => Ok(msg.into()),
            Err(e) => match dbreeze::utils::FieldError::from_io(&e) {
                Some(field) => Ok(field.exception_name().to_owned()),
                None => Err(e),
            },
        }
    }
    let mut p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let point = |n: i32| vec![T::from_f64(3.), T::from_f64(n as f64)];
    for size in [1, 3] {
        p.bucket_size = size;
        for count in [1, 2, 5] {
            let name = &format!("empty{kind}-{size}-{count}");
            for step in 0..4 {
                let state;
                {
                    let mut tx = db.get_transaction()?;
                    let mut rows = match step {
                        0 => (1..=count).map(|id| (id, vec![])).collect::<Vec<_>>(),
                        1 => vec![(1, point(4))],
                        _ => vec![(1, vec![])],
                    };
                    state = outcome(
                        tx.vectors_insert_net8(name, Some(&mut rows), Some(&p))
                            .map(|_| "ok"),
                    )?;
                    if step == 2 {
                        tx.rollback()
                    } else {
                        tx.commit()?;
                    }
                }
                let mut t = db.get_transaction()?;
                let mut coords = Vec::new();
                for row in t.select_forward::<Vec<u8>, Vec<u8>>(name)? {
                    let r = row?;
                    if r.key[0] == 5 {
                        coords.push(hex(r.value_bytes()?.unwrap()));
                    }
                }
                let both = entries(t.vectors_get_all_net8(name, Some(&p), false)?)?;
                let ids = entries(t.vectors_get_by_external_id_net8(
                    name,
                    &[1, 2, 1, 9],
                    Some(&p),
                    true,
                )?)?;
                let n = t.vectors_count_net8(name, Some(&p), false)?;
                let d = t.vectors_count_net8(name, Some(&p), true)?;
                let mut query = |q: &mut [T], filter| -> Result<String> {
                    match t.vectors_search_similar_net8(name, q, 8, Some(&p), filter) {
                        Ok(hits) => Ok(hits
                            .into_iter()
                            .map(|(i, d)| format!("{i}/{}", d.bits()))
                            .collect::<Vec<_>>()
                            .join(",")),
                        Err(e) => outcome(Err(e)),
                    }
                };
                println!(
                    "empty-point {m} {kind} {size} {count} {step} {state} {n} {d} [{both}] [{ids}] [{}] [{}] [{}]",
                    query(&mut [], true)?,
                    query(&mut point(4), false)?,
                    coords.join(",")
                );
            }
        }
    }
    p.bucket_size = 16;
    for seeded in [false, true] {
        let table = &format!("arrays{kind}{}", seeded as u8);
        if seeded {
            let mut t = db.get_transaction()?;
            t.vectors_insert_net8(table, Some(&mut [(10, point(4))]), Some(&p))?;
            t.commit()?;
        }
        for missing in -1..=3 {
            let mut rows = (missing >= 0).then(|| {
                (0..3)
                    .map(|i| (i as i64, (i != missing).then(|| point(i + 4))))
                    .collect::<Vec<_>>()
            });
            let state = {
                let mut t = db.get_transaction()?;
                let result = outcome(
                    t.vectors_insert_nullable_net8(table, rows.as_deref_mut(), Some(&p))
                        .map(|_| "ok"),
                )?;
                t.rollback();
                result
            };
            let mut read = db.get_transaction()?;
            let arrays = if let Some(rows) = rows {
                entries(rows.into_iter().map(Ok))?
            } else {
                "null".to_owned()
            };
            let stored = entries(read.vectors_get_all_net8(table, Some(&p), true)?)?;
            println!(
                "null-point {m} {kind} {} {missing} {state} [{arrays}] [{stored}]",
                seeded as u8
            );
        }
        for draft in [false, true] {
            for invalid in [false, true] {
                for steps in 0..3 {
                    let mut t = db.get_transaction()?;
                    if draft {
                        t.vectors_insert_net8(table, Some(&mut [(20, point(5))]), Some(&p))?;
                    }
                    let calls = Rc::new(Cell::new(0));
                    let c = calls.clone();
                    let mut probe = Params::<T> {
                        quantity_of_logical_processors_to_compute: 1,
                        get_item: Some(Rc::new(move |_| {
                            c.set(c.get() + 1);
                            Ok(Some(point(6)))
                        })),
                        ..Default::default()
                    };
                    if invalid {
                        probe.turbo_quant = None;
                    }
                    let (first, second) = {
                        let mut it = t.vectors_search_similar_nullable_iter_net8(
                            table,
                            None,
                            3,
                            Some(&probe),
                            true,
                        );
                        let mut next = |i| {
                            if i >= steps {
                                return Ok("-".to_owned());
                            }
                            outcome(
                                it.next()
                                    .transpose()
                                    .map(|v| if v.is_some() { "hit" } else { "end" }),
                            )
                        };
                        (next(0)?, next(1)?)
                    };
                    let other = Params::<U> {
                        quantity_of_logical_processors_to_compute: 1,
                        ..Default::default()
                    };
                    let visible = t.vectors_count_net8(table, Some(&other), false)?;
                    let values = entries(t.vectors_get_all_net8(table, Some(&p), true)?)?;
                    println!(
                        "null-query {m} {kind} {} {} {} {steps} {first} {second} {visible} {} [{values}]",
                        seeded as u8,
                        draft as u8,
                        invalid as u8,
                        calls.get()
                    );
                    t.rollback();
                }
            }
        }
    }
    Ok(())
}

fn special_queries<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    let nan = f64::from_bits(0xfff8_0000_0000_0000);
    let inf = f64::INFINITY;
    let inputs: &[&[f64]] = &[
        &[nan, 3.],
        &[3., nan],
        &[inf, -3.],
        &[-3., -inf],
        &[inf, -inf],
        &[nan],
        &[inf],
        &[-0., 3., nan],
        &[3., -4., inf],
        &[-inf, 0., 1.],
        &[1., 2., 3., 4., 5., 6., 7., nan],
        &[1., 2., 3., 4., 5., 6., 7., -inf],
    ];
    for count in [0, 1, 2, 6] {
        let name = &format!("special{kind}{count}");
        let p = Params::<T> {
            quantity_of_logical_processors_to_compute: 1,
            bucket_size: 3,
            ..Default::default()
        };
        if count > 0 {
            let mut tx = db.get_transaction()?;
            let mut points = (1..=count)
                .map(|i| {
                    (
                        i,
                        vec![T::from_f64((i - 3) as f64), T::from_f64((4 - i) as f64)],
                    )
                })
                .collect::<Vec<_>>();
            tx.vectors_insert_net8(name, Some(&mut points), Some(&p))?;
            tx.commit()?;
        }
        for k in [1, 3, 7] {
            for (i, values) in inputs.iter().enumerate() {
                let mut tx = db.get_transaction()?;
                let mut q = values.iter().copied().map(T::from_f64).collect::<Vec<_>>();
                let result = query_bits(&mut tx, name, &mut q, k, &p)?;
                println!(
                    "query-special {m} {kind} {count} {k} {i} [{}] [{result}]",
                    show_point(&q)
                );
            }
        }
    }
    Ok(())
}
fn dimensions<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    let lengths = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65];
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let values = |n: usize, seed: usize| {
        (0..n)
            .map(|i| T::from_f64(((i * 7 + seed) % 13) as f64 - 6.))
            .collect::<Vec<_>>()
    };
    for stored in lengths {
        let name = &format!("dim{kind}{stored}");
        if stored != 0 {
            let mut t = db.get_transaction()?;
            t.vectors_insert_net8(
                name,
                Some(&mut [(1, values(stored, 2)), (2, values(stored, 8))]),
                Some(&p),
            )?;
            t.commit()?;
        }
        let limit = if std::mem::size_of::<T>() == 4 {
            f32::MAX as f64
        } else {
            f64::MAX
        };
        let scales = [
            0.,
            -0.,
            1e-40,
            1e-11,
            -1e-10,
            1.1e-10,
            1.,
            1e18,
            -limit / 2.,
            limit,
        ];
        let dimensions = lengths.into_iter().map(|n| ("dimensions", n, values(n, 3)));
        let extreme = scales
            .into_iter()
            .enumerate()
            .filter(|_| matches!(stored, 0 | 2 | 3))
            .map(|(i, x)| ("query-norm", i, vec![T::from_f64(x), T::from_f64(-0.)]));
        for (group, case, mut q) in dimensions.chain(extreme) {
            let mut t = db.get_transaction()?;
            let result = query_bits(&mut t, name, &mut q, 2, &p)?;
            println!(
                "{group} {m} {kind} {stored} {case} [{}] [{result}]",
                show_point(&q)
            );
        }
    }
    Ok(())
}
fn metadata<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    let table = &format!("meta{kind}");
    {
        let mut t = db.get_transaction()?;
        let p = Params::<T> {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        };
        let mut values = [
            (1, vec![T::from_f64(3.), T::from_f64(4.)]),
            (2, vec![T::from_f64(4.), T::from_f64(-3.)]),
        ];
        t.vectors_insert_net8(table, Some(&mut values), Some(&p))?;
        t.vectors_remove_net8(table, Some(&[1]), Some(&p))?;
        t.commit()?;
    }
    for size in [i32::MIN, -1, 0, 1, i32::MAX] {
        for (mode, width) in [
            (0, 0),
            (-1, 4),
            (1, 9),
            (2, 10),
            (3, 4),
            (1, i32::MAX),
            (2, 0),
            (1, 4),
            (0, -1),
        ] {
            for external in [false, true] {
                let mut t = db.get_transaction()?;
                let loaded = Rc::new(Cell::new(0));
                let mut p = Params::<T> {
                    quantity_of_logical_processors_to_compute: 1,
                    bucket_size: size,
                    turbo_quant: (width >= 0).then(|| {
                        Rc::new(Cell::new(Quant {
                            mode,
                            bit_width: width,
                            ..Default::default()
                        }))
                    }),
                    ..Default::default()
                };
                if external {
                    let calls = loaded.clone();
                    p.get_item = Some(Rc::new(move |_| {
                        calls.set(calls.get() + 1);
                        Ok(None)
                    }));
                }
                let totals = |t: &mut Transaction<'_>| -> Result<String> {
                    Ok(format!(
                        "{}/{}",
                        t.vectors_count_net8(table, Some(&p), false)?,
                        t.vectors_count_net8(table, Some(&p), true)?
                    ))
                };
                let show = |outcome: Result<String>| match outcome {
                    Ok(x) => x,
                    Err(e) => dbreeze::utils::FieldError::from_io(&e).map_or_else(
                        || format!("error({e})"),
                        |field| field.exception_name().to_owned(),
                    ),
                };
                let before = show(totals(&mut t));
                let removal = show(
                    t.vectors_remove_net8(table, Some(&[1, 2, 2, 3]), Some(&p))
                        .and_then(|_| totals(&mut t)),
                );
                t.rollback();
                println!(
                    "meta {m} {kind} {size} {mode} {width} {} {before} {removal} {} {}",
                    external as u8,
                    show(totals(&mut t)),
                    loaded.get()
                );
            }
        }
    }
    let empty = format!("{table}empty");
    for name in [table, &empty] {
        for size in [i32::MIN, -1, 0, 1, i32::MAX] {
            for bind in [false, true] {
                for ignore in [false, true] {
                    let mut p = Params::<T> {
                        quantity_of_logical_processors_to_compute: 1,
                        bucket_size: size,
                        ..Default::default()
                    };
                    let tag = format!("{m} {kind} {name} {size} {} {}", bind as u8, ignore as u8);
                    let mut t = db.get_transaction()?;
                    if bind {
                        t.vectors_count_net8(name, Some(&p), false)?;
                        p.bucket_size = Params::<T>::default().bucket_size;
                    }
                    let all = t
                        .vectors_get_all_net8(name, Some(&p), ignore)
                        .and_then(entries);
                    println!("read-all {tag} [{}]", all?);
                    let ids = t
                        .vectors_get_by_external_id_net8(name, &[2, 1, 3, 2], Some(&p), ignore)
                        .and_then(entries);
                    println!("read-ids {tag} [{}]", ids?);
                    let mut query = [3., 4.].map(T::from_f64);
                    let hits = t.vectors_search_similar_net8(name, &mut query, 2, Some(&p), ignore);
                    let hits = hits?
                        .iter()
                        .map(|(id, d)| format!("{id}/{}", d.bits()))
                        .collect::<Vec<_>>()
                        .join(",");
                    println!("read-query {tag} {} [{hits}]", show_point(&query));
                }
            }
        }
    }
    Ok(())
}
fn visibility<T: Bits, U: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let other = Params::<U> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    for seed in [false, true] {
        for action in [
            "new", "search", "get", "all", "remove", "gone", "null", "commit", "rollback",
            "partial", "again", "reset",
        ] {
            let table = &format!("visibility{kind}{}{action}", seed as u8);
            let add = |t: &mut Transaction<'_>, id| {
                t.vectors_insert_net8(
                    table,
                    Some(&mut [(id, vec![T::from_f64(3.), T::from_f64(4.)])]),
                    Some(&p),
                )
            };
            if seed {
                let mut t = db.get_transaction()?;
                add(&mut t, 1)?;
                add(&mut t, 2)?;
                t.commit()?;
            }
            let mut t = db.get_transaction()?;
            add(&mut t, if seed { 2 } else { 1 })?;
            add(&mut t, 3)?;
            match action {
                "search" | "partial" => {
                    let n = if action == "search" { 2 } else { 1 };
                    let mut q = [T::from_f64(1.), T::from_f64(0.)];
                    t.vectors_search_similar_iter_net8(table, &mut q, 2, Some(&p), true)
                        .take(n)
                        .collect::<Result<Vec<_>>>()?;
                }
                "get" => {
                    t.vectors_get_by_external_id_net8(table, &[3], Some(&p), true)?
                        .collect::<Result<Vec<_>>>()?;
                }
                "all" => {
                    t.vectors_get_all_net8(table, Some(&p), true)?
                        .collect::<Result<Vec<_>>>()?;
                }
                "remove" => t.vectors_remove_net8(table, Some(&[1]), Some(&p))?,
                "gone" => t.vectors_remove_net8(table, Some(&[42]), Some(&p))?,
                "null" => t.vectors_remove_net8(table, None, Some(&p))?,
                "commit" => t.commit()?,
                "rollback" => t.rollback(),
                "again" | "reset" => {
                    t.vectors_remove_net8(table, None, Some(&p))?;
                    add(&mut t, 4)?;
                    if action == "reset" {
                        t.rollback();
                    }
                }
                "new" => (),
                _ => unreachable!(),
            }
            println!(
                "visible {m} {kind} {} {action} {}/{} {}/{}",
                seed as u8,
                t.vectors_count_net8(table, Some(&p), false)?,
                t.vectors_count_net8(table, Some(&p), true)?,
                t.vectors_count_net8(table, Some(&other), false)?,
                t.vectors_count_net8(table, Some(&other), true)?
            );
        }
    }
    Ok(())
}
fn directory_counts<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    let table = &format!("directory{kind}");
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 1,
        ..Default::default()
    };
    {
        let mut t = db.get_transaction()?;
        for id in 1..=4 {
            t.vectors_insert_net8(
                table,
                Some(&mut [(id, vec![T::from_f64(3.), T::from_f64(4.)])]),
                Some(&p),
            )?;
        }
        t.vectors_remove_net8(table, Some(&[2, 4]), Some(&p))?;
        t.commit()?;
    }
    for deleted in [false, true] {
        for mask in 0..16 {
            let mut t = db.get_transaction()?;
            for i in 0..4 {
                if mask & (1 << i) != 0 {
                    assert!(t.remove_key(table, vec![3u8, 128, 0, 0, i])?);
                }
            }
            let count = match t.vectors_count_net8(table, Some(&p), deleted) {
                Ok(n) => n.to_string(),
                Err(e) if e.to_string() == "invalid HNSW bucket directory" => {
                    "ArgumentOutOfRangeException".to_owned()
                }
                Err(e) => return Err(e),
            };
            println!("directory {m} {kind} {mask} {} {count}", deleted as u8);
            t.rollback();
        }
    }
    Ok(())
}
fn removal_batches<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    use std::collections::BTreeMap;
    fn read(
        t: &Transaction<'_>,
        table: &str,
        append: bool,
        before: &mut BTreeMap<String, String>,
    ) -> Result<String> {
        let mut values = Vec::new();
        let mut moved = Vec::new();
        for row in t.select_forward::<Vec<u8>, Vec<u8>>(table)? {
            let r = row?;
            let k = hex(&r.key);
            let ptr = hex(&r.link_to_value().unwrap());
            values.push(hex(r.value_bytes()?.unwrap()));
            if append && *before.entry(k.clone()).or_insert_with(|| ptr.clone()) != ptr {
                moved.push(k);
            }
        }
        Ok(format!("{}/{}", values.join(","), moved.join(",")))
    }
    let batches: [&[i64]; 5] = [
        &[15, 12, 10, 14, 13, 11],
        &[11, 12, 11, 45, 13],
        &[25, 25],
        &[10, 10, 10, 14],
        &[11, 14, 45, 15],
    ];
    for layout in 0..4 {
        for (batch, ids) in batches.iter().enumerate() {
            for append in [false, true] {
                for commit in [false, true] {
                    let table = &format!(
                        "removebatch{kind}{layout}{batch}{}{}",
                        append as u8, commit as u8
                    );
                    let index = |id| vec![4u8, 128, 0, 0, 0, 0, 0, 0, id];
                    {
                        let mut t = db.get_transaction()?;
                        for b in 0..2u8 {
                            t.insert(table, vec![3u8, 128, 0, 0, b], vec![2 * b, 0, 6, 0])?;
                            for i in 0..3u8 {
                                let id = 10 + 3 * b + i;
                                let mut node = vec![0u8, 2, 0, 0, 0, 2 * i, 2 * id, 0];
                                match layout {
                                    0 => node.extend([0, 0]),
                                    1 => {}
                                    2 => node.push(1),
                                    _ => node.extend([0, 4, 0, 0, 1, if i == 0 { 2 } else { 0 }]),
                                }
                                t.insert(table, vec![2u8, 128, 0, 0, b, 128, 0, 0, i], node)?;
                                t.insert(table, index(id), vec![128u8, 0, 0, b, 128, 0, 0, i])?;
                            }
                        }
                        if batch == 4 {
                            t.insert(table, index(45), vec![128u8, 0, 0, 1, 128, 0, 0, 6])?;
                        }
                        t.commit()?;
                    }
                    let loads = Rc::new(Cell::new(0));
                    let calls = loads.clone();
                    let p = Params::<T> {
                        quantity_of_logical_processors_to_compute: 1,
                        bucket_size: 3,
                        get_item: Some(Rc::new(move |_| {
                            calls.set(calls.get() + 1);
                            Err(std::io::Error::other("unexpected vector lookup"))
                        })),
                        ..Default::default()
                    };
                    let mut before = BTreeMap::new();
                    let prefix = format!(
                        "remove-batch {m} {kind} {layout} {batch} {} {}",
                        append as u8, commit as u8
                    );
                    {
                        let mut t = db.get_transaction()?;
                        read(&t, table, append, &mut before)?;
                        if append {
                            t.technical_set_table_overwrite_is_not_allowed(table)?;
                        }
                        let mut current = ids.to_vec();
                        for stage in ["first", "again"] {
                            let outcome =
                                match t.vectors_remove_net8(table, Some(&current), Some(&p)) {
                                    Ok(()) => "ok",
                                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                                        "InvalidDataException"
                                    }
                                    Err(e) => return Err(e),
                                };
                            println!(
                                "{prefix} {stage} {outcome} {} {}",
                                loads.get(),
                                read(&t, table, append, &mut before)?
                            );
                            if batch == 4 {
                                break;
                            }
                            current.reverse();
                        }
                        if batch == 4 && commit {
                            let outcome = match t.commit() {
                                Ok(()) => "ok",
                                Err(e)
                                    if dbreeze::utils::FieldError::from_io(&e)
                                        == Some(dbreeze::utils::FieldError::InvalidOperation) =>
                                {
                                    "InvalidOperationException"
                                }
                                Err(e) => return Err(e),
                            };
                            println!(
                                "{prefix} commit {outcome} {} {}",
                                loads.get(),
                                read(&t, table, append, &mut before)?
                            );
                            t.rollback();
                        } else if commit {
                            t.commit()?;
                        } else {
                            t.rollback();
                        }
                    }
                    let mut t = db.get_transaction()?;
                    println!(
                        "{prefix} reopen {} {} {} {}",
                        t.vectors_count_net8(table, Some(&p), false)?,
                        t.vectors_count_net8(table, Some(&p), true)?,
                        loads.get(),
                        read(&t, table, append, &mut before)?
                    );
                }
            }
        }
    }
    Ok(())
}
fn entry_checks<T: Bits>(db: &DBreezeEngine, m: &str, kind: &str) -> Result<()> {
    use dbreeze::utils::FieldError;
    let key = |b, i| vec![2u8, 128, 0, 0, b, 128, 0, 0, i];
    let loads = Rc::new(Cell::new(0));
    let calls = loads.clone();
    let p = Params::<T> {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 2,
        get_item: Some(Rc::new(move |_| {
            calls.set(calls.get() + 1);
            Ok(None)
        })),
        ..Default::default()
    };
    let report = |outcome: Result<String>| match outcome {
        Err(err) => match FieldError::from_io(&err) {
            Some(field) => Ok(field.exception_name().to_owned()),
            None if err.kind() == std::io::ErrorKind::InvalidData => {
                Ok("InvalidDataException".to_owned())
            }
            None => Err(err),
        },
        result => result,
    };
    for slot in 0..2u8 {
        let table = &format!("entrycheck{kind}{slot}");
        {
            let mut t = db.get_transaction()?;
            for b in 0..3u8 {
                t.insert(table, vec![3u8, 128, 0, 0, b], vec![2 * b, 2 * slot, 4, 0])?;
                for i in 0..2u8 {
                    let id = 20 + b * 2 + i;
                    t.insert(
                        table,
                        key(b, i),
                        vec![0u8, 2, 0, 0, 0, 2 * i, 2 * id, 0, 0, 0],
                    )?;
                    t.insert(
                        table,
                        vec![4u8, 128, 0, 0, 0, 0, 0, 0, id],
                        key(b, i)[1..].to_vec(),
                    )?;
                }
            }
            t.commit()?;
        }
        for warm in [false, true] {
            for mask in 0..64 {
                let mut t = db.get_transaction()?;
                loads.set(0);
                if warm {
                    assert_eq!(t.vectors_count_net8(table, Some(&p), false)?, 6);
                }
                for i in 0..6u8 {
                    if mask & (1 << i) != 0 {
                        assert!(t.remove_key(table, key(i / 2, i % 2))?);
                    }
                }
                let count = |t: &mut Transaction<'_>| -> Result<String> {
                    Ok(format!(
                        "{}/{}",
                        t.vectors_count_net8(table, Some(&p), false)?,
                        t.vectors_count_net8(table, Some(&p), true)?
                    ))
                };
                let first = report(count(&mut t))?;
                let removed = report(
                    t.vectors_remove_net8(table, Some(&[20, 23, 24, 20]), Some(&p))
                        .map(|()| "ok".to_owned()),
                )?;
                let last = report(count(&mut t))?;
                let mut buckets = vec![];
                let mut nodes = vec![];
                for row in t.select_forward::<Vec<u8>, Vec<u8>>(table)? {
                    let r = row?;
                    let bytes = r.value_bytes()?.unwrap();
                    if r.key[0] == 3 {
                        buckets.push(bytes[3].to_string());
                    }
                    if r.key[0] == 2 {
                        nodes.push(format!("{}-{}", bytes[6] / 2, bytes[7]));
                    }
                }
                println!(
                    "entry-check {m} {kind} {slot} {} {mask} {first} {removed} {last} {} {} /{}",
                    warm as u8,
                    loads.get(),
                    buckets.join(","),
                    nodes.join(",")
                );
                t.rollback();
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let mode = std::env::args().nth(1);
    if let Some(action) = mode
        .as_deref()
        .filter(|a| !matches!(*a, "schedule" | "bounds"))
    {
        return persisted(action, &std::env::args().nth(2).unwrap());
    }
    if mode.is_none() {
        objects()?;
    }
    let folder = format!(
        ".artifacts/vector-members/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (m, path) in [
        ("m", "memory".into()),
        ("d", format!("{folder}/d")),
        ("r", format!("remote={folder}/r")),
    ] {
        let db = scan_store::open(&path)?;
        if mode.as_deref() == Some("schedule") {
            schedule(&db, m)?;
            continue;
        }
        if mode.as_deref() == Some("bounds") {
            bounds(&db, m, "bounds-write")?;
            continue;
        }
        lazy::<f32>(&db, m, "f")?;
        lazy::<f64>(&db, m, "d")?;
        bind(&db, m)?;
        quant(&db, m)?;
        bounds(&db, m, "bounds-write")?;
        flows(&db, m)?;
        entry(&db, m)?;
        metadata::<f32>(&db, m, "f")?;
        metadata::<f64>(&db, m, "d")?;
        visibility::<f32, f64>(&db, m, "f")?;
        visibility::<f64, f32>(&db, m, "d")?;
        directory_counts::<f32>(&db, m, "f")?;
        directory_counts::<f64>(&db, m, "d")?;
        removal_batches::<f32>(&db, m, "f")?;
        removal_batches::<f64>(&db, m, "d")?;
        entry_checks::<f32>(&db, m, "f")?;
        entry_checks::<f64>(&db, m, "d")?;
        dimensions::<f32>(&db, m, "f")?;
        dimensions::<f64>(&db, m, "d")?;
        special_queries::<f32>(&db, m, "f")?;
        special_queries::<f64>(&db, m, "d")?;
        array_inputs::<f32, f64>(&db, m, "f")?;
        array_inputs::<f64, f32>(&db, m, "d")?;
        for step in 0..2 {
            payload(&db, m, step)?;
        }
        for size in [1, 100000] {
            lifetimes::<f32, f64>(&db, m, "f", size)?;
            lifetimes::<f64, f32>(&db, m, "d", size)?;
        }
    }
    Ok(())
}
