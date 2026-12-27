use dbreeze::{BlockAddress, DBreezeEngine, Result, Row, Transaction, objects::ObjectIndex};
use std::sync::mpsc;
use std::time::Duration;

const TABLE: &str = "row";

fn value(data: Option<Vec<u8>>) -> String {
    let data = data.expect("missing data");
    assert!(data.iter().all(|&b| b == data[0]));
    format!("{}/{}", data[0], data.len())
}

fn set(tx: &mut Transaction<'_>, v: u8, seed: bool) -> Result<()> {
    tx.insert(TABLE, 1, [v; 32])?;
    if !seed {
        assert!(tx.remove_key(TABLE, 2)?);
    }
    tx.insert(TABLE, 2, [v; 32])?;
    for k in 3..=5 {
        let old: Option<BlockAddress> = if seed {
            None
        } else {
            tx.select::<_, Vec<u8>>(TABLE, k)?
                .value()?
                .map(|x| x.try_into().unwrap())
        };
        let data = vec![v; if seed || k == 3 { 32 } else { 4096 }];
        let next = if k == 4 {
            tx.insert_data_block_with_fixed_address(TABLE, old, data)?
        } else if let Some(address) = old {
            tx.update_data_block(TABLE, address, data)?
        } else {
            tx.insert_data_block(TABLE, data)?
        };
        if let Some(address) = old {
            assert_eq!(address[..8] == next[..8], k != 5);
        }
        tx.insert(TABLE, k, next)?;
    }
    {
        let mut child = tx.insert_table(TABLE, 6, 0)?;
        child.insert(1, i32::from(v))?;
        let addr = if seed {
            None
        } else {
            child.select::<BlockAddress>(2)?
        };
        let new = child.insert_data_block(addr, [v; 32])?;
        child.insert(2, new)?;
    }
    tx.object_insert(
        TABLE,
        vec![v; if seed { 32 } else { 4096 }],
        ObjectIndex::new(1, 8u8)?,
        &[],
    )?;
    Ok(())
}

fn verify(tx: &Transaction<'_>) -> Result<()> {
    for k in 1..=5 {
        let row = tx.select::<_, Vec<u8>>(TABLE, k)?;
        let data = match k {
            1 | 2 => row.value()?,
            4 => row.get_data_block_with_fixed_address::<Vec<u8>>(0)?,
            _ => row.get_data_block(0)?,
        };
        assert_eq!(value(data), if k < 4 { "2/32" } else { "2/4096" });
    }
    assert_eq!(tx.select_table(TABLE, 6, 0)?.select::<i32>(1)?, Some(2));
    let child = tx.select_table(TABLE, 6, 0)?.select_row::<_, Vec<u8>>(2)?;
    assert_eq!(block(&child, false), "2/32");
    let row = tx.select::<_, Vec<u8>>(TABLE, [1u8, 8])?;
    assert_eq!(
        value(Some(row.object_get::<Vec<u8>>()?.unwrap().entity)),
        "2/4096"
    );
    Ok(())
}

