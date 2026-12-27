use dbreeze::{
    DBreezeEngine, Result, Transaction,
    data_types::{FromDbValue, Net8DataTypesConvertor as Types, RegistryField},
    storage::StorageBuffer,
    utils::{BytesProcessing, FieldError},
};
use std::time::{SystemTime, UNIX_EPOCH};
#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

const PRIOR: [Option<&[u8]>; 11] = [
    None,
    Some(&[]),
    Some(&[1]),
    Some(&[0, 255]),
    Some(&[128, 1, 37]),
    Some(&[128, 0, 0, 1]),
    Some(&[255; 4]),
    Some(&[0, 1, 2, 3, 4, 5, 6]),
    Some(&[128, 0, 0, 0, 0, 0, 0, 1]),
    Some(&[255; 8]),
    Some(&[1, 2, 3, 4, 5, 6, 7, 8, 9]),
];
const SEEDS: [u32; 10] = [
    0,
    1,
    2,
    32767,
    32768,
    65535,
    65536,
    2147483647,
    2147483648,
    u32::MAX,
];

fn read(tx: &Transaction<'_>, table: &str, address: Option<&[u8]>) -> Result<String> {
    let row = tx.select::<_, Vec<u8>>(table, address.unwrap_or(&[0]))?;
    if !row.exists() {
        return Ok("_".into());
    }
    Ok(row.value_bytes()?.map_or_else(
        || "-".into(),
        |v| format!("x{}", BytesProcessing::to_hex(v)),
    ))
}
fn take<T: RegistryField + FromDbValue<Output = T> + std::fmt::Display>(
    tx: &mut Transaction<'_>,
    table: &str,
    address: Option<&[u8]>,
    seed: u32,
    types: &Types,
) -> Result<String> {
    match tx.object_get_new_identity_net8::<T>(table, address, seed, types) {
        Ok(x) => Ok(x.to_string()),
        Err(e) => {
            if let Some(field) = FieldError::from_io(&e) {
                Ok(field.exception_name().into())
            } else {
                Err(e)
            }
        }
    }
}
fn check<T: RegistryField + FromDbValue<Output = T> + std::fmt::Display>(
    db: &DBreezeEngine,
    m: &str,
    kind: &str,
    types: &Types,
) -> Result<()> {
    let table = format!("ids-{kind}");
    let mut tx = db.get_transaction()?;
    for (i, seed) in SEEDS.into_iter().enumerate() {
        let bytes = [0, i as u8, 0, 255];
        let key: Option<&[u8]> = match i {
            0 => None,
            1 => Some(&[0]),
            2 => Some(&[]),
            _ => Some(&bytes),
        };
        let a = take::<T>(&mut tx, &table, key, seed, types)?;
        let b = take::<T>(&mut tx, &table, key, 0, types)?;
        let before = read(&tx, &table, key)?;
        tx.random_key_sorter().flush(Some(&table))?;
        let flush = read(&tx, &table, key)?;
        let c = take::<T>(&mut tx, &table, key, seed, types)?;
        tx.commit()?;
        let committed = read(&tx, &table, key)?;
        let d = take::<T>(&mut tx, &table, key, seed, types)?;
        tx.rollback();
        println!(
            "seed {m} {kind} {i} {a} {b} {before} {flush} {c} {committed} {d} {}",
            read(&tx, &table, key)?
        );
    }
    let address = [91u8, 0, 8];
    for (i, prior) in PRIOR.into_iter().enumerate() {
        for mode in 0..5 {
            if mode != 0 {
                tx.insert(&table, address, [128u8, 0, 0, 1, 2, 3, 4, 5])?;
            }
            match mode {
                0 => {
                    tx.insert(&table, address, prior)?;
                }
                1 => tx.insert_random_key_sorter(&table, address, prior)?,
                2 => {
                    tx.insert(&table, address, prior)?;
                    tx.remove_random_key_sorter(&table, address)?;
                }
                3 => {
                    tx.insert(&table, address, prior)?;
                    tx.insert_random_key_sorter(&table, address, None::<&[u8]>)?;
                }
                _ => {
                    let data = prior.map(StorageBuffer::new);
                    tx.insert_random_key_sorter_net8(Some(&table), address, data.as_ref())?;
                    if let (Some(b), Some(p)) = (data, prior)
                        && !p.is_empty()
                    {
                        b.overwrite(p.len() - 1, &[p[p.len() - 1] ^ 1])?;
                    }
                }
            }
            let key = Some(&address[..]);
            let a = take::<T>(&mut tx, &table, key, 0, types)?;
            let b = take::<T>(&mut tx, &table, key, u32::MAX, types)?;
            let before = read(&tx, &table, key)?;
            tx.random_key_sorter().flush(None)?;
            let after = read(&tx, &table, key)?;
            println!("source {m} {kind} {i} {mode} {a} {b} {before} {after}");
            tx.rollback();
        }
    }
    let mut key = [61, 62, 63];
    let first = take::<T>(&mut tx, &table, Some(&key), 5, types)?;
    key[1] += 1;
    let second = take::<T>(&mut tx, &table, Some(&key), 7, types)?;
    tx.commit()?;
    println!(
        "alias {m} {kind} {first} {second} {} {}",
        read(&tx, &table, Some(&[61, 62, 63]))?,
        read(&tx, &table, Some(&key))?
    );
    Ok(())
}
fn reject<T: RegistryField>(
    tx: &mut Transaction<'_>,
    seed: u32,
    types: &Types,
) -> Result<&'static str> {
    match tx.object_get_new_identity_net8::<T>("bad", None, seed, types) {
        Err(e)
            if e.to_string()
                .starts_with("DBreeze.Transaction.ObjectGetNewIdentity:") =>
        {
            Ok("Exception")
        }
        Err(e) => Err(e),
        Ok(_) => panic!("unexpected identity"),
    }
}
fn main() -> Result<()> {
    let folder = format!(
        ".artifacts/identity-cases/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut types = Types::default();
    types.initialize()?;
    for (m, path) in [
        ("m", "memory".into()),
        ("d", format!("{folder}/d")),
        ("r", format!("remote={folder}/r")),
    ] {
        let db = scan_store::open(&path)?;
        macro_rules! counter{
            ($($t:ty),*)=>{$(check::<$t>(&db,m,stringify!($t),&types)?;)*}
        }
        counter!(i16, u16, i32, u32, i64, u64);
        let mut tx = db.get_transaction()?;
        println!(
            "reject {m} {} {} {}",
            reject::<u8>(&mut tx, 1, &types)?,
            reject::<f32>(&mut tx, 2, &types)?,
            reject::<Option<i32>>(&mut tx, 3, &types)?
        );
        tx.commit()?;
        println!(
            "after {m} {} {}",
            if db.scheme().if_user_table_exists("bad")? {
                "True"
            } else {
                "False"
            },
            read(&tx, "bad", None)?
        );
    }
    Ok(())
}
