//! DBreeze.Net8 1.144 ReadVisibilityTests, with an additional partial read
//! on the row whose full value extends beyond the end of the data block.
use dbreeze::{
    Configuration, DBreezeEngine, Pointer, Result, Row,
    remote::{Remote, RemoteTablesHandler},
    utils::FieldError,
};
use std::{path::PathBuf, sync::Arc};

fn engines(test: &str) -> Result<[DBreezeEngine; 3]> {
    let path = PathBuf::from(".artifacts/test").join(format!(
        "direct-{test}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    Ok([
        DBreezeEngine::memory()?,
        DBreezeEngine::open(path.join("disk"))?,
        DBreezeEngine::with_config(Configuration {
            folder: Some("tenant".into()),
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                path.join("server"),
            )?))),
            ..Default::default()
        })?,
    ])
}

#[test]
fn links_are_bounded_and_owned_and_keep_empty_keys() -> Result<()> {
    let rows = [
        (vec![], None),
        (vec![1], Some(vec![])),
        (vec![2; 105], Some(vec![3])),
        (vec![4; 4097], Some(vec![77; 8193])),
    ];
    for db in engines("links")? {
        for nested in [false, true] {
            let name = if nested { "links-child" } else { "links" };
            for writing in [true, false] {
                let mut tx = db.get_transaction()?;
                if writing {
                    if nested {
                        let mut child = tx.insert_table(name, 0, 0)?;
                        for (k, v) in &rows {
                            child.insert(k.clone(), v.clone())?;
                        }
                    } else {
                        for (k, v) in &rows {
                            tx.insert(name, k.clone(), v.clone())?;
                        }
                    }
                }
                for lazy in [true, false] {
                    tx.values_lazy_loading_is_on = lazy;
                    let child = nested.then(|| tx.select_table(name, 0, 0)).transpose()?;
                    let read = |input: Option<&[u8]>| match &child {
                        Some(c) => c.select_direct_net8::<Vec<u8>, Vec<u8>>(input),
                        None => tx.select_direct_net8::<Vec<u8>, Vec<u8>>(name, input),
                    };
                    assert!(read(None)?.is_none());
                    for input in [
                        &[][..],
                        &[0; 8],
                        &[1, 0, 0, 0, 0, 0, 0, 0, 64],
                        &(1u64 << 63).to_be_bytes(),
                    ] {
                        assert!(read(Some(input))?.is_none());
                    }
                    for byte in 0..64 {
                        assert!(read(Some(&[byte]))?.is_none());
                    }
                    for (k, v) in &rows {
                        let addr = match &child {
                            Some(c) => c.select_row::<_, Vec<u8>>(k.clone())?,
                            None => tx.select::<_, Vec<u8>>(name, k.clone())?,
                        }
                        .link_to_value()
                        .unwrap();
                        let start = addr.iter().position(|&b| b != 0).unwrap();
                        for mut input in [
                            addr.to_vec(),
                            addr[start..].to_vec(),
                            [&[0; 4][..], &addr].concat(),
                        ] {
                            let hit = read(Some(&input))?.unwrap();
                            input.fill(0);
                            assert_eq!(&*hit.link_to_value, &addr);
                            assert_eq!(hit.row.link_to_value(), Some(addr));
                            assert_eq!(&hit.row.key, k);
                            assert_eq!(hit.row.key_net8()?.as_ref(), Some(k));
                            assert_eq!(hit.row.is_value_loaded(), !(nested && lazy));
                            assert_eq!(hit.row.value_bytes()?, v.as_deref());
                        }
                    }
                }
                if writing {
                    tx.commit()?;
                }
            }
        }
    }
    Ok(())
}

type Bytes<'a> = Row<'a, Vec<u8>, Vec<u8>>;

fn check_short(result: Result<Bytes<'_>>, deferred: bool) -> Result<()> {
    let invalid = |e| assert_eq!(FieldError::from_io(&e), Some(FieldError::InvalidOperation));
    if deferred {
        let row = result?;
        assert_eq!(row.key_net8()?, Some(vec![0xcc, 0xdd]));
        assert_eq!(row.get_value_part(0, 1)?, Some(vec![0xee]));
        assert_eq!(row.get_value_part(0, 2)?, Some(vec![0xee]));
        for _ in 0..2 {
            invalid(row.value().unwrap_err());
            assert!(!row.is_value_loaded());
        }
    } else {
        invalid(
            result
                .err()
                .expect("a full read returned an incomplete value"),
        );
    }
    Ok(())
}

