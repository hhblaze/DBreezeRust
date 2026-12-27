use dbreeze::{DBreezeEngine, Result, Scan, Transaction};
use std::collections::BTreeMap;

const MAIN: &str = "liana-main";
const RECREATE: &str = "liana-recreate";
const ROLLBACK: &str = "liana-rollback";
const FROM: &str = "liana-rename-source";
const TO: &str = "liana-rename-target";
const A: [u8; 2] = [240, 1];
const B: [u8; 2] = [240, 2];
const NEW: [u8; 3] = [0x41, 0xfe, 0xed];
type Model = BTreeMap<Vec<u8>, Option<Vec<u8>>>;
fn generated(i: u16) -> Vec<u8> {
    let [h, l] = i.to_be_bytes();
    vec![64, h, l, l.wrapping_mul(17), !l]
}
fn value(k: &[u8]) -> Vec<u8> {
    let mut v = vec![k.len() as u8, 0xa5, 0x5a];
    v.extend(k.iter().rev().map(|b| b ^ 60));
    v
}
fn updated(i: u16) -> Vec<u8> {
    vec![0xcc, 0, i as u8, (i * 31) as u8]
}
fn model(extended: bool) -> Model {
    let mut keys = vec![
        vec![],
        vec![0],
        vec![0, 0],
        vec![0, 255],
        vec![1],
        vec![1, 0],
        vec![1, 0, 0],
        vec![1, 0, 255],
        vec![1, 1],
        vec![2],
        vec![127],
        vec![128],
        vec![254, 255],
        vec![255],
        vec![255, 0],
        vec![42; 4096],
        A.to_vec(),
        B.to_vec(),
    ];
    for tail in [&[][..], &[0], &[0, 0], &[0, 255], &[1], &[1, 0], &[255]] {
        let mut k = vec![0x62; 512];
        k.extend_from_slice(tail);
        keys.push(k);
    }
    keys.extend((0..if extended { 320 } else { 256 }).map(generated));
    let mut rows: Model = keys
        .into_iter()
        .map(|k| {
            let v = Some(value(&k));
            (k, v)
        })
        .collect();
    rows.insert(vec![238, 0], None);
    rows.insert(vec![238, 1], Some(vec![]));
    if extended {
        for i in 0..32 {
            rows.insert(generated(i), Some(updated(i)));
        }
        for i in 32..64 {
            rows.remove(&generated(i));
        }
        let renamed = rows.remove(&generated(100)).unwrap();
        rows.insert(NEW.to_vec(), renamed);
    }
    rows
}
fn create(db: &DBreezeEngine) -> Result<()> {
    let mut t = db.get_transaction()?;
    t.synchronize_tables(&[MAIN, RECREATE, ROLLBACK, FROM])?;
    for (k, v) in model(false) {
        if let Some(v) = v {
            t.insert(MAIN, k, v)?;
        } else {
            t.insert_null(MAIN, k)?;
        }
    }
    t.insert(RECREATE, [1], [11])?;
    t.insert(RECREATE, [2], [22])?;
    t.insert(ROLLBACK, 1, 100)?;
    t.insert(FROM, 1, 200)?;
    {
        let mut a = t.insert_table(MAIN, A, 0)?;
        a.insert([1], [11])?;
        a.insert([2], None::<i32>)?;
        a.insert([3], [])?;
        a.insert([4], [44])?;
        a.get_table([4], 7)?.insert([5], [55])?;
    }
    t.insert_table(MAIN, B, 3)?.insert([9], [99])?;
    t.commit()
}
fn extend(db: &DBreezeEngine, mixed: bool) -> Result<()> {
    {
        let mut t = db.get_transaction()?;
        for i in 0..32 {
            t.insert(MAIN, generated(i), updated(i))?;
        }
        for i in 32..64 {
            assert!(t.remove_key(MAIN, generated(i))?);
        }
        for i in 256..320 {
            let k = generated(i);
            t.insert(MAIN, &k, value(&k))?;
        }
        if !mixed {
            t.commit()?;
        }
        assert!(t.change_key(MAIN, generated(100), NEW.to_vec())?.is_some());
        {
            let mut a = t.insert_table(MAIN, A, 0)?;
            assert!(a.remove_key([1])?);
            assert!(a.change_key([2], [0x12])?.is_some());
            a.insert([6], [66])?;
            a.get_table([4], 7)?.insert([7], [77])?;
        }
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        t.remove_all_keys(RECREATE)?;
        t.insert(RECREATE, [3], [33])?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        t.synchronize_tables(&[MAIN, ROLLBACK])?;
        t.insert(MAIN, [0xde, 0xad], [1])?;
        t.insert(ROLLBACK, 2, 999)?;
        t.remove_key(MAIN, [])?;
        t.rollback();
    }
    db.scheme().rename_table(FROM, TO)
}
fn verify_scan(t: &Transaction<'_>, model: &Model, scan: Scan, keys: Vec<&Vec<u8>>) -> Result<()> {
    let mut rows = t.scan::<Vec<u8>, Vec<u8>>(MAIN, scan)?;
    for key in keys {
        let row = rows.next().expect("missing row")?;
        assert_eq!(row.key, *key);
        if key != &A && key != &B {
            assert_eq!(row.value()?, model[key]);
        }
    }
    assert!(rows.next().is_none());
    Ok(())
}
fn check(db: &DBreezeEngine, extended: bool) -> Result<()> {
    let model = model(extended);
    for lazy in [true, false] {
        let mut t = db.get_transaction()?;
        t.values_lazy_loading_is_on = lazy;
        assert_eq!(t.verify_table(MAIN)?, model.len() as u64);
        for backwards in [false, true] {
            let mut keys = model.keys().collect::<Vec<_>>();
            let mut scan = Scan::default();
            if backwards {
                keys.reverse();
                scan = scan.backward();
            }
            verify_scan(&t, &model, scan.clone(), keys.clone())?;
            if backwards {
                verify_scan(&t, &model, scan.clone().start([], false)?.skip(0), vec![])?;
            } else {
                verify_scan(&t, &model, scan.clone().start([], true)?, keys.clone())?;
            }
            for skip in [1, 32, model.len(), model.len() + 1] {
                verify_scan(
                    &t,
                    &model,
                    scan.clone().skip(skip),
                    keys.iter().copied().skip(skip).collect(),
                )?;
            }
            for prefix in [
                vec![64],
                vec![0x62; 512],
                vec![0x62; 511],
                vec![42; 4096],
                vec![255],
            ] {
                verify_scan(
                    &t,
                    &model,
                    scan.clone().prefix(&prefix)?,
                    keys.iter()
                        .copied()
                        .filter(|k| k.starts_with(&prefix))
                        .collect(),
                )?;
            }
            verify_scan(
                &t,
                &model,
                scan.closest_prefix([0x40, 0x80, 0x80, 0xff])?,
                keys.into_iter().filter(|k| k.starts_with(&[64])).collect(),
            )?;
        }
        let a = t.select_table(MAIN, A, 0)?;
        assert_eq!(a.count(), 4);
        let null = a.select_row::<_, Vec<u8>>([if extended { 0x12 } else { 2 }])?;
        assert!(null.exists() && null.value()?.is_none());
        assert_eq!(a.select::<Vec<u8>>([3])?, Some(vec![]));
        assert_eq!(
            a.select::<u8>([if extended { 6 } else { 1 }])?,
            Some(if extended { 66 } else { 11 })
        );
        let deep = a.get_table([4], 7)?;
        assert_eq!(deep.count(), 1 + usize::from(extended));
        assert_eq!(deep.select::<u8>([5])?, Some(55));
        assert_eq!(deep.select::<u8>([7])?, extended.then_some(77));
        assert_eq!(t.select_table(MAIN, B, 3)?.select::<u8>([9])?, Some(99));
        let recreated = t
            .select_forward::<u8, u8>(RECREATE)?
            .map(|r| {
                let r = r?;
                Ok((r.key, r.value()?.unwrap()))
            })
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(
            recreated,
            if extended {
                vec![(3, 33)]
            } else {
                vec![(1, 11), (2, 22)]
            }
        );
        assert_eq!(t.count(ROLLBACK)?, 1);
        assert_eq!(t.select::<i32, i32>(ROLLBACK, 1)?.value()?, Some(100));
        assert_eq!(
            t.select::<i32, i32>(if extended { TO } else { FROM }, 1)?
                .value()?,
            Some(200)
        );
        assert!(
            !t.select::<i32, i32>(if extended { FROM } else { TO }, 1)?
                .exists()
        );
    }
    Ok(())
}
pub fn run(db: &DBreezeEngine, action: &str) -> Result<()> {
    match action {
        "create" => {
            create(db)?;
            check(db, false)
        }
        "verify-base" => check(db, false),
        "extend" | "extend-mixed" => {
            check(db, false)?;
            extend(db, action == "extend-mixed")?;
            check(db, true)
        }
        "verify-extended" => check(db, true),
        _ => panic!("invalid LianaTrie action"),
    }
}