fn block(row: &Row<'_, i32, Vec<u8>>, fixed: bool) -> String {
    let result = if fixed {
        row.get_data_block_with_fixed_address::<Vec<u8>>(0)
    } else {
        row.get_data_block(0)
    };
    match result {
        Ok(bytes) => value(bytes),
        Err(e) => format!("error/{e}"),
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let db = DBreezeEngine::open(&args[1])?;
    let mut tx = db.get_transaction()?;
    match args[2].as_str() {
        "seed" => {
            set(&mut tx, 1, true)?;
            return tx.commit();
        }
        "verify" => return verify(&tx),
        "write" => (),
        _ => panic!("unknown mode"),
    }
    tx.values_lazy_loading_is_on = true;
    let select = |k| tx.select::<i32, Vec<u8>>(TABLE, k);
    let lazy = (1..=6).map(select).collect::<Result<Vec<_>>>()?;
    let loaded = (1..=5).map(select).collect::<Result<Vec<_>>>()?;
    for row in &loaded {
        row.value()?;
    }
    let scoped = tx.select_with_read_visibility_scope::<_, Vec<u8>>(TABLE, 1)?;
    let nested = lazy[5].get_table(0)?;
    let child_row = nested.select_row::<_, Vec<u8>>(2)?;
    let entity = tx.select::<_, Vec<u8>>(TABLE, [1u8, 8])?;
    let loaded_entity = tx.select::<_, Vec<u8>>(TABLE, [1u8, 8])?;
    loaded_entity.value()?;
    let pinned_entity = tx.select::<_, Vec<u8>>(TABLE, [1u8, 8])?.pin_snapshot();
    let snapshots = (1..=6)
        .map(|k| tx.select_snapshot::<i32, Vec<u8>>(TABLE, k))
        .collect::<Result<Vec<_>>>()?;
    let late = select(1)?;
    let observe = |stage: &str| -> Result<()> {
        let show = |k: &str, data: String| println!("ROW {stage} {k} {data}");
        show("part", value(lazy[0].get_value_part(0, 8)?));
        show(
            "nested",
            lazy[5].get_table(0)?.select::<i32>(1)?.unwrap().to_string(),
        );
        show("opened", nested.select::<i32>(1)?.unwrap().to_string());
        show("nested-block", block(&child_row, false));
        show(
            "object",
            value(Some(entity.object_get::<Vec<u8>>()?.unwrap().entity)),
        );
        let data = loaded_entity
            .object_get_net8::<Vec<u8>>()?
            .unwrap()
            .item
            .entity;
        assert_eq!(
            loaded_entity
                .object_get_nullable::<Vec<u8>>()?
                .unwrap()
                .entity
                .as_ref(),
            Some(&data)
        );
        assert_eq!(
            loaded_entity
                .object_get_converted_net8::<Vec<u8>>()?
                .unwrap()
                .item
                .entity
                .as_ref(),
            Some(&data)
        );
        show("loaded-object", value(Some(data)));
        assert_eq!(
            value(Some(pinned_entity.object_get::<Vec<u8>>()?.unwrap().entity)),
            "1/32"
        );
        for (kind, rows) in [("lazy", &lazy), ("loaded", &loaded)] {
            show(&format!("{kind}-inplace"), block(&rows[2], false));
            show(&format!("{kind}-fixed"), block(&rows[3], true));
            show(&format!("{kind}-moved"), block(&rows[4], false));
        }
        Ok(())
    };
    for commit in [false, true] {
        std::thread::scope(|s| -> Result<()> {
            let (send, ready) = mpsc::channel();
            let (resume, next) = mpsc::channel();
            let engine = &db;
            let writer = s.spawn(move || -> Result<()> {
                let mut writer = engine.get_transaction()?;
                set(&mut writer, if commit { 2 } else { 3 }, false)?;
                send.send(()).unwrap();
                next.recv_timeout(Duration::from_secs(30)).unwrap();
                if commit {
                    writer.commit()?;
                } else {
                    writer.rollback();
                }
                Ok(())
            });
            ready.recv_timeout(Duration::from_secs(30)).unwrap();
            let result = observe(if commit {
                "pending-commit"
            } else {
                "pending-rollback"
            });
            resume.send(()).unwrap();
            writer.join().unwrap()?;
            result
        })?;
        observe(if commit { "committed" } else { "rolled-back" })?;
    }
    println!("ROW final lazy {}", value(lazy[0].value()?));
    println!("ROW final loaded {}", value(loaded[0].value()?));
    println!("ROW final scoped {}", value(scoped.value()?));
    println!("ROW final removed {}", value(lazy[1].value()?));
    for k in 1..=2 {
        let current = select(k)?;
        assert_eq!(
            lazy[k as usize - 1].link_to_value() == current.link_to_value(),
            k == 1
        );
        println!("ROW final current-{k} {}", value(current.value()?));
    }
    assert!(late.pin_snapshot().value().is_err());
    for row in snapshots {
        match row.key {
            1 | 2 => assert_eq!(value(row.value()?), "1/32"),
            3..=5 => assert_eq!(block(&row, row.key == 4), "1/32"),
            _ => assert_eq!(row.get_table(0)?.select::<i32>(1)?, Some(1)),
        }
    }
    verify(&tx)
}