#[test]
fn incomplete_values_fail_at_full_read_for_both_header_sizes() -> Result<()> {
    for db in engines("short")? {
        for nested in [false, true] {
            for protocol in [0u8, 1] {
                let name = &format!("short-{nested}-{protocol}");
                {
                    let mut tx = db.get_transaction()?;
                    if nested {
                        tx.insert_table(name, 0, 0)?.insert(1, 2)?;
                    } else {
                        tx.insert(name, 1, 2)?;
                    }
                    tx.commit()?;
                }
                let mut ptr: Pointer = [0; 8];
                for writing in [true, false] {
                    let mut tx = db.get_transaction()?;
                    if writing {
                        let mut bytes = vec![0, protocol, 0, 2, 0, 0, 0, 2];
                        if protocol == 1 {
                            bytes.extend_from_slice(&2u32.to_be_bytes());
                        }
                        bytes.extend_from_slice(&[0xcc, 0xdd, 0xee]);
                        let address = if nested {
                            tx.insert_table(name, 0, 0)?
                                .insert_data_block(None, bytes)?
                        } else {
                            tx.insert_data_block(name, bytes)?
                        };
                        ptr = (u64::from_be_bytes(address[..8].try_into().unwrap()) + 1)
                            .to_be_bytes();
                    }
                    for lazy in [true, false] {
                        tx.values_lazy_loading_is_on = lazy;
                        if nested {
                            let mut child = tx.select_table(name, 0, 0)?;
                            child.values_lazy_loading_is_on = lazy;
                            check_short(child.select_direct(ptr), lazy)?;
                            check_short(
                                child
                                    .select_direct_net8(Some(&ptr))
                                    .map(|hit| hit.unwrap().row),
                                lazy,
                            )?;
                        } else {
                            check_short(tx.select_direct(name, ptr), false)?;
                            check_short(
                                tx.select_direct_net8(name, Some(&ptr))
                                    .map(|hit| hit.unwrap().row),
                                false,
                            )?;
                        }
                    }
                    if writing {
                        tx.commit()?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn deferred_rows_follow_addresses_and_cache_only_complete_values() -> Result<()> {
    for db in engines("deferred")? {
        for len in [8, 9, 12] {
            let name = &format!("addresses-{len}");
            let write = |count, byte: u8| -> Result<_> {
                let mut tx = db.get_transaction()?;
                let ptr = tx.insert(name, 1, vec![byte; count])?.pointer;
                tx.commit()?;
                Ok(ptr)
            };
            let old = write(12, 1)?;
            let reader = db.get_transaction()?;
            let read = || reader.select::<_, Vec<u8>>(name, 1);
            let cached = read()?;
            let deferred = read()?;
            assert_eq!(cached.value()?, Some(vec![1; 12]));
            assert_eq!(deferred.get_value_part(0, 1)?, Some(vec![1]));
            let new = std::thread::scope(|s| s.spawn(|| write(len, 2)).join().unwrap())?;
            assert_eq!(old == new, len != 9);
            let expected = if len == 9 { vec![1; 12] } else { vec![2; len] };
            assert_eq!(deferred.value_bytes()?, Some(expected.as_slice()));
            std::thread::scope(|s| s.spawn(|| write(len, 3)).join().unwrap())?;
            assert_eq!(read()?.value()?, Some(vec![3; len]));
            assert_eq!(cached.value()?, Some(vec![1; 12]));
            assert_eq!(deferred.value_bytes()?, Some(expected.as_slice()));
        }
    }
    Ok(())
}

#[test]
fn only_lazy_nested_direct_follows_an_in_place_commit() -> Result<()> {
    for db in engines("timing")? {
        for nested in [false, true] {
            for lazy in [false, true] {
                let name = &format!("timing-{nested}-{lazy}");
                let write = |v: i32| -> Result<()> {
                    let mut tx = db.get_transaction()?;
                    if nested {
                        tx.insert_table(name, 0, 0)?.insert(1, v)?;
                    } else {
                        tx.insert(name, 1, v)?;
                    }
                    tx.commit()
                };
                write(11)?;
                let mut tx = db.get_transaction()?;
                tx.values_lazy_loading_is_on = lazy;
                let child = nested.then(|| tx.select_table(name, 0, 0)).transpose()?;
                let point = || match &child {
                    Some(c) => c.select_row::<_, i32>(1),
                    None => tx.select::<_, i32>(name, 1),
                };
                let ptr = point()?.link_to_value().unwrap();
                let read = || {
                    match &child {
                        Some(c) => c.select_direct_net8::<i32, i32>(Some(&ptr)),
                        None => tx.select_direct_net8::<i32, i32>(name, Some(&ptr)),
                    }
                    .map(|hit| hit.unwrap().row)
                };
                let fixed = read()?.pin_snapshot();
                let partial = read()?;
                let cached = read()?;
                assert_eq!(cached.value()?, Some(11));
                assert_eq!(partial.get_value_part(3, 1)?, Some(vec![11]));
                std::thread::scope(|s| s.spawn(|| write(12)).join().unwrap())?;
                assert_eq!(point()?.link_to_value(), Some(ptr));
                assert_eq!(read()?.value()?, Some(12));
                assert_eq!(cached.value()?, Some(11));
                assert_eq!(fixed.value()?, Some(11));
                assert_eq!(partial.value()?, Some(if nested && lazy { 12 } else { 11 }));
            }
        }
    }
    Ok(())
}
