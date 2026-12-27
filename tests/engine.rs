use dbreeze::{data_types::*, *};
use std::sync::Arc;
#[test]
fn reference_bytes() -> Result<()> {
    for line in include_str!("codec-vectors.txt").lines() {
        let (label, hex) = line.split_once(' ').unwrap();
        let (kind, x) = label.split_once(':').unwrap();
        let b = match kind {
            "f64" => x.parse::<f64>().unwrap().encode()?,
            "f32" => x.parse::<f32>().unwrap().encode()?,
            "decimal" => {
                let d = Decimal {
                    coefficient: x.replace('.', "").parse().unwrap(),
                    scale: x.split_once('.').map_or(0, |(_, s)| s.len() as u8),
                };
                let b = d.encode()?;
                assert_eq!(Decimal::decode(&b)?, d);
                b
            }
            _ => panic!(),
        };
        assert_eq!(
            b.iter().map(|x| format!("{x:02X}")).collect::<String>(),
            hex,
            "{label}"
        );
    }
    assert_eq!(i32::MIN.encode()?, [0; 4]);
    assert_eq!(Some(-1_i32).encode()?, [1, 127, 255, 255, 255]);
    assert_eq!(None::<bool>.encode()?, [2]);
    assert_eq!(to_index(2, &[&0i32, &1u8])?, [2, 128, 0, 0, 0, 1]);
    assert_eq!(
        DbUnicode::decode(&DbUnicode("🌿".into()).encode()?)?.0,
        "🌿"
    );
    assert!(f64::NAN.encode().is_err());
    Ok(())
}
#[test]
fn lifetime_and_ranges() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut t = engine.get_transaction()?;
    assert!(engine.get_transaction().is_err());
    for i in -10..=10 {
        t.insert("t", i, i)?;
    }
    t.commit()?;
    t.remove_key("t", 0)?;
    t.rollback();
    let scan = Scan::default()
        .backward()
        .start(3, true)?
        .stop(-1, false)?
        .skip(1);
    assert_eq!(
        t.scan::<i32, i32>("t", scan)?
            .map(|r| r.unwrap().key)
            .collect::<Vec<_>>(),
        [2, 1, 0]
    );
    let ptr = t.insert("t", 5, "hello")?.pointer;
    assert_eq!(
        t.select_direct::<i32, String>("t", ptr)?.value()?.unwrap(),
        "hello"
    );
    t.insert_part("t", 5, "!", 5)?;
    assert_eq!(t.select::<_, String>("t", 5)?.value()?.unwrap(), "hello!");
    assert!(t.insert("unreserved", 2, 3).is_err());
    assert!(t.is_terminated());
    assert!(t.commit().is_err());
    drop(t);
    let t = engine.get_transaction()?;
    assert_eq!(t.select::<_, i32>("t", 5)?.value()?, Some(5));
    Ok(())
}
#[test]
fn reservations_prevent_lost_updates() -> Result<()> {
    let e = Arc::new(DBreezeEngine::memory()?);
    let mut workers = vec![];
    for _ in 0..4 {
        let e = e.clone();
        workers.push(std::thread::spawn(move || -> Result<()> {
            for _ in 0..100 {
                let mut t = e.get_transaction()?;
                t.synchronize_tables(&["c"])?;
                let n = t.select::<_, i32>("c", 1)?.value()?.unwrap_or(0);
                t.insert("c", 1, n + 1)?;
                t.commit()?;
            }
            Ok(())
        }));
    }
    for w in workers {
        w.join().unwrap()?;
    }
    assert_eq!(
        e.get_transaction()?.select::<_, i32>("c", 1)?.value()?,
        Some(400)
    );
    Ok(())
}
fn dir() -> Result<std::path::PathBuf> {
    let p = std::path::PathBuf::from(".artifacts/test").join(format!(
        "{}-{:?}-{}",
        std::process::id(),
        std::thread::current().id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&p)?;
    Ok(p)
}
#[test]
fn reopen() -> Result<()> {
    let path = dir()?;
    {
        let e = DBreezeEngine::open(&path)?;
        assert!(DBreezeEngine::open(&path).is_err());
        e.resources().insert("test", 100)?;
        let mut t = e.get_transaction()?;
        t.synchronize_tables(&["a", "b&<"])?;
        for i in 0..10000 {
            t.insert("a", i, i * 3)?;
        }
        for k in ["x", "xy", "xya", "xyb", "xz", "xyz"] {
            t.insert("a", k, k)?;
        }
        let mut n = t.insert_table("b&<", "user", 2)?;
        n.insert(1, 2)?;
        n.insert(3, 4)?;
        t.commit()?;
    }
    let e = DBreezeEngine::open(&path)?;
    assert_eq!(e.resources().select::<i32>("test")?, Some(100));
    assert_eq!(
        e.scheme().get_user_table_names_starting_with("")?,
        ["a", "b&<"]
    );
    e.scheme().rename_table("a", "c")?;
    {
        let t = e.get_transaction()?;
        assert_eq!(t.count("c")?, 10006);
        assert_eq!(t.select_table("b&<", "user", 2)?.select::<i32>(3)?, Some(4));
        assert_eq!(
            t.scan::<String, String>("c", Scan::default().prefix("xy")?)?
                .count(),
            4
        );
        for i in 0..10000 {
            assert_eq!(t.select::<_, i32>("c", i)?.value()?, Some(i * 3));
        }
    }
    e.scheme().delete_table("c")?;
    assert!(!e.scheme().if_user_table_exists("c")?);
    Ok(())
}
#[test]
fn truncated_file() -> Result<()> {
    let path = dir()?;
    std::fs::write(path.join("_DBreezeSchema"), [0; 10])?;
    assert!(DBreezeEngine::open(path).is_err());
    Ok(())
}
#[test]
fn disk_readers_during_commit() -> Result<()> {
    let path = dir()?;
    {
        let engine = DBreezeEngine::open(&path)?;
        let mut t = engine.get_transaction()?;
        t.insert("data", 1, vec![42u8; 65536])?;
        t.commit()?;
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|s| -> Result<()> {
            let r = s.spawn(|| -> Result<()> {
                let reader = engine.get_transaction()?;
                let old = reader.select::<_, Vec<u8>>("data", 1)?;
                barrier.wait();
                for _ in 0..150 {
                    assert_eq!(old.value()?.unwrap(), vec![42u8; 65536]);
                }
                Ok(())
            });
            barrier.wait();
            for i in 2..12 {
                t.insert("data", i, vec![i as u8; 65536])?;
                t.commit()?;
            }
            r.join().unwrap()
        })?;
    }
    let e = DBreezeEngine::open(&path)?;
    let t = e.get_transaction()?;
    for i in 2..12 {
        assert_eq!(
            t.select::<_, Vec<u8>>("data", i)?.value()?.unwrap(),
            vec![i as u8; 65536]
        );
    }
    Ok(())
}
#[test]
fn turbo_quant_boundaries() -> Result<()> {
    use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
    for mode in [TurboQuantMode::Mse, TurboQuantMode::InnerProduct] {
        let p = TurboQuantParams {
            mode,
            bit_width: 3,
            random_seed: i32::MAX,
        };
        let data = p.encode(&[1., 2., 3., 4., 5., 6., 7., 8., 9.])?;
        assert_eq!(p.decode(&data)?.len(), 9);
        for i in 0..data.len() {
            assert!(p.decode(&data[..i]).is_err());
        }
        for width in [0, 9, 255] {
            let mut bad = data.clone();
            bad[2] = width;
            assert!(p.decode(&bad).is_err());
        }
        assert!(p.encode(&[]).is_err());
        assert!(p.encode(&[f32::NAN]).is_err());
        assert!(p.encode(&[0.; 4097]).is_err());
    }
    Ok(())
}
