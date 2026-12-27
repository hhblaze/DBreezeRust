use dbreeze::{
    DBreezeEngine, Result, Scan, Transaction,
    data_types::to_index,
    vector::{NeighbourSelection, VectorTableParameters},
};
fn one() -> VectorTableParameters {
    VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    }
}
fn buckets(tx: &Transaction<'_>) -> Result<usize> {
    tx.scan::<Vec<u8>, Vec<u8>>("v", Scan::default().prefix(3u8)?)?
        .try_fold(0, |n, row| {
            row?;
            Ok(n + 1)
        })
}
fn legacy_graph(t: &mut Transaction<'_>) -> Result<()> {
    for b in 0..2_i32 {
        t.insert("v", to_index(3, &[&b])?, vec![2 * b as u8, 0, 6, 0])?;
        for i in 0..3_i32 {
            let id = (10 + 3 * b + i) as i64;
            let mut node = vec![0, 2, 0, 0, 0, 2 * i as u8, 2 * id as u8, 0];
            if i == 1 {
                node.push(1);
            }
            if i == 2 {
                node.extend([0, 4, 0, 0, 1, 0]);
            }
            let key = to_index(2, &[&b, &i])?;
            t.insert("v", to_index(4, &[&id])?, key[1..].to_vec())?;
            t.insert("v", key, node)?;
        }
    }
    let missing = to_index(2, &[&1_i32, &6_i32])?;
    t.insert("v", to_index(4, &[&45_i64])?, missing[1..].to_vec())?;
    t.commit()
}

#[test]
fn clr_counts_require_each_cold_entry_but_native_counts_use_directory_only() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    legacy_graph(&mut t)?;
    let entry = to_index(2, &[&1_i32, &0_i32])?;
    assert!(t.remove_key("v", entry.clone())?);
    assert_eq!(t.vectors_count("v", false)?, 6);
    let error = t.vectors_count_net8::<f32>("v", None, false).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let error = t
        .vectors_remove_net8::<f32>("v", Some(&[10]), None)
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(t.vectors_count("v", true)?, 0);
    t.rollback();
    assert_eq!(t.vectors_count_net8::<f32>("v", None, false)?, 6);
    Ok(())
}

#[test]
fn shared_metadata_never_recreates_a_missing_entry() -> Result<()> {
    for flushed in [false, true] {
        let e = DBreezeEngine::memory()?;
        let mut t = e.get_transaction()?;
        legacy_graph(&mut t)?;
        let entry = to_index(2, &[&0_i32, &0_i32])?;
        assert_eq!(t.vectors_count_net8::<f64>("v", None, false)?, 6);
        if flushed {
            t.vectors_remove_net8::<f64>("v", None, None)?;
        }
        assert!(t.remove_key("v", entry.clone())?);
        assert_eq!(t.vectors_count_net8::<f32>("v", None, false)?, 6);
        assert!(t.vectors_get_all_net8::<f32>("v", None, true).is_err());
        assert_eq!(t.vectors_count_net8::<f64>("v", None, false)?, 6);
        assert!(
            t.vectors_remove_net8::<f32>("v", Some(&[10]), None)
                .is_err()
        );
        assert!(!t.select::<_, Vec<u8>>("v", entry)?.exists());
        assert!(t.commit().is_err());
        t.rollback();
    }
    Ok(())
}

#[test]
fn cached_entry_cannot_overwrite_another_writers_committed_removal() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    // Drop the seeding writer to release its reservation before spawning
    // another one. The observer only reads until the other commit.
    legacy_graph(&mut e.get_transaction()?)?;
    let mut t = e.get_transaction()?;
    let entry = to_index(2, &[&0_i32, &0_i32])?;
    assert_eq!(t.vectors_count_net8::<f32>("v", None, false)?, 6);
    std::thread::scope(|scope| {
        scope
            .spawn(|| -> Result<()> {
                let mut writer = e.get_transaction()?;
                assert!(writer.remove_key("v", entry.clone())?);
                writer.commit()
            })
            .join()
            .unwrap()
    })?;
    assert!(
        t.vectors_remove_net8::<f32>("v", Some(&[10]), None)
            .is_err()
    );
    assert!(t.commit().is_err());
    t.rollback();
    drop(t);
    let fresh = e.get_transaction()?;
    assert!(!fresh.select::<_, Vec<u8>>("v", entry)?.exists());
    assert_eq!(fresh.vectors_count("v", true)?, 0);
    Ok(())
}

#[test]
fn legacy_removal_rewrites_only_touched_nodes_and_preserves_protected_edges() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    legacy_graph(&mut t)?;
    t.technical_set_table_overwrite_is_not_allowed("v")?;
    t.vectors_remove_net8::<f32>("v", Some(&[13, 12, 10, 12, 11, 91]), None)?;
    let mut prev = None;
    for (b, i, suffix) in [
        (0, 0, &[1_u8, 0, 0][..]),
        (0, 1, &[1, 0, 0]),
        (0, 2, &[1, 0, 4, 0, 0, 1, 0]),
        (1, 0, &[1, 0, 0]),
    ] {
        let r = t.select::<_, Vec<u8>>("v", to_index(2, &[&b, &i])?)?;
        assert_eq!(&r.value()?.unwrap()[7..], suffix);
        let link = r.link_to_value().unwrap();
        assert!(prev.is_none_or(|old| old < link));
        prev = Some(link);
    }
    let unchanged = t.select::<_, Vec<u8>>("v", to_index(2, &[&1_i32, &1_i32])?)?;
    assert_eq!(&unchanged.value()?.unwrap()[7..], &[0, 1]);
    t.commit()?;
    assert_eq!(t.vectors_count("v", true)?, 4);
    Ok(())
}

#[test]
fn missing_node_discards_native_batch_and_defers_only_historical_replay_prefix() -> Result<()> {
    use dbreeze::utils::FieldError;
    for clr in [true, false] {
        for commit in [true, false] {
            let e = DBreezeEngine::memory()?;
            let mut t = e.get_transaction()?;
            legacy_graph(&mut t)?;
            let ids = &[11, 14, 11, 45, 15];
            if clr {
                t.enable_vector_cache_replay_net8::<f64>("v", None)?;
                let err = t
                    .vectors_remove_net8::<f64>("v", Some(ids), None)
                    .unwrap_err();
                assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
                assert_eq!(t.vectors_count_net8::<f64>("v", None, true)?, 2);
            } else {
                assert!(t.vectors_remove("v", ids).is_err());
            }
            assert_eq!(t.vectors_count("v", true)?, 0);
            if commit {
                t.commit()?;
            } else {
                t.rollback();
                t.commit()?;
            }
            drop(t);
            let fresh = e.get_transaction()?;
            assert_eq!(
                fresh.vectors_count("v", true)?,
                if commit && clr { 2 } else { 0 }
            );
        }
    }
    Ok(())
}

#[test]
fn removing_unknown_vectors_does_not_create_a_table_even_after_commit() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    for finish in [false, true] {
        let mut tx = e.get_transaction()?;
        for ids in [None, Some(&[][..]), Some(&[i64::MIN, 0, i64::MAX][..])] {
            tx.vectors_remove("native", ids.unwrap_or_default())?;
            tx.vectors_remove_net8::<f32>("single", ids, None)?;
            tx.vectors_remove_net8::<f64>("double", ids, None)?;
            for name in ["native", "single", "double"] {
                assert!(!e.scheme().if_user_table_exists(name)?);
            }
        }
        if finish {
            tx.commit()?;
        } else {
            tx.rollback();
        }
        drop(tx);
        for name in ["native", "single", "double"] {
            assert!(!e.scheme().if_user_table_exists(name)?);
        }
    }
    Ok(())
}

#[test]
fn historical_replay_resolves_pending_deletions_before_reusing_an_id() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    for (name, op) in [("native", 0), ("net8", 1), ("remove", 2)] {
        let mut tx = e.get_transaction()?;
        tx.vectors_insert(name, &[(1, vec![1f32, 3.]), (2, vec![2., 3.])])?;
        tx.commit()?;
        tx.enable_vector_cache_replay_net8::<f32>(name, None)?;
        let bad = to_index(4, &[&45_i64])?;
        tx.insert(
            name,
            bad.clone(),
            to_index(2, &[&0_i32, &8_i32])?[1..].to_vec(),
        )?;
        assert!(
            tx.vectors_remove_net8::<f32>(name, Some(&[1, 45]), None)
                .is_err()
        );
        tx.remove_key(name, bad)?;
        match op {
            0 => tx.vectors_insert(name, &[(1, vec![5f32, 12.])])?,
            1 => tx.vectors_insert_net8(name, Some(&mut [(1, vec![5f32, 12.])]), None)?,
            _ => tx.vectors_remove(name, &[1, 2])?,
        }
        tx.commit()?;
        drop(tx);
        let read = e.get_transaction()?;
        assert_eq!(read.vectors_count(name, true)?, if op == 2 { 2 } else { 1 });
        assert_eq!(
            read.vectors_count(name, false)?,
            if op == 2 { 0 } else { 2 }
        );
        let ids = read
            .vectors_get_by_external_id_nullable::<f32>(name, &[1, 2], true)?
            .map(|r| r.map(|(id, _)| id))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(ids, if op == 2 { vec![] } else { vec![1, 2] });
    }
    Ok(())
}

#[test]
fn only_replay_can_publish_stale_counts_from_another_precision() -> Result<()> {
    for replay in [false, true] {
        for id in [10, 11] {
            let e = DBreezeEngine::memory()?;
            legacy_graph(&mut e.get_transaction()?)?;
            let mut t = e.get_transaction()?;
            if replay {
                t.enable_vector_cache_replay_net8::<f32>("v", None)?;
                t.enable_vector_cache_replay_net8::<f64>("v", None)?;
            }
            assert!(
                t.vectors_remove_net8::<f32>("v", Some(&[10, 45]), None)
                    .is_err()
            );
            assert!(
                t.vectors_remove_net8::<f64>("v", Some(&[id, 45]), None)
                    .is_err()
            );
            if !replay {
                assert!(t.commit().is_err());
                t.rollback();
            }
            t.commit()?;
            drop(t);
            let fresh = e.get_transaction()?;
            assert_eq!(fresh.vectors_count("v", true)?, u64::from(replay));
            let rows = fresh
                .vectors_get_by_external_id_nullable::<f32>("v", &[10, 11], true)?
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(rows.len(), if replay { usize::from(id == 10) } else { 2 });
        }
    }
    Ok(())
}

#[test]
fn historical_replay_failed_removals_accumulate_privately_until_a_successful_flush() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    legacy_graph(&mut e.get_transaction()?)?;
    let mut t = e.get_transaction()?;
    t.enable_vector_cache_replay_net8::<f32>("v", None)?;
    t.enable_vector_cache_replay_net8::<f64>("v", None)?;
    for (batch, hidden) in [(&[11, 45, 14][..], 1), (&[11, 12, 14, 45, 15][..], 3)] {
        let err = t
            .vectors_remove_net8::<f32>("v", Some(batch), None)
            .unwrap_err();
        assert_eq!(
            dbreeze::utils::FieldError::from_io(&err),
            Some(dbreeze::utils::FieldError::NullReference)
        );
        assert_eq!(t.vectors_count_net8::<f32>("v", None, true)?, hidden);
        assert_eq!(t.vectors_count_net8::<f64>("v", None, true)?, 0);
        assert_eq!(t.vectors_count("v", true)?, 0);
        let ids = [10, 11, 12, 13, 14, 15];
        let visible = t
            .vectors_get_by_external_id_net8::<f32>("v", &ids, None, true)?
            .map(|r| r.map(|(id, _)| id))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(
            visible,
            if hidden == 1 {
                vec![10, 12, 13, 14, 15]
            } else {
                vec![10, 13, 15]
            }
        );
        assert_eq!(
            t.vectors_get_by_external_id_net8::<f32>("v", &ids, None, false)?
                .collect::<Result<Vec<_>>>()?
                .len(),
            6
        );
        assert_eq!(
            t.vectors_get_by_external_id_nullable::<f32>("v", &ids, true)?
                .collect::<Result<Vec<_>>>()?
                .len(),
            6
        );
    }
    t.vectors_remove_net8::<f64>("v", None, None)?;
    assert_eq!(t.vectors_count("v", true)?, 0);
    t.vectors_remove_net8::<f32>("v", None, None)?;
    assert_eq!(t.vectors_count("v", true)?, 3);
    t.commit()?;
    drop(t);
    assert_eq!(e.get_transaction()?.vectors_count("v", true)?, 3);
    Ok(())
}

#[test]
fn only_explicit_replay_can_commit_an_interrupted_removal_after_rollback() -> Result<()> {
    for (replay, clr) in [(false, true), (true, false), (true, true)] {
        let e = DBreezeEngine::memory()?;
        legacy_graph(&mut e.get_transaction()?)?;
        let mut t = e.get_transaction()?;
        if replay {
            t.enable_vector_cache_replay_net8::<f32>("v", None)?;
        }
        assert!(
            t.vectors_remove_net8::<f32>("v", Some(&[11, 14, 45]), None)
                .is_err()
        );
        if clr {
            t.rollback_net8()?;
        } else {
            t.rollback();
        }
        assert_eq!(t.vectors_count("v", true)?, 0);
        t.commit()?;
        drop(t);
        assert_eq!(
            e.get_transaction()?.vectors_count("v", true)?,
            if replay && clr { 2 } else { 0 }
        );
    }
    Ok(())
}

#[test]
fn historical_out_of_range_bucket_does_not_lock_the_engine_or_the_other_precision() -> Result<()> {
    use dbreeze::utils::{FieldError, LockError};
    let e = DBreezeEngine::memory()?;
    legacy_graph(&mut e.get_transaction()?)?;
    let mut t = e.get_transaction()?;
    t.enable_vector_cache_replay_net8::<f32>("v", None)?;
    let address = to_index(2, &[&2_i32, &1_i32])?;
    t.insert("v", to_index(4, &[&55_i64])?, address[1..].to_vec())?;
    let err = t
        .vectors_remove_net8::<f32>("v", Some(&[11, 55, 14]), None)
        .unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::ArgumentOutOfRange)
    );
    let err = t.vectors_count_net8::<f32>("v", None, true).unwrap_err();
    assert_eq!(LockError::from_io(&err), Some(LockError::Recursion));
    assert_eq!(t.vectors_count_net8::<f64>("v", None, true)?, 0);
    assert_eq!(t.vectors_count("v", true)?, 0);
    t.remove_key("v", to_index(4, &[&55_i64])?)?;
    t.commit()?;
    drop(t);
    let mut fresh = e.get_transaction()?;
    assert_eq!(fresh.vectors_count_net8::<f32>("v", None, true)?, 1);
    fresh.vectors_remove_net8::<f32>("v", Some(&[14]), None)?;
    fresh.commit()?;
    assert_eq!(fresh.vectors_count("v", true)?, 2);
    Ok(())
}

#[test]
fn failed_removal_blocks_commit_until_explicit_rollback() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    legacy_graph(&mut t)?;
    assert!(
        t.vectors_remove_net8::<f32>("v", Some(&[10, 14, 45]), None)
            .is_err()
    );
    let other = to_index(2, &[&0_i32, &2_i32])?;
    t.insert("v", to_index(4, &[&14_i64])?, other[1..].to_vec())?;
    assert!(t.commit().is_err());
    assert!(t.commit().is_err());
    assert!(t.vectors_remove("v", &[14]).is_err());
    t.rollback();
    t.commit()?;
    assert_eq!(t.vectors_count("v", true)?, 0);
    t.vectors_remove("v", &[14])?;
    assert_eq!(t.vectors_count("v", true)?, 1);
    Ok(())
}

#[test]
fn historical_replay_successful_repeat_flushes_valid_prefix_only_once() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    legacy_graph(&mut t)?;
    t.enable_vector_cache_replay_net8::<f32>("v", None)?;
    assert!(
        t.vectors_remove_net8::<f32>("v", Some(&[10, 14, 45]), None)
            .is_err()
    );
    t.vectors_remove_net8::<f32>("v", Some(&[10, 14, 15]), None)?;
    assert_eq!(t.vectors_count("v", true)?, 3);
    assert_eq!(t.vectors_count_net8::<f32>("v", None, true)?, 3);
    t.commit()?;
    assert_eq!(t.vectors_count("v", true)?, 3);
    Ok(())
}

#[test]
fn deleted_nodes_are_routes_but_do_not_consume_k_or_duplicate_replaced_ids() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.set_vector_table_parameters("v", one())?;
    t.vectors_insert("v", &[(1, vec![1f64, 1.]), (2, vec![0., 1.])])?;
    t.commit()?;
    let query = [1f64, 1.];
    assert_eq!(
        t.vectors_search_similar("v", &query, 0, true)?,
        [(1, f64::EPSILON)]
    );
    t.vectors_remove("v", &[1, 1, 1000])?;
    t.commit()?;
    assert_eq!(t.vectors_search_similar("v", &query, 1, true)?[0].0, 2);
    assert_eq!(t.vectors_search_similar("v", &query, 2, true)?[0].0, 2);
    assert_eq!(t.vectors_search_similar("v", &query, 1, false)?[0].0, 1);
    t.vectors_insert("v", &[(1, vec![-1f64, 0.])])?;
    t.commit()?;
    assert_eq!(buckets(&t)?, 1);
    assert_eq!(
        t.vectors_search_similar("v", &[-1f64, 0.], 10, false)?,
        [(1, 0.), (2, 1.)]
    );
    assert_eq!(t.vectors_count("v", false)?, 2);
    assert_eq!(t.vectors_count("v", true)?, 1);
    assert_eq!(t.vectors_get_all::<f64>("v", false)?.count(), 2);
    Ok(())
}
#[test]
fn zero_and_tiny_vectors_match_net8_hardware_acceleration() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    let data = [(-1, vec![0f32, 0.]), (9, vec![1e-14, 0.])];
    t.vectors_insert("v", &data)?;
    t.commit()?;
    assert_eq!(
        t.vectors_get_by_external_id::<f32>("v", &[-1, 9], true)?,
        data
    );
    assert!(t.vectors_insert("v", &[(2, vec![f32::NAN, 0.])]).is_err());
    assert!(
        t.vectors_insert("v", &[(2, vec![f32::INFINITY, 0.])])
            .is_err()
    );
    assert!(t.vectors_insert("v", &[(2, Vec::<f32>::new())]).is_err());
    Ok(())
}
#[test]
fn partition_size_checked_between_batches_and_after_reopen() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let params = VectorTableParameters {
        bucket_size: 10,
        ..one()
    };
    let values = (0..1002)
        .map(|id| (id, vec![id as f32, 1.]))
        .collect::<Vec<_>>();
    {
        let mut t = e.get_transaction()?;
        t.set_vector_table_parameters("v", params)?;
        t.vectors_insert("v", &values)?;
        t.commit()?;
        assert_eq!(buckets(&t)?, 2);
    }
    let mut t = e.get_transaction()?;
    t.set_vector_table_parameters("v", params)?;
    t.vectors_insert("v", &[(1234, vec![-1f32, 1.])])?;
    let addr = t
        .select::<_, Vec<u8>>("v", to_index(4, &[&1234i64])?)?
        .value()?
        .unwrap();
    assert_eq!(addr, [0x80, 0, 0, 1, 0x80, 0, 0, 2]);
    t.rollback();
    assert_eq!(t.vectors_count("v", false)?, 1002);
    assert!(
        t.vectors_get_by_external_id::<f32>("v", &[1234], true)?
            .is_empty()
    );
    Ok(())
}
#[test]
fn parallel_partitions_merged_in_global_distance_order() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    assert!(
        t.set_vector_table_parameters(
            "v",
            VectorTableParameters {
                bucket_size: 0,
                ..one()
            }
        )
        .is_err()
    );
    let params = VectorTableParameters {
        quantity_of_logical_processors_to_compute: 4,
        neighbour_selection: NeighbourSelection::Heuristic,
        ..one()
    };
    t.set_vector_table_parameters("v", params)?;
    let data = (0i64..96)
        .map(|id| (id, vec![(id - 48) as f64, 10.]))
        .collect::<Vec<_>>();
    t.vectors_insert("v", &data)?;
    t.commit()?;
    assert_eq!(
        buckets(&t)?,
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4)
    );
    let hits = t.vectors_search_similar("v", &[0f64, 1.], 10, true)?;
    assert_eq!(hits[0], (48, 0.));
    assert_eq!(hits.len(), 10);
    assert!(hits.windows(2).all(|p| p[0].1 <= p[1].1));
    Ok(())
}
#[test]
fn malformed_link_refuses_append_without_mutating_previous_data() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.set_vector_table_parameters("v", one())?;
    t.vectors_insert("v", &[(4, vec![1f32, 0.])])?;
    t.commit()?;
    let k = to_index(2, &[&0i32, &0i32])?;
    // One adjacency list containing a reference to a nonexistent node.
    t.insert("v", k, vec![0u8, 3, 0, 1, 42, 0, 0, 8, 0, 0, 0])?;
    assert!(t.vectors_search_similar("v", &[1f32, 0.], 2, true).is_err());
    assert!(t.vectors_insert("v", &[(7, vec![0f32, 1.])]).is_err());
    t.rollback();
    assert_eq!(
        t.vectors_search_similar("v", &[1f32, 0.], 2, true)?,
        [(4, 0.)]
    );
    Ok(())
}

#[test]
fn turbo_quant_reference_across_simd_boundaries() -> Result<()> {
    use dbreeze::utils::BytesProcessing;
    use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
    let engine = DBreezeEngine::memory()?;
    let mut cases = 0;
    for line in include_str!("vector-cases.txt")
        .lines()
        .filter(|s| !s.starts_with("tie "))
    {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [prefix, dim, bits, seed, packed, decoded]: [&str; 6] = fields.try_into().unwrap();
        let n = dim.parse::<usize>().unwrap();
        let prefix = prefix.parse::<u8>().unwrap();
        let p = TurboQuantParams {
            mode: match prefix {
                6 => TurboQuantMode::Mse,
                7 => TurboQuantMode::InnerProduct,
                _ => panic!("invalid prefix"),
            },
            bit_width: bits.parse().unwrap(),
            random_seed: seed.parse().unwrap(),
        };
        let name = format!("case{prefix}_{n}");
        let mut tx = engine.get_transaction()?;
        tx.set_turbo_quant(&name, p)?;
        let v: Vec<_> = (0..n).map(|i| ((i * 47 + 11) % 107) as f32 - 53.).collect();
        let source = [(17, v.clone())];
        tx.vectors_insert(&name, &source)?;
        assert_eq!(source[0].1, v, "{name}");
        tx.commit()?;
        drop(tx);
        let mut tx = engine.get_transaction()?;
        tx.set_turbo_quant(&name, p)?;
        let data = tx
            .select::<_, Vec<u8>>(&name, to_index(prefix, &[&17i64])?)?
            .value()?
            .unwrap();
        assert_eq!(BytesProcessing::to_hex(&data), packed, "{name}");
        let restored = p.decode(&data)?;
        let loaded = tx.vectors_get_by_external_id::<f32>(&name, &[17], true)?;
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].0, 17);
        assert_eq!(loaded[0].1, restored, "{name}");
        assert_eq!(source[0].1, v, "{name}");
        let bytes: Vec<_> = restored.iter().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq!(BytesProcessing::to_hex(&bytes), decoded, "{name}");
        cases += 1;
    }
    assert_eq!(cases, 28);
    Ok(())
}

#[test]
fn equal_distances_follow_reference_priority_queues() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.set_vector_table_parameters("tie", one())?;
    let items = (1..=42).map(|i| (i, vec![1f32, 0.])).collect::<Vec<_>>();
    tx.vectors_insert("tie", &items)?;
    tx.commit()?;
    let mut cases = 0;
    for line in include_str!("vector-cases.txt")
        .lines()
        .filter(|s| s.starts_with("tie "))
    {
        let mut fields = line.split_whitespace().skip(1);
        let k = fields.next().unwrap().parse().unwrap();
        let expected = fields.next().unwrap();
        let hits = tx.vectors_search_similar("tie", &[1f32, 0.], k, true)?;
        assert!(hits.iter().all(|(_, d)| *d == 0.));
        let ids = hits
            .iter()
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>();
        assert_eq!(ids.join(","), expected, "k={k}");
        cases += 1;
    }
    assert_eq!(cases, 7);
    Ok(())
}

#[test]
fn external_coordinates_are_refreshed_between_queries() -> Result<()> {
    use std::{cell::Cell, rc::Rc};
    let e = DBreezeEngine::memory()?;
    {
        let mut tx = e.get_transaction()?;
        tx.set_vector_table_parameters("v", one())?;
        tx.set_vector_loader("v", |id| {
            Ok(if id == 7 {
                vec![1f32, 0.]
            } else {
                vec![0., 1.]
            })
        });
        tx.vectors_insert("v", &[(7, vec![1f32, 0.]), (8, vec![0., 1.])])?;
        tx.commit()?;
    }
    let flipped = Rc::new(Cell::new(false));
    let state = flipped.clone();
    let mut tx = e.get_transaction()?;
    tx.set_vector_loader("v", move |id| {
        Ok(if (id == 7) ^ state.get() {
            vec![1f32, 0.]
        } else {
            vec![0., 1.]
        })
    });
    for (flip, wanted) in [(false, 7), (true, 8), (false, 7)] {
        flipped.set(flip);
        assert_eq!(
            tx.vectors_search_similar("v", &[1f32, 0.], 1, true)?,
            [(wanted, 0.)]
        );
    }
    Ok(())
}

#[test]
fn nullable_external_points_are_lazy_and_filter_deletions_before_loading() -> Result<()> {
    use std::{cell::RefCell, rc::Rc};
    let e = DBreezeEngine::memory()?;
    {
        let mut tx = e.get_transaction()?;
        tx.set_vector_table_parameters("v", one())?;
        tx.set_vector_loader("v", |_| Ok(vec![1f32, 0.]));
        tx.vectors_insert(
            "v",
            &[(1, vec![1f32, 0.]), (2, vec![0., 1.]), (3, vec![1., 0.])],
        )?;
        tx.vectors_remove("v", &[2])?;
        tx.commit()?;
    }
    let called = Rc::new(RefCell::new(Vec::new()));
    let calls = called.clone();
    let mut tx = e.get_transaction()?;
    tx.set_nullable_vector_loader("v", move |id| {
        calls.borrow_mut().push(id);
        match id {
            1 => Ok(None),
            3 => Ok(Some(vec![0f32, 1.])),
            _ => panic!("unexpected call for {id}"),
        }
    });
    let mut rows = tx.vectors_get_by_external_id_nullable::<f32>("v", &[0, 2, 1, 1, 3], true)?;
    assert!(called.borrow().is_empty());
    assert_eq!(rows.next().unwrap()?, (1, None));
    assert_eq!(&*called.borrow(), &[1]);
    assert_eq!(
        rows.collect::<Result<Vec<_>>>()?,
        [(1, None), (3, Some(vec![0., 1.]))]
    );
    assert_eq!(&*called.borrow(), &[1, 1, 3]);
    called.borrow_mut().clear();
    assert_eq!(
        tx.vectors_get_all_nullable::<f32>("v", true)?
            .collect::<Result<Vec<_>>>()?,
        [(1, None), (3, Some(vec![0., 1.]))]
    );
    assert_eq!(&*called.borrow(), &[1, 3]);
    assert!(
        tx.vectors_get_all::<f32>("v", true)?
            .next()
            .unwrap()
            .is_err()
    );
    assert!(
        tx.vectors_get_by_external_id::<f32>("v", &[1], true)
            .is_err()
    );
    assert!(
        tx.vectors_get_by_external_id::<f64>("v", &[3], true)
            .is_err()
    );
    Ok(())
}
#[test]
fn external_loader_error_cannot_publish_half_a_graph() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.set_vector_table_parameters("v", one())?;
    t.set_vector_loader("v", |id| {
        if id == 2 {
            Err(std::io::Error::other("storage offline"))
        } else {
            Ok(vec![1f64, 0.])
        }
    });
    let values = [(1, vec![1f64, 0.]), (2, vec![0., 1.])];
    let err = t.vectors_insert("v", &values).unwrap_err();
    assert_eq!(err.to_string(), "storage offline");
    assert_eq!(t.count("v")?, 0);
    t.commit()?;
    t.set_vector_loader("v", |id| {
        Ok(if id == 1 {
            vec![1f64, 0.]
        } else {
            vec![0., 1.]
        })
    });
    t.vectors_insert("v", &values)?;
    t.commit()?;
    assert_eq!(t.vectors_count("v", false)?, 2);
    t.set_nullable_vector_loader("v", |_| Ok(None::<Vec<f64>>));
    assert!(t.vectors_search_similar("v", &[1f64, 0.], 1, true).is_err());
    assert!(t.vectors_insert("v", &[(3, vec![0f64, 1.])]).is_err());
    t.commit()?;
    assert_eq!(t.vectors_count("v", false)?, 2);
    Ok(())
}
#[test]
fn inner_product_draft_expires_at_flush_even_without_a_snapshot_change() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
        mode: 2,
        bit_width: 6,
        random_seed: -14,
    });
    let mut t = db.get_transaction()?;
    let read = |t: &mut Transaction<'_>| -> Result<Vec<f32>> {
        Ok(
            t.vectors_get_by_external_id_net8("v", &[7], Some(&p), true)?
                .next()
                .unwrap()?
                .1
                .unwrap(),
        )
    };
    let mut rows = [(7, vec![3., 4.])];
    t.vectors_insert_net8("v", Some(&mut rows), Some(&p))?;
    assert_eq!(rows[0].1, [3., 4.]);
    assert_eq!(read(&mut t)?, [0.6, 0.8]);
    let query = |t: &mut Transaction<'_>| {
        t.vectors_search_similar_net8("v", &mut [3., 4.], 1, Some(&p), true)
    };
    assert_eq!(query(&mut t)?, [(7, 0.)]);
    let stored = read(&mut t)?;
    assert_ne!(stored, [0.6, 0.8]);
    let flushed = query(&mut t)?;
    t.commit()?;
    t.vectors_insert_net8("v", Some(&mut [(7, vec![0., 3.])]), Some(&p))?;
    assert_eq!(read(&mut t)?, [0., 1.]);
    t.rollback();
    assert_eq!(read(&mut t)?, stored);
    assert_eq!(query(&mut t)?, flushed);
    Ok(())
}

#[test]
fn loader_failure_during_replacement_requires_rollback_then_retry() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::{cell::Cell, rc::Rc};
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let mut p = single::<f32>();
    let fail = Rc::new(Cell::new(false));
    let state = fail.clone();
    p.get_item = Some(Rc::new(move |id| {
        if id == 2 && state.get() {
            return Err(std::io::Error::other("test loader"));
        }
        Ok(Some(vec![1., id as f32]))
    }));
    t.synchronize_tables(&["v", "side"])?;
    t.vectors_insert_net8(
        "v",
        Some(&mut [(1, vec![1., 1.]), (2, vec![1., 2.])]),
        Some(&p),
    )?;
    t.commit()?;
    t.insert("side", 4i32, 99i32)?;
    fail.set(true);
    let error = t
        .vectors_insert_net8("v", Some(&mut [(1, vec![1., 5.])]), Some(&p))
        .unwrap_err();
    assert_eq!(error.to_string(), "test loader");
    fail.set(false);
    assert_eq!(
        FieldError::from_io(&t.commit().unwrap_err()),
        Some(FieldError::InvalidOperation)
    );
    assert_eq!(
        FieldError::from_io(&t.vectors_count_net8("v", Some(&p), false).unwrap_err()),
        Some(FieldError::InvalidOperation)
    );
    t.rollback();
    assert_eq!(t.count("side")?, 0);
    assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 2);
    t.vectors_insert_net8("v", Some(&mut [(3, vec![1., 3.])]), Some(&p))?;
    t.commit()?;
    assert_eq!(t.verify_vector_table("v")?.nodes, 3);
    Ok(())
}

#[test]
fn both_insert_apis_validate_hidden_duplicates_and_use_last_position() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for net in [false, true] {
        let mut t = db.get_transaction()?;
        let name = if net { "clr" } else { "native" };
        t.synchronize_tables(&[name, "side"])?;
        t.insert("side", i32::from(net), 17i32)?;
        let mut items = [
            (5, vec![f32::NAN, 0.]),
            (2, vec![0., 4.]),
            (5, vec![3., 0.]),
        ];
        if net {
            assert!(
                t.vectors_insert_net8(name, Some(&mut items), Some(&p))
                    .is_err()
            );
        } else {
            t.set_vector_table_parameters(name, one())?;
            assert!(t.vectors_insert(name, &items).is_err());
        }
        assert_eq!(t.count(name)?, 0);
        items[0].1[0] = 4.;
        if net {
            t.vectors_insert_net8(name, Some(&mut items), Some(&p))?;
        } else {
            t.vectors_insert(name, &items)?;
        }
        t.commit()?;
        assert_eq!(
            t.select::<_, i32>("side", i32::from(net))?.value()?,
            Some(17)
        );
        let info = t.verify_vector_table(name)?;
        assert_eq!((info.nodes, info.ids, info.deleted), (2, 2, 0));
        for (i, id) in [2i64, 5].iter().enumerate() {
            assert_eq!(
                t.select::<_, Vec<u8>>(name, to_index(4, &[id])?)?
                    .value()?
                    .unwrap(),
                [128, 0, 0, 0, 128, 0, 0, i as u8]
            );
        }
        assert_eq!(
            t.vectors_get_by_external_id::<f32>(name, &[5], true)?,
            [(5, vec![1., 0.])]
        );
    }
    Ok(())
}

#[test]
fn full_vector_iteration_and_id_lookup_use_one_snapshot() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    {
        let mut t = e.get_transaction()?;
        t.set_vector_table_parameters("v", one())?;
        t.vectors_insert("v", &[(1, vec![1f32, 0.]), (2, vec![0., 1.])])?;
        t.commit()?;
    }
    let t = e.get_transaction()?;
    let rows = t.vectors_get_all::<f32>("v", true)?;
    let ids = t.vectors_get_by_external_id_nullable::<f32>("v", &[2, 1], true)?;
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut w = e.get_transaction()?;
            w.set_vector_table_parameters("v", one())?;
            w.vectors_remove("v", &[1])?;
            w.vectors_insert("v", &[(2, vec![-1f32, 0.])])?;
            w.commit()
        })
        .join()
        .unwrap()
    })?;
    assert_eq!(
        rows.collect::<Result<Vec<_>>>()?,
        [(1, vec![1., 0.]), (2, vec![0., 1.])]
    );
    assert_eq!(
        ids.collect::<Result<Vec<_>>>()?,
        [(2, Some(vec![0., 1.])), (1, Some(vec![1., 0.]))]
    );
    assert_eq!(
        t.vectors_get_all::<f32>("v", true)?
            .collect::<Result<Vec<_>>>()?,
        [(2, vec![-1., 0.])]
    );
    Ok(())
}
#[test]
fn graph_check_rejects_missing_nodes_bad_links_and_unindexed_rows() -> Result<()> {
    use dbreeze::vector::VectorTableStats;
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    assert_eq!(t.verify_vector_table("v")?, VectorTableStats::default());
    t.set_vector_table_parameters("v", one())?;
    t.vectors_insert("v", &[(4294967295, vec![1f32, 0.]), (17, vec![0., 1.])])?;
    t.commit()?;
    let expected = VectorTableStats {
        buckets: 1,
        nodes: 2,
        ids: 2,
        ..Default::default()
    };
    assert_eq!(t.verify_vector_table("v")?, expected);
    let node = to_index(2, &[&0i32, &0i32])?;
    let first = to_index(4, &[&4294967295i64])?;
    let second = to_index(4, &[&17i64])?;
    let address = t.select::<_, Vec<u8>>("v", second)?.value()?.unwrap();
    for key in [&node, &first] {
        assert!(t.remove_key("v", key.as_slice())?);
        assert!(t.verify_vector_table("v").is_err());
        t.rollback();
    }
    for (key, value) in [
        (node, vec![0u8, 3, 0, 1, 42, 0, 0, 8, 0, 0, 0]),
        (first.clone(), address),
        (first, vec![0; 7]),
        (to_index(5, &[&(-50i64)])?, vec![0; 4]),
        (to_index(6, &[&i64::MAX])?, vec![0; 4]),
        (vec![4, 1], vec![0; 8]),
    ] {
        t.insert("v", key, value)?;
        assert!(t.verify_vector_table("v").is_err());
        t.rollback();
    }
    t.vectors_remove("v", &[17])?;
    t.commit()?;
    t.vectors_insert("v", &[(17, vec![-1f32, 0.])])?;
    t.commit()?;
    assert_eq!(
        t.verify_vector_table("v")?,
        VectorTableStats {
            nodes: 3,
            deleted: 1,
            ..expected
        }
    );
    Ok(())
}
#[test]
fn graph_check_reports_multiple_payloads_and_never_calls_loader() -> Result<()> {
    use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.set_vector_table_parameters("v", one())?;
    for mode in [
        TurboQuantMode::None,
        TurboQuantMode::Mse,
        TurboQuantMode::InnerProduct,
    ] {
        t.set_turbo_quant(
            "v",
            TurboQuantParams {
                mode,
                ..Default::default()
            },
        )?;
        t.vectors_insert("v", &[(7, vec![1f32, 0.])])?;
        t.commit()?;
        assert_eq!(t.verify_vector_table("v")?.ids_with_multiple_payloads, 0);
    }
    // Historical files can contain several versions. Auditing them must
    // neither select a winner nor modify the table.
    t.insert("v", to_index(5, &[&7_i64])?, vec![0_u8])?;
    t.set_vector_loader::<f32>("v", |_| panic!("verification called the loader"));
    let stats = t.verify_vector_table("v")?;
    assert_eq!((stats.nodes, stats.deleted, stats.ids), (3, 2, 1));
    assert_eq!(
        (stats.ids_with_multiple_payloads, stats.ids_without_payload),
        (1, 0)
    );
    Ok(())
}

use dbreeze::vector::{Net8TurboQuantParams, Net8VectorTableParameters};

fn single<T>() -> Net8VectorTableParameters<T> {
    Net8VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    }
}

#[test]
fn interrupted_insert_replays_only_with_the_explicit_graph_cache() -> Result<()> {
    use dbreeze::utils::FieldError;
    use dbreeze::vector::Net8MissingCoordinates;
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for replay in [false, true] {
        for finish in ["commit", "clr-rollback", "rollback"] {
            for short in [false, true] {
                let name = &format!("failed{replay}-{finish}-{short}");
                {
                    let mut tx = db.get_transaction()?;
                    tx.vectors_insert_net8(name, Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
                    tx.commit()?;
                }
                {
                    let mut tx = db.get_transaction()?;
                    if replay {
                        tx.enable_vector_cache_replay_net8(name, Some(&p))?;
                    }
                    let mut rows = [
                        (3, Some(vec![3., 4.])),
                        (4, short.then(|| vec![8.])),
                        (5, None),
                    ];
                    let error = tx
                        .vectors_insert_nullable_net8(name, Some(&mut rows), Some(&p))
                        .unwrap_err();
                    let cause = match (short, replay) {
                        (true, true) => FieldError::IndexOutOfRange,
                        (false, true) => FieldError::NullReference,
                        (true, false) => FieldError::Argument,
                        (false, false) => FieldError::ArgumentNull,
                    };
                    assert_eq!(FieldError::from_io(&error), Some(cause));
                    assert_eq!(
                        rows[0].1,
                        Some(if replay { vec![0.6, 0.8] } else { vec![3., 4.] })
                    );
                    if short {
                        assert_eq!(rows[1].1, Some(vec![if replay { 1. } else { 8. }]));
                    }
                    assert_eq!(
                        tx.vectors_count_net8(name, Some(&p), false)?,
                        1 + i64::from(replay)
                    );
                    assert_eq!(tx.count(name)?, 4);
                    match finish {
                        "clr-rollback" => tx.rollback_net8()?,
                        "rollback" => tx.rollback(),
                        _ => {}
                    }
                    tx.commit()?;
                }
                let mut tx = db.get_transaction()?;
                let damaged = replay && finish != "rollback";
                assert_eq!(
                    tx.vectors_count_net8(name, Some(&p), false)?,
                    1 + i64::from(damaged)
                );
                assert_eq!(
                    tx.count(name)?,
                    if damaged { 5 + u64::from(short) } else { 4 }
                );
                assert_eq!(
                    tx.vectors_get_all_net8(name, Some(&p), true)?
                        .collect::<Result<Vec<_>>>()?,
                    [(1, Some(vec![1., 0.]))]
                );
                let hits = tx.vectors_search_similar_net8(name, &mut [1., 0.], 10, Some(&p), true);
                if damaged {
                    let error = hits.unwrap_err();
                    assert_eq!(
                        error
                            .get_ref()
                            .and_then(|e| e.downcast_ref::<Net8MissingCoordinates>()),
                        Some(&Net8MissingCoordinates {
                            external_id: 3,
                            inner: FieldError::NullReference
                        })
                    );
                    assert!(tx.verify_vector_table(name).is_err());
                } else {
                    assert_eq!(hits?, [(1, 0.)]);
                    assert_eq!(tx.verify_vector_table(name)?.nodes, 1);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn retry_can_leave_an_external_address_pointing_at_another_id() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for (name, replay, discard) in [
        ("safe", false, false),
        ("retry", true, false),
        ("discard", true, true),
    ] {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert_net8(name, Some(&mut [(1, vec![1., 3.])]), Some(&p))?;
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        if replay {
            tx.enable_vector_cache_replay_net8(name, Some(&p))?;
        }
        let err = tx
            .vectors_insert_net8(name, Some(&mut [(6, vec![8.])]), Some(&p))
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&err),
            Some(if replay {
                FieldError::IndexOutOfRange
            } else {
                FieldError::Argument
            })
        );
        if discard {
            tx.rollback();
        } else {
            tx.rollback_net8()?;
        }
        tx.vectors_insert_net8(name, Some(&mut [(7, vec![5., 12.])]), Some(&p))?;
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.vectors_count(name, false)?, 2);
        let rows = tx
            .vectors_get_by_external_id_net8(name, &[6, 7], Some(&p), true)?
            .collect::<Result<Vec<_>>>();
        let native = tx.vectors_get_by_external_id::<f32>(name, &[6, 7], true);
        if replay && !discard {
            assert_eq!(rows.unwrap_err().to_string(), "vector id mismatch");
            assert_eq!(native.unwrap_err().to_string(), "vector id mismatch");
            assert!(tx.verify_vector_table(name).is_err());
            assert!(tx.vectors_remove(name, &[6]).is_err());
            assert!(tx.vectors_remove_net8(name, Some(&[6]), Some(&p)).is_err());
            assert!(tx.commit().is_err());
            tx.rollback();
            assert_eq!(tx.vectors_count(name, true)?, 0);
            tx.enable_vector_cache_replay_net8(name, Some(&p))?;
            let rows = tx
                .vectors_get_by_external_id_net8(name, &[6, 7], Some(&p), true)?
                .collect::<Result<Vec<_>>>()?;
            assert_eq!((rows[0].0, rows[1].0), (6, 7));
            assert_eq!(rows[0].1, rows[1].1);
            tx.vectors_remove_net8(name, Some(&[6, 7, 6]), Some(&p))?;
            tx.commit()?;
            drop(tx);
            let mut reader = db.get_transaction()?;
            assert_eq!(reader.vectors_count(name, true)?, 1);
            reader.enable_vector_cache_replay_net8(name, Some(&p))?;
            let get = reader.vectors_get_by_external_id_net8(name, &[6, 7], Some(&p), true)?;
            assert!(get.collect::<Result<Vec<_>>>()?.is_empty());
            let both = reader
                .vectors_get_by_external_id_net8(name, &[6, 7], Some(&p), false)?
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(rows, both);
        } else {
            assert_eq!(rows?.len(), 1);
            assert_eq!(native?[0].0, 7);
            assert_eq!(tx.verify_vector_table(name)?.nodes, 2);
        }
    }
    Ok(())
}

#[test]
fn retry_without_an_entry_indexes_the_second_input_by_the_old_count() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let p = single::<f64>();
    let mut tx = db.get_transaction()?;
    tx.enable_vector_cache_replay_net8("v", Some(&p))?;
    let err = tx
        .vectors_insert_nullable_net8(
            "v",
            Some(&mut [(4, Some(vec![4., 4.])), (6, None)]),
            Some(&p),
        )
        .unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    let mut again = [(7, vec![5., 12.]), (8, vec![-4., 3.]), (9, vec![3., -4.])];
    let err = tx
        .vectors_insert_net8("v", Some(&mut again[..1]), Some(&p))
        .unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::ArgumentOutOfRange)
    );
    tx.vectors_insert_net8("v", Some(&mut again), Some(&p))?;
    assert_eq!(again[0].1, [5., 12.]);
    assert_eq!(again[1].1, [-0.8, 0.6]);
    tx.commit()?;
    drop(tx);
    let mut tx = db.get_transaction()?;
    assert_eq!(tx.vectors_count("v", false)?, 4);
    let ids = tx
        .vectors_get_all_net8("v", Some(&p), true)?
        .map(|r| r.map(|(id, _)| id))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(ids, [4, 8, 9]);
    let hits = tx.vectors_search_similar_net8("v", &mut [1., 0.], 10, Some(&p), true)?;
    assert_eq!(
        hits.into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        [9, 8, 8]
    );
    Ok(())
}

#[test]
fn replay_marks_replacements_even_after_the_first_null_in_a_batch() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for (name, replay, discard) in [
        ("safe", false, false),
        ("replay", true, false),
        ("discard", true, true),
    ] {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert_net8(name, Some(&mut [(7, vec![1., 0.])]), Some(&p))?;
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        if replay {
            tx.enable_vector_cache_replay_net8(name, Some(&p))?;
        }
        let mut rows = [(8, None), (7, Some(vec![3., 4.]))];
        let error = tx
            .vectors_insert_nullable_net8(name, Some(&mut rows), Some(&p))
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&error),
            Some(if replay {
                FieldError::NullReference
            } else {
                FieldError::ArgumentNull
            })
        );
        assert_eq!(rows[1].1, Some(vec![3., 4.]));
        assert_eq!(
            tx.vectors_count_net8(name, Some(&p), true)?,
            i64::from(replay)
        );
        if discard {
            tx.rollback();
        }
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        let deleted = replay && !discard;
        assert_eq!(
            tx.vectors_count_net8(name, Some(&p), true)?,
            i64::from(deleted)
        );
        let visible = tx
            .vectors_get_all_net8(name, Some(&p), true)?
            .collect::<Result<Vec<_>>>()?;
        if deleted {
            assert!(visible.is_empty());
        } else {
            assert_eq!(visible, [(7, Some(vec![1., 0.]))]);
        }
    }
    Ok(())
}

#[test]
fn only_replay_keeps_a_completed_thousand_before_a_null_point() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for (name, replay) in [("ordinary", false), ("replay", true)] {
        let mut tx = db.get_transaction()?;
        if replay {
            tx.enable_vector_cache_replay_net8(name, Some(&p))?;
        }
        let mut rows: Vec<_> = (0..1000)
            .map(|i| (i, Some(vec![3., (i + 4) as f32])))
            .collect();
        rows.extend([(1000, None), (1001, Some(vec![6., 8.]))]);
        let error = tx
            .vectors_insert_nullable_net8(name, Some(&mut rows), Some(&p))
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&error),
            Some(if replay {
                FieldError::NullReference
            } else {
                FieldError::ArgumentNull
            })
        );
        assert_eq!(
            rows[0].1,
            Some(if replay { vec![0.6, 0.8] } else { vec![3., 4.] })
        );
        assert_eq!(rows[1001].1, Some(vec![6., 8.]));
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        let saved = if replay { 1000 } else { 0 };
        assert_eq!(tx.vectors_count_net8(name, Some(&p), false)?, saved);
        assert_eq!(
            tx.vectors_get_all_net8(name, Some(&p), true)?
                .collect::<Result<Vec<_>>>()?
                .len(),
            saved as usize
        );
    }
    Ok(())
}

#[test]
fn interrupted_new_graph_requires_a_complete_entry_before_replay_commit() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let p = single::<f64>();
    for replay in [false, true] {
        let name = if replay { "replay" } else { "normal" };
        let mut tx = db.get_transaction()?;
        if replay {
            tx.enable_vector_cache_replay_net8(name, Some(&p))?;
        }
        let mut rows = [(1, vec![1.; 4]), (2, vec![2.; 3]), (3, vec![4.; 8])];
        let error = tx
            .vectors_insert_net8(name, Some(&mut rows), Some(&p))
            .unwrap_err();
        assert_eq!(
            FieldError::from_io(&error),
            Some(if replay {
                FieldError::ArgumentOutOfRange
            } else {
                FieldError::Argument
            })
        );
        assert_eq!(rows[2].1, [4.; 8]);
        tx.rollback_net8()?;
        let commit = tx.commit();
        if replay {
            assert_eq!(
                FieldError::from_io(&commit.unwrap_err()),
                Some(FieldError::NullReference)
            );
        } else {
            commit?;
        }
        drop(tx);
        assert_eq!(db.get_transaction()?.count(name)?, 0);
    }
    Ok(())
}

#[test]
fn historical_replay_mixed_width_insert_stops_on_the_first_short_operand() -> Result<()> {
    use dbreeze::utils::FieldError::{self, ArgumentOutOfRange, IndexOutOfRange};
    let db = DBreezeEngine::memory()?;
    let p = single::<f64>();
    for (n, next, kind) in [
        (3, 2, IndexOutOfRange),
        (4, 3, ArgumentOutOfRange),
        (5, 4, IndexOutOfRange),
        (8, 1, ArgumentOutOfRange),
    ] {
        let mut tx = db.get_transaction()?;
        let name = &format!("bad{n}");
        tx.enable_vector_cache_replay_net8::<f64>(name, Some(&p))?;
        let mut rows = [(1, vec![2.; n]), (2, vec![3.; next]), (3, vec![3., 4.])];
        let error = tx
            .vectors_insert_net8(name, Some(&mut rows), Some(&p))
            .unwrap_err();
        assert_eq!(FieldError::from_io(&error), Some(kind));
        assert!(rows[0].1[0] <= 1. && rows[1].1[0] <= 1.);
        assert_eq!(rows[2].1, [3., 4.]);
        assert_eq!(tx.count(name)?, 0);
        tx.rollback();
    }
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["strict", "v"])?;
    let mut rows = [(1, vec![2.]), (2, vec![0., 3.]), (3, vec![3., 4., 0.])];
    assert!(tx.vectors_insert("strict", &rows).is_err());
    assert_eq!(tx.count("strict")?, 0);
    tx.enable_vector_cache_replay_net8::<f64>("v", Some(&p))?;
    tx.vectors_insert_net8("v", Some(&mut rows), Some(&p))?;
    assert_eq!(rows[2].1, [0.6, 0.8, 0.]);
    tx.commit()?;
    assert_eq!(
        tx.vectors_get_by_external_id::<f64>("v", &[1, 2, 3], true)?,
        rows
    );
    assert!(
        tx.vectors_search_similar("v", &[1., 0., 0.], 3, true)
            .is_err()
    );
    Ok(())
}

#[test]
fn historical_replay_short_clr_search_leaves_costs_only_in_the_interrupted_bucket() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut p = single::<f32>();
    p.bucket_size = 1;
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["v", "other"])?;
        for name in ["v", "other"] {
            tx.enable_vector_cache_replay_net8::<f32>(name, Some(&p))?;
            tx.vectors_insert_net8(name, Some(&mut [(1, vec![1.])]), Some(&p))?;
            tx.vectors_insert_net8(
                name,
                Some(&mut [(2, vec![1.]), (3, vec![0., 1.])]),
                Some(&p),
            )?;
        }
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    for name in ["v", "other"] {
        tx.enable_vector_cache_replay_net8::<f32>(name, Some(&p))?;
    }
    let correct = tx.vectors_search_similar_net8("other", &mut [-1., 0.], 3, Some(&p), true)?;
    assert_eq!(correct[0], (3, 1.));
    let fail = |tx: &mut Transaction<'_>| {
        let e = tx
            .vectors_search_similar_net8("v", &mut [1.], 3, Some(&p), true)
            .unwrap_err();
        assert_eq!(FieldError::from_io(&e), Some(FieldError::IndexOutOfRange));
    };
    fail(&mut tx);
    assert_eq!(
        tx.vectors_search_similar_net8("other", &mut [-1., 0.], 3, Some(&p), true)?,
        correct
    );
    let stale = tx.vectors_search_similar_net8("v", &mut [-1., 0.], 3, Some(&p), true)?;
    assert_eq!(stale, [(2, 0.), (3, 1.), (1, 2.)]);
    assert_eq!(
        tx.vectors_search_similar_net8("v", &mut [-1., 0.], 3, Some(&p), true)?,
        correct
    );
    fail(&mut tx);
    drop(tx);
    let mut next = db.get_transaction()?;
    next.enable_vector_cache_replay_net8::<f32>("v", Some(&p))?;
    assert_eq!(
        next.vectors_search_similar_net8("v", &mut [-1., 0.], 3, Some(&p), true)?,
        correct
    );
    Ok(())
}

#[test]
fn historical_replay_mixed_width_quantizers_use_the_width_of_each_record() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for mode in [1, 2] {
        let p = single::<f32>();
        p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
            mode,
            bit_width: 4,
            random_seed: -33,
        });
        let name = &format!("quant{mode}");
        let mut batch = [
            (1, Some(vec![3., 4.])),
            (2, Some(vec![1.; 7])),
            (3, Some(vec![2.; 17])),
        ];
        let buffers = batch.each_ref().map(|(_, v)| v.as_ref().unwrap().as_ptr());
        let mut tx = db.get_transaction()?;
        tx.enable_vector_cache_replay_net8::<f32>(name, Some(&p))?;
        tx.vectors_insert_nullable_net8(name, Some(&mut batch), Some(&p))?;
        assert_eq!(
            batch.each_ref().map(|(_, v)| v.as_ref().unwrap().as_ptr()),
            buffers
        );
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        let rows = tx
            .vectors_get_all_net8(name, Some(&p), true)?
            .collect::<Result<Vec<_>>>()?;
        if mode == 1 {
            assert_eq!(rows, batch);
        }
        assert_eq!(
            rows.iter()
                .map(|(_, v)| v.as_ref().unwrap().len())
                .collect::<Vec<_>>(),
            [2, 7, 17]
        );
        let mut invalid = [(4, vec![1.; 19]), (5, vec![1.; 4097])];
        assert!(
            tx.vectors_insert_net8(name, Some(&mut invalid), Some(&p))
                .is_err()
        );
        assert_eq!(tx.vectors_count_net8(name, Some(&p), false)?, 3);
    }
    Ok(())
}

#[test]
fn long_query_is_rejected_without_normalizing_the_caller() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("v", &[(1, vec![1f32, 0.]), (2, vec![0., 1.])])?;
    tx.commit()?;
    let mut q = [3f32, 0., 4.];
    assert!(tx.vectors_search_similar("v", &q, 2, true).is_err());
    let error = tx
        .vectors_search_similar_net8("v", &mut q, 2, None, true)
        .unwrap_err();
    use dbreeze::utils::FieldError;
    assert_eq!(FieldError::from_io(&error), Some(FieldError::Argument));
    assert_eq!(q, [3., 0., 4.]);
    assert_eq!(
        tx.vectors_search_similar_net8("v", &mut [3f32, 0.], 2, None, true)?,
        [(1, 0.), (2, 1.)]
    );
    assert_eq!(tx.verify_vector_table("v")?.nodes, 2);
    Ok(())
}

#[test]
fn historical_replay_clr_short_queries_report_the_first_unreadable_vector_or_scalar() -> Result<()>
{
    use dbreeze::utils::FieldError::{self, ArgumentOutOfRange, IndexOutOfRange};
    let db = DBreezeEngine::memory()?;
    for (name, width, n, expected) in [
        ("short", 3, 2, IndexOutOfRange),
        ("packed", 4, 3, ArgumentOutOfRange),
        ("tail", 5, 4, IndexOutOfRange),
        ("next", 8, 5, ArgumentOutOfRange),
        ("empty", 1, 0, IndexOutOfRange),
    ] {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert(name, &[(1, vec![1f64; width])])?;
        tx.commit()?;
        tx.enable_vector_cache_replay_net8::<f64>(name, None)?;
        let mut query = vec![0f64; n];
        if n >= 2 {
            query[..2].copy_from_slice(&[3., 4.]);
        }
        {
            let mut rows = tx.vectors_search_similar_iter_net8(name, &mut query, 1, None, true);
            let error = rows.next().unwrap().unwrap_err();
            assert_eq!(FieldError::from_io(&error), Some(expected));
            assert!(rows.next().is_none());
        }
        if n >= 2 {
            assert_eq!(query[..2], [0.6, 0.8]);
        }
        assert_eq!(
            tx.vectors_search_similar_net8(name, &mut vec![1f64; width], 1, None, true)?[0].0,
            1
        );
    }
    Ok(())
}

#[test]
fn historical_replay_clr_empty_coordinates_keep_a_real_gzip_member_on_disk() -> Result<()> {
    let path = std::path::PathBuf::from(".artifacts/test").join(format!(
        "empty-vector-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let engine = DBreezeEngine::open(&path)?;
        let mut tx = engine.get_transaction()?;
        tx.synchronize_tables(&["strict", "f", "d"])?;
        assert!(tx.vectors_insert::<f32>("strict", &[(1, vec![])]).is_err());
        tx.enable_vector_cache_replay_net8::<f32>("f", None)?;
        tx.enable_vector_cache_replay_net8::<f64>("d", None)?;
        tx.vectors_insert_net8::<f32>("f", Some(&mut [(1, vec![])]), None)?;
        tx.vectors_insert_nullable_net8::<f64>("d", Some(&mut [(1, Some(vec![]))]), None)?;
        tx.commit()?;
    }
    let engine = DBreezeEngine::open(&path)?;
    let mut tx = engine.get_transaction()?;
    for name in ["f", "d"] {
        let bytes = tx
            .select::<_, Vec<u8>>(name, to_index(5, &[&1_i64])?)?
            .value()?
            .unwrap();
        assert_eq!(
            bytes,
            [
                31, 139, 8, 0, 0, 0, 0, 0, 4, 10, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
    }
    tx.enable_vector_cache_replay_net8::<f32>("f", None)?;
    tx.enable_vector_cache_replay_net8::<f64>("d", None)?;
    assert_eq!(
        tx.vectors_get_by_external_id::<f32>("f", &[1], true)?,
        [(1, vec![])]
    );
    assert_eq!(
        tx.vectors_get_by_external_id::<f64>("d", &[1], true)?,
        [(1, vec![])]
    );
    assert_eq!(
        tx.vectors_search_similar_net8::<f32>("f", &mut [], 1, None, true)?,
        [(1, 1.)]
    );
    assert_eq!(
        tx.vectors_search_similar_nullable_net8("d", Some(&mut [3f64, 4.]), 1, None, true)?,
        [(1, 1.)]
    );
    // A malformed member or a partial component still fails to decode.
    for data in [vec![], dbreeze::utils::gzip(&[1, 2, 3])?] {
        tx.insert("f", to_index(5, &[&1_i64])?, data)?;
        assert!(
            tx.vectors_get_by_external_id::<f32>("f", &[1], true)
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn clr_null_coordinate_prevents_normalization_and_publishes_no_partial_batch() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let p = single::<f64>();
    {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert_nullable_net8("v", None, Some(&p))?;
        tx.vectors_insert_nullable_net8("v", Some(&mut [(9, Some(vec![0., 1.]))]), Some(&p))?;
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    let mut batch = [(1, Some(vec![3., 4.])), (2, None), (3, Some(vec![4., 3.]))];
    let error = tx
        .vectors_insert_nullable_net8("v", Some(&mut batch), Some(&p))
        .unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::ArgumentNull));
    assert_eq!(
        batch,
        [(1, Some(vec![3., 4.])), (2, None), (3, Some(vec![4., 3.]))]
    );
    assert_eq!(tx.vectors_count_net8("v", Some(&p), false)?, 1);
    tx.rollback();
    assert_eq!(
        tx.vectors_get_by_external_id::<f64>("v", &[1, 2, 3, 9], false)?,
        [(9, vec![0., 1.])]
    );
    Ok(())
}

#[test]
fn clr_null_query_is_checked_on_first_move_and_fails_once() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut rejected = single::<f32>();
    rejected.bucket_size = 0;
    drop(tx.vectors_search_similar_nullable_iter_net8("v", None, 0, Some(&rejected), true));
    tx.vectors_insert_net8("v", Some(&mut [(1, vec![3f32, 4.])]), None)?;
    for table in ["v", "absent"] {
        let mut hits =
            tx.vectors_search_similar_nullable_iter_net8::<f32>(table, None, 0, None, true);
        let error = hits.next().unwrap().unwrap_err();
        assert_eq!(FieldError::from_io(&error), Some(FieldError::ArgumentNull));
        assert!(hits.next().is_none());
    }
    let mut q = [3f32, 4.];
    let hits = tx.vectors_search_similar_nullable_net8("v", Some(&mut q), 1, None, true)?;
    assert_eq!(hits[0].0, 1);
    assert_eq!(q, [3., 4.]);
    Ok(())
}

#[test]
fn nullable_mse_write_preserves_the_original_buffer() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let p = single::<f32>();
    p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
        mode: 1,
        bit_width: 4,
        random_seed: 42,
    });
    let mut batch = [(1, Some(vec![3f32, 4., 0., 0.]))];
    let ptr = batch[0].1.as_ref().unwrap().as_ptr();
    tx.vectors_insert_nullable_net8("v", Some(&mut batch), Some(&p))?;
    assert_eq!(batch[0].1.as_ref().unwrap().as_ptr(), ptr);
    let read = tx
        .vectors_get_by_external_id_net8("v", &[1], Some(&p), true)?
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(batch[0].1, Some(vec![3., 4., 0., 0.]));
    let codec = dbreeze::vector::TurboQuantParams {
        mode: dbreeze::vector::TurboQuantMode::Mse,
        bit_width: 4,
        random_seed: 42,
    };
    assert_eq!(
        read,
        [(1, Some(codec.decode(&codec.encode(&[0.6, 0.8, 0., 0.])?)?))]
    );
    Ok(())
}

#[test]
fn clr_empty_graph_requires_a_nonempty_query() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    assert!(
        tx.vectors_search_similar_net8::<f32>("absent", &mut [], 1, None, true)
            .is_err()
    );
    assert!(
        tx.vectors_search_similar::<f32>("absent", &[], 1, true)
            .is_err()
    );
    assert!(!db.scheme().if_user_table_exists("absent")?);
    Ok(())
}

#[test]
fn finite_norm_overflow_preserves_direction_and_input_arrays() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("v", &[(1, vec![1f64, 0.])])?;
    let mut q = [-f64::MAX, 1.];
    let mut point = [(2, q.to_vec())];
    tx.vectors_insert_net8("v", Some(&mut point), None)?;
    assert_eq!(point[0].1, q);
    assert_eq!(
        tx.vectors_search_similar_net8("v", &mut q, 1, None, true)?,
        [(2, 0.)]
    );
    assert_eq!(q, [-f64::MAX, 1.]);
    assert!(
        tx.vectors_search_similar("v", &[f64::INFINITY, 0.], 1, true)
            .is_err()
    );
    Ok(())
}

#[test]
fn ieee_insert_normalizes_the_original_array_and_keeps_quiet_nan_bits() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    let nan = f32::from_bits(0x7fc2_0000);
    {
        let mut tx = db.get_transaction()?;
        let mut rows = [
            (1, Some(vec![f32::INFINITY, -2.])),
            (2, Some(vec![f32::MAX, -3.])),
            (3, Some(vec![nan, 1.])),
            (4, Some(vec![3., 4.])),
        ];
        let ptr = rows[0].1.as_ref().unwrap().as_ptr();
        tx.vectors_insert_ieee_net8("v", Some(&mut rows), Some(&p))?;
        assert_eq!(ptr, rows[0].1.as_ref().unwrap().as_ptr());
        let bits = rows.map(|(_, v)| v.unwrap().into_iter().map(f32::to_bits).collect::<Vec<_>>());
        assert_eq!(bits[0], [0xffc0_0000, 0x8000_0000]);
        assert_eq!(bits[1], [0, 0x8000_0000]);
        assert_eq!(bits[2], [nan.to_bits(); 2]);
        assert_eq!(bits[3], [0.6f32.to_bits(), 0.8f32.to_bits()]);
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    let stored = tx.vectors_get_by_external_id::<f32>("v", &[1, 2, 3], true)?;
    assert_eq!(stored[0].1[0].to_bits(), 0xffc0_0000);
    assert_eq!(stored[1].1[1].to_bits(), 0x8000_0000);
    assert!(stored[2].1.iter().all(|v| v.to_bits() == nan.to_bits()));
    assert!(
        tx.vectors_search_similar_net8("v", &mut [1., 0.], 1, Some(&p), true)
            .is_err()
    );
    // Only the historical composer can extend the graph through NaN distances.
    tx.enable_vector_cache_replay_net8::<f32>("v", Some(&p))?;
    tx.vectors_insert_net8("v", Some(&mut [(5, vec![4f32, 3.])]), Some(&p))?;
    assert_eq!(tx.verify_vector_table("v")?.nodes, 5);
    assert!(
        tx.vectors_search_similar_net8("v", &mut [1., 0.], 1, Some(&p), true)?[0]
            .1
            .is_nan()
    );
    tx.rollback();
    assert_eq!(tx.verify_vector_table("v")?.nodes, 4);
    assert!(
        tx.vectors_search_similar("v", &[1f32, 0.], 1, true)
            .is_err()
    );
    Ok(())
}

#[test]
fn ieee_insert_retains_width_and_null_checks_before_publishing() -> Result<()> {
    use dbreeze::utils::FieldError;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let p = single::<f64>();
    tx.vectors_insert_ieee_net8("v", None, Some(&p))?;
    let mut mixed = [
        (1, Some(vec![f64::NEG_INFINITY, -3.])),
        (2, None),
        (3, Some(vec![3., 4.])),
    ];
    let err = tx
        .vectors_insert_ieee_net8("v", Some(&mut mixed), Some(&p))
        .unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    let first = mixed[0].1.as_ref().unwrap();
    assert_eq!(first[0].to_bits(), 0xfff8_0000_0000_0000);
    assert_eq!(first[1].to_bits(), (-0f64).to_bits());
    assert_eq!(mixed[2].1, Some(vec![3., 4.]));
    assert_eq!(tx.count("v")?, 0);
    mixed[1].1 = Some(vec![2.]);
    assert!(
        tx.vectors_insert_ieee_net8("v", Some(&mut mixed), Some(&p))
            .is_err()
    );
    assert_eq!(tx.count("v")?, 0);
    tx.rollback();
    let mut rows = [(4, Some(vec![f64::MAX, -1.]))];
    tx.vectors_insert_ieee_net8("v", Some(&mut rows), Some(&p))?;
    tx.commit()?;
    let hits = tx.vectors_search_similar_net8("v", &mut [1., 0.], 1, Some(&p), true)?;
    assert_eq!(hits, [(4, 1.)]);
    Ok(())
}

#[test]
fn ieee_insert_does_not_weaken_other_writers_or_external_loaders() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut p = single::<f32>();
    for table in ["raw", "quantized", "external"] {
        let mut tx = db.get_transaction()?;
        let mut input = [(1, Some(vec![f32::INFINITY, -3.]))];
        if table == "raw" {
            assert!(
                tx.vectors_insert_nullable_net8(table, Some(&mut input), Some(&p))
                    .is_err()
            );
            assert!(
                tx.vectors_insert(table, &[(1, vec![f32::INFINITY, 0.])])
                    .is_err()
            );
        } else {
            if table == "quantized" {
                p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
                    mode: 1,
                    bit_width: 4,
                    random_seed: 42,
                });
            } else {
                p = single::<f32>();
                p.get_item = Some(std::rc::Rc::new(|_| Ok(Some(vec![1., 0.]))));
            }
            let result = if table == "quantized" {
                tx.vectors_insert_nullable_net8(table, Some(&mut input), Some(&p))
            } else {
                tx.vectors_insert_ieee_net8(table, Some(&mut input), Some(&p))
            };
            assert!(result.is_err());
        }
        assert_eq!(input[0].1, Some(vec![f32::INFINITY, -3.]));
        assert_eq!(tx.count(table)?, 0);
    }
    Ok(())
}

#[test]
fn turbo_quant_nan_preserves_input_aliases_and_strict_reads() -> Result<()> {
    use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
    let db = DBreezeEngine::memory()?;
    for mode in [1, 2] {
        let p = single::<f32>();
        p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
            mode,
            bit_width: 1,
            random_seed: -33,
        });
        let codec = TurboQuantParams {
            mode: if mode == 1 {
                TurboQuantMode::Mse
            } else {
                TurboQuantMode::InnerProduct
            },
            bit_width: 1,
            random_seed: -33,
        };
        let table = if mode == 1 { "mse" } else { "ip" };
        let nan = 0xffc0_0000;
        let mut items = [(1, Some(vec![f32::INFINITY, 1., -2.]))];
        let address = items[0].1.as_ref().unwrap().as_ptr();
        {
            let mut tx = db.get_transaction()?;
            tx.vectors_insert_ieee_net8(table, Some(&mut items), Some(&p))?;
            tx.commit()?;
        }
        let a = items[0].1.as_ref().unwrap();
        assert_eq!(a.as_ptr(), address);
        assert_eq!(
            a.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            if mode == 1 {
                [nan; 3]
            } else {
                [nan, 0, 0x8000_0000]
            }
        );
        let mut tx = db.get_transaction()?;
        let raw = tx
            .select::<_, Vec<u8>>(table, to_index(if mode == 1 { 6 } else { 7 }, &[&1_i64])?)?
            .value()?
            .unwrap();
        assert_eq!(
            raw,
            if mode == 1 {
                vec![3, 0, 1, 0, 0, 192, 255, 0]
            } else {
                vec![3, 0, 1, 0, 0, 192, 255, 0, 0, 192, 255, 0, 7]
            }
        );
        assert!(codec.encode(a).is_err());
        assert!(codec.decode(&raw).is_err());
        assert!(
            tx.vectors_search_similar_net8(table, &mut [1., 0., 0.], 1, Some(&p), true)
                .is_err()
        );
        tx.enable_vector_cache_replay_net8::<f32>(table, Some(&p))?;
        for _ in 0..2 {
            let hits =
                tx.vectors_search_similar_net8(table, &mut [1., 0., 0.], 1, Some(&p), true)?;
            assert_eq!(hits[0].1.to_bits(), nan);
            assert!(
                tx.vectors_search_similar(table, &[1f32, 0., 0.], 1, true)
                    .is_err()
            );
            assert!(
                tx.vectors_get_all::<f32>(table, true)?
                    .next()
                    .unwrap()
                    .is_err()
            );
            let stored = tx
                .vectors_get_by_external_id_net8(table, &[1], Some(&p), true)?
                .next()
                .unwrap()?
                .1
                .unwrap();
            assert!(stored.iter().all(|v| v.to_bits() == nan));
            assert!(
                tx.vectors_get_by_external_id::<f32>(table, &[1], true)
                    .is_err()
            );
        }
    }
    Ok(())
}

#[test]
fn turbo_quant_clr_reader_rejects_bad_nan_payloads() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
        mode: 2,
        bit_width: 1,
        random_seed: 42,
    });
    let mut tx = db.get_transaction()?;
    let mut items = [(1, Some(vec![f32::from_bits(0x7fc2_0000), 1., 2.]))];
    tx.vectors_insert_ieee_net8("v", Some(&mut items), Some(&p))?;
    tx.commit()?;
    let key = to_index(7, &[&1_i64])?;
    let original = tx.select::<_, Vec<u8>>("v", key.clone())?.value()?.unwrap();
    // At dim 3 the zero indices at widths 1 and 3 both fit in one
    // byte. The stored width takes precedence over the table setting.
    let mut wider = original.clone();
    wider[2] = 3;
    tx.insert("v", key.clone(), wider)?;
    assert_eq!(
        tx.vectors_get_all_net8("v", Some(&p), true)?
            .next()
            .unwrap()?
            .1
            .unwrap()[0]
            .to_bits(),
        0x7fc2_0000
    );
    for (offset, mask) in [
        (0, 1),
        (2, 1),
        (2, 9),
        (5, 0x42),
        (7, 1),
        (11, 1),
        (12, 1),
        (12, 128),
    ] {
        let mut bad = original.clone();
        bad[offset] ^= mask;
        tx.insert("v", key.clone(), bad)?;
        assert!(
            tx.vectors_get_all_net8("v", Some(&p), true)?
                .next()
                .unwrap()
                .is_err(),
            "unexpected success with offset {offset}, mask {mask}"
        );
    }
    tx.rollback();
    assert_eq!(
        tx.vectors_get_all_net8("v", Some(&p), true)?
            .next()
            .unwrap()?
            .1
            .unwrap()[0]
            .to_bits(),
        0x7fc2_0000
    );
    Ok(())
}

#[test]
fn clr_stored_nan_competes_with_finite_neighbors_at_the_search_limit() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert(
            "v",
            &[(1, vec![1f32, 0.]), (2, vec![-1., 2.]), (3, vec![0., 1.])],
        )?;
        // DBreeze.Net8 stores two quiet NaNs after normalizing [NaN, 1].
        let raw = 0xffc0_0000u32.to_le_bytes().repeat(2);
        tx.insert("v", to_index(5, &[&1_i64])?, dbreeze::utils::gzip(&raw)?)?;
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    assert!(
        tx.vectors_search_similar_net8("v", &mut [3f32, 4.], 1, None, true)
            .is_err()
    );
    tx.enable_vector_cache_replay_net8::<f32>("v", None)?;
    for (limit, ids) in [(1, &[1][..]), (2, &[1, 3]), (4, &[1, 3, 2])] {
        let hits = tx.vectors_search_similar_net8("v", &mut [3f32, 4.], limit, None, true)?;
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), ids);
        assert_eq!(hits[0].1.to_bits(), 0xffc0_0000);
        if limit > 1 {
            assert_eq!(hits[1].1.to_bits(), 0x3e4c_cccc);
        }
    }
    assert!(
        tx.vectors_search_similar("v", &[3f32, 4.], 2, true)
            .is_err()
    );
    // The structural check visits links and IDs without decoding coordinates.
    assert_eq!(tx.verify_vector_table("v")?.nodes, 3);
    Ok(())
}

#[test]
fn clr_point_normalized_from_infinity_keeps_nan_and_negative_zero() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("v", &[(1, vec![0f64, 1.])])?;
    let raw = [
        0xfff8_0000_0000_0000u64.to_le_bytes(),
        (-0f64).to_le_bytes(),
    ]
    .concat();
    tx.insert("v", to_index(5, &[&1_i64])?, dbreeze::utils::gzip(&raw)?)?;
    tx.commit()?;
    assert!(
        tx.vectors_search_similar_net8("v", &mut [3f64, 4.], 1, None, true)
            .is_err()
    );
    tx.enable_vector_cache_replay_net8::<f64>("v", None)?;
    let hits = tx.vectors_search_similar_net8("v", &mut [3f64, 4.], 1, None, true)?;
    assert_eq!(hits[0].1.to_bits(), 0xfff8_0000_0000_0000);
    let point = tx.vectors_get_by_external_id::<f64>("v", &[1], true)?;
    assert_eq!(point[0].1[1].to_bits(), (-0f64).to_bits());
    assert!(
        tx.vectors_search_similar("v", &[3f64, 4.], 1, true)
            .is_err()
    );
    Ok(())
}

#[test]
fn clr_nonfinite_query_does_not_relax_writes_or_native_search() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("v", &[(1, vec![1f64, 0.])])?;
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let mut q = [bad, -3.0];
        let mut point = [(2, q.to_vec())];
        assert!(tx.vectors_insert_net8("v", Some(&mut point), None).is_err());
        assert!(tx.vectors_search_similar("v", &q, 1, true).is_err());
        let err = tx
            .vectors_search_similar_net8("v", &mut q, 1, None, true)
            .unwrap_err();
        use dbreeze::utils::FieldError;
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        assert_eq!(q.map(f64::to_bits), [bad.to_bits(), (-3f64).to_bits()]);
    }
    assert_eq!(
        tx.vectors_search_similar("v", &[1f64, 0.], 2, true)?,
        [(1, 0.)]
    );
    Ok(())
}

#[test]
fn historical_replay_clr_infinite_tail_only_affects_the_norm() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("v", &[(1, vec![1f32, 0.])])?;
    tx.enable_vector_cache_replay_net8::<f32>("v", None)?;
    let mut q = [3f32, -4., f32::INFINITY];
    let hits = tx
        .vectors_search_similar_iter_net8("v", &mut q, 1, None, true)
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(hits, [(1, 1.)]);
    assert_eq!(q.map(f32::to_bits), [0, (-0f32).to_bits(), 0xffc0_0000]);
    let mut q = [3f32, -4., f32::NAN];
    assert!(
        tx.vectors_search_similar_net8("v", &mut q, 1, None, true)?[0]
            .1
            .is_nan()
    );
    assert!(q.iter().all(|x| x.is_nan()));
    Ok(())
}

#[test]
fn historical_replay_clr_nan_distances_match_the_tie_order_across_buckets() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = Net8VectorTableParameters::<f32> {
        bucket_size: 3,
        ..single()
    };
    {
        let mut tx = db.get_transaction()?;
        let mut points = (1..=6)
            .map(|id| (id, vec![(id - 3) as f32, (4 - id) as f32]))
            .collect::<Vec<_>>();
        tx.vectors_insert_net8("v", Some(&mut points), Some(&p))?;
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    tx.enable_vector_cache_replay_net8::<f32>("v", Some(&p))?;
    for k in [1, 3, 7] {
        let hits = tx.vectors_search_similar_net8("v", &mut [0., f32::NAN], k, Some(&p), true)?;
        assert!(hits.iter().all(|h| h.1.is_nan()));
        assert_eq!(
            hits.iter().map(|h| h.0).collect::<Vec<_>>(),
            (1..=i64::from(k.min(6))).collect::<Vec<_>>()
        );
    }
    Ok(())
}

#[test]
fn clr_deleted_entry_is_filtered_even_after_a_warm_search() -> Result<()> {
    for warm in [false, true] {
        let db = DBreezeEngine::memory()?;
        let p = single::<f32>();
        {
            let mut t = db.get_transaction()?;
            t.vectors_insert_net8(
                "v",
                Some(&mut [(1, vec![1., 0.]), (2, vec![0., 1.])]),
                Some(&p),
            )?;
            t.commit()?;
        }
        let mut t = db.get_transaction()?;
        if warm {
            t.vectors_search_similar_net8("v", &mut [1., 0.], 10, Some(&p), true)?;
        }
        t.vectors_remove_net8("v", Some(&[1, 1]), Some(&p))?;
        let hits = t.vectors_search_similar_net8("v", &mut [1., 0.], 10, Some(&p), true)?;
        assert_eq!(hits, [(2, 1.)]);
        assert_eq!(
            t.vectors_search_similar("v", &[1f32, 0.], 10, true)?,
            [(2, 1.)]
        );
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 1);
        t.commit()?;
        drop(t);
        let mut fresh = db.get_transaction()?;
        assert_eq!(
            fresh.vectors_search_similar_net8("v", &mut [1., 0.], 10, Some(&p), true)?,
            [(2, 1.)]
        );
    }
    Ok(())
}

#[test]
fn captured_quantizer_preserves_mse_buffers_and_tracks_mutations() -> Result<()> {
    use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let mut p = single::<f32>();
    let original = p.turbo_quant.take().unwrap();
    original.set(Net8TurboQuantParams {
        mode: 1,
        bit_width: 3,
        random_seed: 42,
    });
    p.turbo_quant = Some(original.clone());
    t.vectors_count_net8("v", Some(&p), false)?;
    p.turbo_quant = None;
    original.set(Net8TurboQuantParams {
        mode: 1,
        bit_width: 6,
        random_seed: -15,
    });
    let mut points = [(1, vec![3f32, 4., 0., 0.])];
    let ptr = points[0].1.as_ptr();
    t.vectors_insert_net8("v", Some(&mut points), Some(&p))?;
    assert_eq!(ptr, points[0].1.as_ptr());
    let codec = TurboQuantParams {
        mode: TurboQuantMode::Mse,
        bit_width: 6,
        random_seed: -15,
    };
    let bytes = codec.encode(&[0.6, 0.8, 0., 0.])?;
    assert_eq!(points[0].1, [3., 4., 0., 0.]);
    assert_eq!(
        t.vectors_get_by_external_id_net8("v", &[1], Some(&p), true)?
            .next()
            .unwrap()?
            .1,
        Some(codec.decode(&bytes)?)
    );
    assert_eq!(
        t.select::<_, Vec<u8>>("v", to_index(6, &[&1_i64])?)?
            .value()?,
        Some(bytes)
    );
    let mut q = [3f32, 4., 0., 0.];
    t.vectors_search_similar_net8("v", &mut q, 10, Some(&p), true)?;
    assert_eq!(q, [3., 4., 0., 0.]);
    Ok(())
}

#[test]
fn missing_inline_coordinates_keep_the_clr_worker_cause() -> Result<()> {
    use dbreeze::{utils::FieldError, vector::Net8MissingCoordinates};
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.vectors_insert("v", &[(42i64, vec![1f32, 0.])])?;
    t.commit()?;
    assert!(t.remove_key("v", to_index(5, &[&42i64])?)?);
    t.commit()?;
    let errors = [
        (
            t.vectors_search_similar_net8("v", &mut [1f32, 0.], 10, None, true)
                .unwrap_err(),
            FieldError::NullReference,
        ),
        (
            t.vectors_search_similar_net8("v", &mut [1f64, 0.], 10, None, false)
                .unwrap_err(),
            FieldError::ArgumentNull,
        ),
    ];
    for (error, inner) in errors {
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(
            error
                .get_ref()
                .and_then(|e| e.downcast_ref::<Net8MissingCoordinates>()),
            Some(&Net8MissingCoordinates {
                external_id: 42,
                inner
            })
        );
    }
    Ok(())
}

#[test]
fn net8_writes_preserve_excess_deletions_and_bound_the_encoded_counter() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    let key = to_index(3, &[&0i32])?;
    {
        let mut t = db.get_transaction()?;
        t.vectors_insert("v", &[(1, vec![1f32, 0.])])?;
        t.commit()?;
        // Equivalent to a rolled-back removal followed by an empty commit.
        t.insert("v", key.clone(), vec![0u8, 0, 2, 2])?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        assert!(t.vectors_remove("v", &[1]).is_err());
        t.rollback();
        t.vectors_remove_net8("v", Some(&[1, 1]), Some(&p))?;
        t.commit()?;
        assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, -1);
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 2);
    }
    {
        let mut t = db.get_transaction()?;
        assert!(t.vectors_insert("v", &[(1, vec![0f32, 1.])]).is_err());
        t.rollback();
        t.vectors_insert_net8("v", Some(&mut [(1, vec![0., 1.])]), Some(&p))?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 0);
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 2);
        assert_eq!(
            t.vectors_get_all_net8("v", Some(&p), true)?
                .collect::<Result<Vec<_>>>()?,
            [(1, Some(vec![0., 1.]))]
        );
        assert!(t.verify_vector_table("v").is_err());
        // ZigZag-encoded Int32.MaxValue in the deletion field.
        t.insert(
            "v",
            key.clone(),
            vec![0u8, 0, 4, 0xfe, 0xff, 0xff, 0xff, 0x0f],
        )?;
        t.commit()?;
    }
    let mut t = db.get_transaction()?;
    assert_eq!(
        t.vectors_count_net8("v", Some(&p), true)?,
        i64::from(i32::MAX)
    );
    assert!(t.vectors_remove_net8("v", Some(&[1]), Some(&p)).is_err());
    t.rollback();
    assert_eq!(t.vectors_get_all_net8("v", Some(&p), true)?.count(), 1);
    Ok(())
}

#[test]
fn signed_counts_can_read_excess_deletions_without_accepting_invalid_entry_points() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    let key = to_index(3, &[&0i32])?;
    {
        let mut t = db.get_transaction()?;
        t.vectors_insert_net8("v", Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
        t.commit()?;
        t.vectors_remove_net8("v", Some(&[1]), Some(&p))?;
        t.commit()?;
        t.insert("v", key.clone(), vec![0u8, 0, 2, 4])?;
        t.commit()?;
    }
    {
        let mut t = db.get_transaction()?;
        assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, -1);
        assert!(
            t.vectors_search_similar_net8("v", &mut [1., 0.], 10, Some(&p), true)?
                .is_empty()
        );
        assert_eq!(
            t.vectors_search_similar_net8("v", &mut [1., 0.], 10, Some(&p), false)?,
            [(1, 0.)]
        );
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 2);
        assert_eq!(t.vectors_get_all_net8("v", Some(&p), true)?.count(), 0);
        assert!(t.vectors_count("v", false).is_err());
        assert!(t.verify_vector_table("v").is_err());
        t.insert("v", key, vec![0u8, 2, 2, 4])?;
        t.commit()?;
    }
    assert!(
        db.get_transaction()?
            .vectors_count_net8("v", Some(&p), false)
            .is_err()
    );
    Ok(())
}

#[test]
fn vector_cache_replay_distinguishes_saved_links_from_the_live_entry() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for (name, replay) in [("default", false), ("replay", true)] {
        let query = |tx: &mut Transaction<'_>| -> Result<Vec<_>> {
            Ok(tx
                .vectors_search_similar_net8(name, &mut [0., 1.], 10, Some(&p), true)?
                .into_iter()
                .map(|(id, _)| id)
                .collect())
        };
        let mut t = db.get_transaction()?;
        if replay {
            t.enable_vector_cache_replay_net8(name, Some(&p))?;
        }
        t.vectors_insert_net8(name, Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
        t.commit()?;
        t.vectors_insert_net8(name, Some(&mut [(2, vec![0., 1.])]), Some(&p))?;
        t.commit()?;
        assert_eq!(query(&mut t)?, [2, 1]);
        drop(t);
        let mut fresh = db.get_transaction()?;
        assert_eq!(fresh.vectors_count(name, false)?, 2);
        assert_eq!(
            fresh.vectors_get_by_external_id::<f32>(name, &[2], true)?,
            [(2, vec![0., 1.])]
        );
        assert_eq!(
            query(&mut fresh)?,
            if replay { vec![1] } else { vec![2, 1] }
        );
    }
    Ok(())
}

#[test]
fn vector_replay_keeps_cancelled_graph_rows_private_until_commit() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    let mut t = db.get_transaction()?;
    t.synchronize_tables(&["graph", "control", "other"])?;
    t.enable_vector_cache_replay_net8("graph", Some(&p))?;
    for name in ["graph", "control"] {
        t.vectors_insert_net8(name, Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
    }
    t.insert("other", 1, "discard")?;
    t.rollback_net8()?;
    assert_eq!(t.count("graph")?, 0);
    assert_eq!(t.vectors_count("graph", false)?, 0);
    assert_eq!(t.vectors_count_net8("graph", Some(&p), false)?, 1);
    assert_eq!(t.vectors_get_all_net8("graph", Some(&p), true)?.count(), 0);
    t.commit()?;
    drop(t);
    let mut r = db.get_transaction()?;
    assert_eq!(r.count("other")?, 0);
    assert_eq!(r.count("control")?, 0);
    assert_eq!(r.count("graph")?, 2);
    assert_eq!(r.vectors_count_net8("graph", Some(&p), false)?, 1);
    assert_eq!(r.vectors_get_all_net8("graph", Some(&p), true)?.count(), 0);
    for key in [to_index(2, &[&0_i32, &0_i32])?, to_index(3, &[&0_i32])?] {
        assert!(r.select::<_, Vec<u8>>("graph", key)?.exists());
    }
    for prefix in 4..=7 {
        assert!(
            !r.select::<_, Vec<u8>>("graph", to_index(prefix, &[&1_i64])?)?
                .exists()
        );
    }
    Ok(())
}

#[test]
fn vector_replay_expires_replaced_coordinates_at_search_flush() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    let mut seed = db.get_transaction()?;
    seed.vectors_insert_net8("v", Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
    seed.commit()?;
    drop(seed);
    let mut t = db.get_transaction()?;
    t.enable_vector_cache_replay_net8("v", Some(&p))?;
    t.vectors_insert_net8("v", Some(&mut [(1, vec![0., 1.])]), Some(&p))?;
    t.rollback_net8()?;
    for (point, distance) in [(vec![0., 1.], 0.), (vec![1., 0.], 1.)] {
        let rows = t
            .vectors_get_all_net8("v", Some(&p), false)?
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(rows, [(1, Some(point))]);
        let hits = t.vectors_search_similar_net8("v", &mut [0., 1.], 10, Some(&p), false)?;
        assert_eq!(hits, [(1, distance), (1, distance)]);
    }
    t.rollback();
    drop(t);
    let mut r = db.get_transaction()?;
    assert_eq!(
        r.vectors_search_similar_net8("v", &mut [0., 1.], 10, Some(&p), false)?,
        [(1, 1.)]
    );
    Ok(())
}

#[test]
fn vector_replay_keeps_flushed_entry_links_private_after_rollback() -> Result<()> {
    use dbreeze::vector::Net8MissingVectorNode;
    let db = DBreezeEngine::memory()?;
    let p = single::<f64>();
    let mut seed = db.get_transaction()?;
    seed.vectors_insert_net8("v", Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
    seed.commit()?;
    drop(seed);
    let mut t = db.get_transaction()?;
    t.enable_vector_cache_replay_net8("v", Some(&p))?;
    t.vectors_insert_net8("v", Some(&mut [(1, vec![0., 1.])]), Some(&p))?;
    assert_eq!(
        t.vectors_search_similar_net8("v", &mut [0., 1.], 10, Some(&p), false)?,
        [(1, 0.), (1, 0.)]
    );
    t.rollback_net8()?;
    for _ in 0..2 {
        let err = t
            .vectors_search_similar_net8("v", &mut [0., 1.], 10, Some(&p), false)
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(
            err.get_ref().and_then(|e| e.downcast_ref()),
            Some(&Net8MissingVectorNode {
                bucket: 0,
                index: 1
            })
        );
        assert_eq!(
            t.vectors_search_similar("v", &[0_f64, 1.], 10, false)?,
            [(1, 1.)]
        );
    }
    t.commit()?;
    drop(t);
    let mut r = db.get_transaction()?;
    assert_eq!(
        r.vectors_search_similar_net8("v", &mut [0., 1.], 10, Some(&p), false)?,
        [(1, 1.)]
    );
    Ok(())
}

#[test]
fn vector_replay_after_delete_retains_the_counter_without_the_node_flag() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f64>();
    let mut t = db.get_transaction()?;
    t.vectors_insert_net8("v", Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
    t.commit()?;
    drop(t);
    let mut t = db.get_transaction()?;
    t.enable_vector_cache_replay_net8("v", Some(&p))?;
    t.vectors_remove_net8("v", Some(&[1]), Some(&p))?;
    t.rollback_net8()?;
    assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 0);
    assert_eq!(t.vectors_get_all_net8("v", Some(&p), true)?.count(), 1);
    assert_eq!(t.vectors_count("v", false)?, 1);
    t.vectors_remove_net8("v", Some(&[1]), Some(&p))?;
    t.commit()?;
    drop(t);
    let mut r = db.get_transaction()?;
    assert_eq!(r.vectors_count_net8("v", Some(&p), false)?, -1);
    assert_eq!(r.vectors_count_net8("v", Some(&p), true)?, 2);
    assert!(r.vectors_count("v", false).is_err());
    assert!(r.verify_vector_table("v").is_err());
    Ok(())
}

#[test]
fn vector_replay_cannot_survive_native_rollback_or_drop() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    for action in 0..4 {
        let name = format!("v{action}");
        let mut t = db.get_transaction()?;
        t.enable_vector_cache_replay_net8(&name, Some(&p))?;
        t.vectors_insert_net8(&name, Some(&mut [(42, vec![0., 1.])]), Some(&p))?;
        if action != 0 {
            t.rollback_net8()?;
        }
        if action == 3 {
            t.vectors_insert_net8(&name, Some(&mut [(51, vec![0., 1.])]), Some(&p))?;
        }
        if action != 2 {
            t.rollback();
            t.commit()?;
        }
        drop(t);
        let mut r = db.get_transaction()?;
        assert_eq!(r.count(&name)?, 0);
        assert_eq!(r.vectors_count_net8(&name, Some(&p), false)?, 0);
    }
    Ok(())
}

#[test]
fn clr_counters_reset_on_rollback_without_writing_back_deleted_nodes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    {
        let mut t = db.get_transaction()?;
        t.vectors_insert_net8(
            "v",
            Some(&mut [(i64::MIN, vec![1., 0.]), (i64::MAX, vec![0., 1.])]),
            Some(&p),
        )?;
        t.commit()?;
        t.vectors_remove_net8("v", Some(&[i64::MAX, i64::MAX, 42]), Some(&p))?;
        t.rollback_net8()?;
        t.rollback();
        assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 2);
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 0);
        assert_eq!(t.vectors_count("v", false)?, 2);
        assert_eq!(t.vectors_count("v", true)?, 0);
        // Initializing a second Composer after rollback sees the stored counts.
        assert_eq!(t.vectors_count_net8::<f64>("v", None, false)?, 2);
        t.commit()?;
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 0);
    }
    let mut t = db.get_transaction()?;
    assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 0);
    let stats = t.verify_vector_table("v")?;
    assert_eq!((stats.nodes, stats.deleted, stats.ids), (2, 0, 2));
    Ok(())
}

#[test]
fn clr_counts_follow_replacements_and_share_metadata_per_table() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let mut p = single::<f64>();
    p.bucket_size = 1;
    t.vectors_remove_net8::<f32>("v", None, None)?;
    t.vectors_insert_net8("v", Some(&mut [(7, vec![1., 0.])]), Some(&p))?;
    t.commit()?;
    t.vectors_insert_net8("v", Some(&mut [(7, vec![0., 1.])]), Some(&p))?;
    t.vectors_remove_net8("v", Some(&[7, 7]), Some(&p))?;
    t.vectors_insert_net8("v", Some(&mut [(7, vec![1., 0.])]), Some(&p))?;
    assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 1);
    assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 2);
    assert_eq!(t.vectors_count_net8::<f32>("v", None, false)?, 1);
    assert_eq!(t.vectors_count_net8::<f32>("v", None, true)?, 2);
    assert_eq!(t.vectors_count_net8("other", Some(&p), true)?, 0);
    t.rollback();
    assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 0);
    assert_eq!(t.verify_vector_table("v")?.deleted, 0);
    Ok(())
}

#[test]
fn historical_replay_repeated_mse_quantizes_the_last_array_for_every_occurrence() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<f32>();
    p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
        mode: 1,
        bit_width: 1,
        random_seed: 42,
    });
    let mut tx = db.get_transaction()?;
    tx.enable_vector_cache_replay_net8::<f32>("v", Some(&p))?;
    let mut points = [(2, vec![1., 2.]), (3, vec![2., 1.]), (3, vec![3., 0.])];
    tx.vectors_insert_repeated_net8("v", &mut points, Some(&p))?;
    assert_eq!(points[1].1, [2. / 5f32.sqrt(), 1. / 5f32.sqrt()]);
    tx.commit()?;
    let key = to_index(6, &[&3i64])?;
    let bytes = tx.select::<_, Vec<u8>>("v", key)?.value()?.unwrap();
    assert_eq!(bytes, [2, 0, 1, 0x2b, 0x42, 0x4c, 0x3f, 0]);
    Ok(())
}

#[test]
fn repeated_ids_use_the_last_position_across_composer_batches() -> Result<()> {
    check_repeated_ids::<f32>()?;
    check_repeated_ids::<f64>()
}

fn check_repeated_ids<T: dbreeze::vector::Component + Sync + PartialEq + std::fmt::Debug>()
-> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = single::<T>();
    let [zero, one, three, four] = [0., 1., 3., 4.].map(T::from_f64);
    for n in [2, 3, 1000, 1001] {
        let table = format!("t{n}");
        let mut points = (1..=n)
            .map(|i| {
                if i == n {
                    (1, vec![zero, four])
                } else {
                    (i, vec![three, zero])
                }
            })
            .collect::<Vec<_>>();
        let mut tx = db.get_transaction()?;
        tx.vectors_insert_repeated_net8(&table, &mut points, Some(&p))?;
        assert_eq!(points[0].1, [three, zero]);
        assert_eq!(points.last().unwrap().1, [zero, four]);
        assert_eq!(tx.vectors_count_net8(&table, Some(&p), false)?, n - 1);
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.vectors_count_net8(&table, Some(&p), true)?, 0);
        let rows = tx
            .vectors_get_all_net8(&table, Some(&p), true)?
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(rows.len(), n as usize - 1);
        assert_eq!(rows[0], (1, Some(vec![zero, one])));
        if n < 4 {
            let hits =
                tx.vectors_search_similar_net8(&table, &mut [zero, one], 10, Some(&p), true)?;
            assert_eq!(hits.len(), n as usize - 1);
            assert_eq!(hits[0], (1, zero));
            if n == 3 {
                assert_eq!(hits[1], (2, one));
            }
        }
    }
    Ok(())
}

#[test]
fn native_mutations_refresh_bound_counts_and_rejected_batches_leave_them_intact() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let p = single::<f32>();
    t.bind_vector_table_net8("v", Some(&p))?;
    t.vectors_insert("v", &[(1, vec![1f32, 0.])])?;
    assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 1);
    let mut duplicates = [(2, vec![1.]), (2, vec![0., 1.])];
    assert!(
        t.vectors_insert_net8("v", Some(&mut duplicates), Some(&p))
            .is_err()
    );
    assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 1);
    t.vectors_remove("v", &[1])?;
    assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 1);
    assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 0);
    Ok(())
}

#[test]
fn clr_reads_use_existing_buckets_and_retain_the_original_write_constraint() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert("v", &[(1, vec![1f32, 0.]), (2, vec![0., 1.])])?;
        tx.vectors_remove("v", &[2])?;
        tx.commit()?;
    }
    for size in [i32::MIN, -1, 0] {
        let mut tx = db.get_transaction()?;
        let mut p = single::<f32>();
        p.bucket_size = size;
        let mut query = [3., 4.];
        let hits = tx.vectors_search_similar_net8("v", &mut query, 2, Some(&p), true)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 1);
        assert_eq!(query, [3., 4.]);
        let ids = tx
            .vectors_get_by_external_id_iter_net8("v", &[2, 1, 3, 2], Some(&p), false)
            .map(|r| r.map(|pair| pair.0))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(ids, [2, 1, 2]);
        let all = tx
            .vectors_get_all_iter_net8("v", Some(&p), true)
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(all, [(1, Some(vec![1., 0.]))]);
        let mut next = [(3, vec![3f32, 4.])];
        assert!(
            tx.vectors_insert_net8("v", Some(&mut next), Some(&single()))
                .is_err()
        );
        assert_eq!(next[0].1, [3., 4.]);
        assert_eq!(tx.verify_vector_table("v")?.nodes, 2);
    }
    Ok(())
}

#[test]
fn clr_empty_read_keeps_the_native_bucket_capacity() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.set_vector_table_parameters(
        "v",
        VectorTableParameters {
            bucket_size: 1,
            ..one()
        },
    )?;
    let mut p = single::<f64>();
    p.bucket_size = 0;
    assert!(
        tx.vectors_get_all_net8("v", Some(&p), false)?
            .next()
            .is_none()
    );
    // Capacity is checked between batches, even when it is one.
    tx.vectors_insert("v", &[(1, vec![1f64, 0.])])?;
    tx.vectors_insert("v", &[(2, vec![0f64, 1.])])?;
    assert_eq!(buckets(&tx)?, 2);
    assert_eq!(
        tx.vectors_search_similar_net8("v", &mut [1., 0.], 2, Some(&p), true)?
            .len(),
        2
    );
    Ok(())
}

#[test]
fn metadata_accepts_unusable_coordinate_options_but_cannot_enable_unsafe_writes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut t = db.get_transaction()?;
        t.vectors_insert("v", &[(1, vec![1f32, 0.]), (2, vec![0., 1.])])?;
        t.commit()?;
    }
    for (size, mode, width) in [
        (0, 0, 0),
        (i32::MIN, 2, 4),
        (1, 3, 4),
        (1, 1, 9),
        (1, 2, i32::MAX),
    ] {
        let mut t = db.get_transaction()?;
        let mut p = single::<f32>();
        p.bucket_size = size;
        p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
            mode,
            bit_width: width,
            random_seed: 42,
        });
        assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, 2);
        t.vectors_remove_net8::<f32>("v", Some(&[1, 1, 9]), None)?;
        assert_eq!(t.vectors_count_net8::<f32>("v", None, true)?, 1);
        let mut point = [(3, vec![3f32, 4.])];
        // The metadata call captured the first settings, including the bad value.
        assert!(
            t.vectors_insert_net8("v", Some(&mut point), Some(&single()))
                .is_err()
        );
        assert_eq!(point[0].1, [3., 4.]);
        assert_eq!(t.verify_vector_table("v")?.nodes, 2);
        t.rollback();
        assert_eq!(t.vectors_count("v", true)?, 0);
    }
    Ok(())
}

#[test]
fn metadata_captures_a_live_codebook_reference_and_rejects_null_only_for_single() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let mut d = single::<f64>();
    d.turbo_quant = None;
    assert_eq!(t.vectors_count_net8("v", Some(&d), false)?, 0);
    let mut f = single::<f32>();
    let settings = f.turbo_quant.take().unwrap();
    assert!(t.vectors_count_net8("v", Some(&f), false).is_err());
    assert!(t.vectors_remove_net8("v", None, Some(&f)).is_err());
    settings.set(Net8TurboQuantParams {
        mode: 1,
        bit_width: 9,
        random_seed: 42,
    });
    f.turbo_quant = Some(settings.clone());
    t.vectors_remove_net8("v", None, Some(&f))?;
    settings.set(Net8TurboQuantParams {
        bit_width: 4,
        ..settings.get()
    });
    let mut points = [(1, vec![3f32, 4.])];
    t.vectors_insert_net8("v", Some(&mut points), None)?;
    assert_eq!(t.vectors_count_net8::<f32>("v", None, false)?, 1);
    assert_eq!(t.vectors_count_net8::<f64>("v", None, false)?, 1);
    assert!(
        t.select::<Vec<u8>, Vec<u8>>("v", to_index(6, &[&1i64])?)?
            .exists()
    );
    Ok(())
}

#[test]
fn second_composer_sees_current_bucket_counts() -> Result<()> {
    for action in [
        "insert", "get", "search", "remove", "commit", "rollback", "second", "reset",
    ] {
        let db = DBreezeEngine::memory()?;
        let p = single::<f32>();
        let mut t = db.get_transaction()?;
        t.vectors_insert_net8("v", Some(&mut [(1, vec![1., 0.])]), Some(&p))?;
        t.commit()?;
        t.vectors_insert_net8(
            "v",
            Some(&mut [(1, vec![0., 1.]), (2, vec![1., 0.])]),
            Some(&p),
        )?;
        let expected = match action {
            "get" => {
                assert!(
                    t.vectors_get_by_external_id_net8("v", &[2], Some(&p), true)?
                        .next()
                        .transpose()?
                        .is_some()
                );
                (2, 1)
            }
            "search" => {
                let mut q = [1., 0.];
                let mut hits = t.vectors_search_similar_iter_net8("v", &mut q, 2, Some(&p), true);
                assert!(hits.next().transpose()?.is_some());
                (2, 1)
            }
            "remove" => {
                t.vectors_remove_net8("v", Some(&[]), Some(&p))?;
                (2, 1)
            }
            "commit" => {
                t.commit()?;
                (2, 1)
            }
            "rollback" => {
                t.rollback();
                (1, 0)
            }
            "second" | "reset" => {
                t.vectors_remove_net8("v", None, Some(&p))?;
                t.vectors_insert_net8("v", Some(&mut [(3, vec![1., 1.])]), Some(&p))?;
                if action == "reset" {
                    t.rollback();
                    (1, 0)
                } else {
                    (3, 1)
                }
            }
            _ => (2, 1),
        };
        assert_eq!(
            (
                t.vectors_count_net8::<f64>("v", None, false)?,
                t.vectors_count_net8::<f64>("v", None, true)?
            ),
            expected,
            "{action}"
        );
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, expected.1);
        assert_eq!(t.vectors_count_net8("v", Some(&p), false)?, expected.0);
    }
    Ok(())
}

#[test]
fn replacement_cannot_validate_an_address_by_allocating_its_target() -> Result<()> {
    for size in [1, 2, 32] {
        for native in [true, false] {
            let db = DBreezeEngine::memory()?;
            let mut t = db.get_transaction()?;
            let mut p = single::<f32>();
            p.bucket_size = size;
            for id in 1..=4 {
                t.vectors_insert_net8("v", Some(&mut [(id, vec![1., id as f32])]), Some(&p))?;
            }
            t.commit()?;
            let bad = to_index(2, &[&(4 / size), &(4 % size)])?;
            t.insert("v", to_index(4, &[&6_i64])?, bad[1..].to_vec())?;
            let mut values = [(6, vec![1_f32, 6.])];
            let error = if native {
                t.vectors_insert("v", &values)
            } else {
                t.vectors_insert_net8("v", Some(&mut values), Some(&p))
            }
            .unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            assert!(!t.select::<_, Vec<u8>>("v", bad)?.exists());
            assert!(t.commit().is_err());
            t.rollback();
            let stats = t.verify_vector_table("v")?;
            assert_eq!((stats.nodes, stats.deleted, stats.ids), (4, 0, 4));
        }
    }
    Ok(())
}

#[test]
fn sparse_metadata_preserves_bucket_addresses_on_append() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut p = single::<f32>();
    p.bucket_size = 1;
    let mut t = db.get_transaction()?;
    for id in 1..=3 {
        t.vectors_insert_net8("v", Some(&mut [(id, vec![1., 0.])]), Some(&p))?;
    }
    t.commit()?;
    for key in [
        to_index(2, &[&1_i32, &0_i32])?,
        to_index(3, &[&1_i32])?,
        to_index(4, &[&2_i64])?,
        to_index(5, &[&2_i64])?,
    ] {
        assert!(t.remove_key("v", key)?);
    }
    t.commit()?;
    drop(t);
    let mut t = db.get_transaction()?;
    assert_eq!(t.vectors_count_net8::<f64>("v", None, false)?, 2);
    t.vectors_insert_net8("v", Some(&mut [(4, vec![0., 1.])]), Some(&p))?;
    t.vectors_remove_net8::<f64>("v", Some(&[3]), None)?;
    t.commit()?;
    drop(t);
    let t = db.get_transaction()?;
    let stats = t.verify_vector_table("v")?;
    assert_eq!((stats.buckets, stats.nodes, stats.deleted), (3, 3, 1));
    let address = t
        .select::<_, Vec<u8>>("v", to_index(4, &[&4_i64])?)?
        .value()?
        .unwrap();
    assert_eq!(address, &to_index(2, &[&3_i32, &0_i32])?[1..]);
    Ok(())
}

#[test]
fn metadata_switches_loaders_and_rollback_releases_both_bindings() -> Result<()> {
    use std::rc::Rc;
    let db = DBreezeEngine::memory()?;
    let mut f = single::<f32>();
    let mut d = single::<f64>();
    f.get_item = Some(Rc::new(|id| {
        Ok(Some(if id == 1 { vec![1., 0.] } else { vec![0., 1.] }))
    }));
    d.get_item = Some(Rc::new(|id| {
        Ok(Some(if id == 1 { vec![1., 0.] } else { vec![0., 1.] }))
    }));
    let mut t = db.get_transaction()?;
    t.vectors_insert_net8(
        "v",
        Some(&mut [(1, vec![1., 0.]), (2, vec![0., 1.])]),
        Some(&f),
    )?;
    t.commit()?;
    drop(t);
    let mut t = db.get_transaction()?;
    assert_eq!(t.vectors_count_net8("v", Some(&d), false)?, 2);
    assert_eq!(
        t.vectors_search_similar_net8("v", &mut [1., 0.], 1, Some(&f), true)?[0].0,
        1
    );
    assert_eq!(
        t.vectors_search_similar_net8("v", &mut [0., 1.], 1, Some(&d), true)?[0].0,
        2
    );
    t.vectors_remove_net8("v", Some(&[1]), Some(&f))?;
    f.get_item = Some(Rc::new(|_| panic!("replaced bound loader")));
    t.vectors_insert_net8("v", Some(&mut [(3, vec![0., 1.])]), Some(&f))?;
    assert_eq!(t.vectors_count_net8("v", Some(&d), true)?, 1);
    t.commit()?;
    assert!(t.vectors_get_all_net8("v", Some(&d), true).is_err());
    t.rollback();
    assert_eq!(
        t.vectors_get_all_net8("v", Some(&d), true)?
            .map(|e| e.map(|(id, _)| id))
            .collect::<Result<Vec<_>>>()?,
        [2, 3]
    );
    t.rollback();
    let mut invalid = single::<f32>();
    invalid.bucket_size = 0;
    assert_eq!(t.vectors_count_net8("v", Some(&invalid), false)?, 2);
    assert!(
        t.vectors_insert_net8("v", Some(&mut [(4, vec![3., 4.])]), Some(&f))
            .is_err()
    );
    t.rollback_net8()?;
    f.get_item = Some(Rc::new(|_| Ok(Some(vec![0., 1.]))));
    t.vectors_insert_net8("v", Some(&mut [(4, vec![3., 4.])]), Some(&f))?;
    assert_eq!(t.vectors_count_net8("v", Some(&d), false)?, 3);
    Ok(())
}

#[test]
fn count_accepts_sparse_bucket_numbers_and_reloads_after_rollback() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut p = single::<f32>();
    p.bucket_size = 1;
    {
        let mut t = db.get_transaction()?;
        for id in 1..=4 {
            t.vectors_insert_net8("v", Some(&mut [(id, vec![1., 0.])]), Some(&p))?;
        }
        t.vectors_remove_net8("v", Some(&[2, 4]), Some(&p))?;
        t.commit()?;
    }
    for mask in 0u8..16 {
        let mut t = db.get_transaction()?;
        for i in 0i32..4 {
            if mask & (1 << i) != 0 {
                assert!(t.remove_key("v", to_index(3, &[&i])?)?);
            }
        }
        for deleted in [false, true] {
            let expected = ((!mask) & if deleted { 0b1010 } else { 0b0101 }).count_ones();
            assert_eq!(t.vectors_count("v", deleted)?, u64::from(expected));
            assert_eq!(
                t.vectors_count_net8("v", Some(&p), deleted)?,
                i64::from(expected)
            );
        }
        t.rollback();
        assert_eq!(t.vectors_count("v", false)?, 2);
        assert_eq!(t.vectors_count_net8("v", Some(&p), true)?, 2);
        t.verify_vector_table("v")?;
    }
    Ok(())
}

#[test]
fn signed_parameters_reject_unreadable_graphs_before_writing() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for (size, mode, bits) in [
        (0, 0, 1),
        (-1, 1, 1),
        (1, 3, 4),
        (1, -1, 1),
        (1, 1, 9),
        (1, 2, 10),
        (1, 2, i32::MAX),
    ] {
        let mut t = db.get_transaction()?;
        let mut p = single::<f32>();
        p.bucket_size = size;
        p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
            mode,
            bit_width: bits,
            random_seed: 0,
        });
        assert!(
            t.vectors_insert_net8("v", Some(&mut [(1, vec![3., 4.])]), Some(&p))
                .is_err()
        );
        assert_eq!(t.count("v")?, 0);
        // A failed binding must not capture the invalid options.
        assert_eq!(t.vectors_count_net8::<f32>("v", None, false)?, 0);
        t.commit()?;
    }
    Ok(())
}

#[test]
fn inner_product_ninth_bit_is_a_sign_not_an_extra_codebook_bit() -> Result<()> {
    use dbreeze::vector::{TurboQuantMode, TurboQuantParams};
    let p = TurboQuantParams {
        mode: TurboQuantMode::InnerProduct,
        bit_width: 9,
        random_seed: 42,
    };
    let bytes = p.encode(&[0.6, 0., -0.8, 0.])?;
    assert_eq!(
        bytes,
        [4, 0, 9, 0, 0, 128, 63, 247, 90, 208, 59, 68, 8, 143, 125, 0]
    );
    assert_eq!(p.decode(&bytes)?.len(), 4);
    let mut bad = bytes;
    bad[2] = 10;
    assert!(p.decode(&bad).is_err());
    Ok(())
}

#[test]
fn unstarted_clr_iterators_leave_binding_and_query_untouched() -> Result<()> {
    use std::rc::Rc;
    let db = DBreezeEngine::memory()?;
    {
        let mut seed = db.get_transaction()?;
        seed.vectors_insert_net8("v", Some(&mut [(3, vec![3f32, 4.])]), None)?;
        seed.commit()?;
    }
    let mut tx = db.get_transaction()?;
    let mut p = single::<f32>();
    p.get_item = Some(Rc::new(|_| panic!("unstarted sequence bound its loader")));
    let mut query = [3f32, 4.];
    drop(tx.vectors_get_all_iter_net8("v", Some(&p), true));
    drop(tx.vectors_get_by_external_id_iter_net8("v", &[3], Some(&p), true));
    drop(tx.vectors_search_similar_iter_net8("v", &mut query, 1, Some(&p), true));
    assert_eq!(query, [3., 4.]);
    p.get_item = Some(Rc::new(|_| Ok(Some(vec![0., 1.]))));
    let entries = tx
        .vectors_get_by_external_id_iter_net8("v", &[3, 3], Some(&p), true)
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(entries, vec![(3, Some(vec![0., 1.])); 2]);
    assert_eq!(
        tx.vectors_search_similar_iter_net8("v", &mut query, 1, None, true)
            .next()
            .unwrap()?
            .0,
        3
    );
    assert_eq!(query, [3., 4.]);
    Ok(())
}

#[test]
fn composer_rows_stay_private_until_their_own_graph_flushes() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["v", "other"])?;
    let mut p = single::<f32>();
    p.bucket_size = 1;
    tx.vectors_insert_net8("other", Some(&mut [(5, vec![1_f64, 0.])]), None)?;
    for (id, x) in [(1, 1.), (2, 2.), (1, 3.)] {
        tx.vectors_insert_net8("v", Some(&mut [(id, vec![x, 1.])]), Some(&p))?;
    }
    tx.flush(None)?;
    assert_eq!(tx.count("v")?, 4);
    assert_eq!(buckets(&tx)?, 0);
    assert_eq!(tx.vectors_count("v", false)?, 2);
    assert_eq!(tx.vectors_count("v", true)?, 1);
    let stats = tx.verify_vector_table("v")?;
    assert_eq!((stats.nodes, stats.deleted, stats.buckets), (3, 1, 3));
    assert_eq!(
        tx.vectors_get_all::<f32>("v", true)?
            .collect::<Result<Vec<_>>>()?
            .len(),
        2
    );
    assert_eq!(
        tx.vectors_search_similar("v", &[1_f32, 0.], 5, true)?.len(),
        2
    );
    drop(tx.vectors_search_similar_iter_net8("v", &mut [1., 0.], 5, Some(&p), true));
    assert!(
        tx.vectors_search_similar_net8("v", &mut [], 5, Some(&p), true)
            .is_err()
    );
    assert_eq!(tx.count("v")?, 4);
    assert!(
        tx.vectors_search_similar_net8("v", &mut [1.], 5, Some(&p), true)
            .is_err()
    );
    assert_eq!(tx.count("v")?, 10);
    assert_eq!(tx.verify_vector_table("v")?, stats);
    assert_eq!(tx.count("other")?, 2);
    tx.commit()?;
    assert_eq!(tx.count("other")?, 4);
    tx.vectors_insert_net8("v", Some(&mut [(2, vec![1., 0.])]), Some(&p))?;
    assert_eq!(tx.count("v")?, 10);
    assert_eq!(tx.verify_vector_table("v")?.deleted, 2);
    tx.vectors_remove_net8::<f64>("v", Some(&[1]), None)?;
    assert_eq!(tx.count("v")?, 12);
    assert_eq!(tx.verify_vector_table("v")?.deleted, 3);
    tx.rollback();
    assert_eq!(tx.verify_vector_table("v")?, stats);
    Ok(())
}

#[test]
fn search_then_two_worker_insert_preserves_distinct_node_addresses() -> Result<()> {
    // V2-003. The only initial bucket has already served a search. Both new
    // IDs must own distinct nodes before and after the writer is released.
    fn check<T: dbreeze::vector::Component + Sync>() -> Result<()> {
        let db = DBreezeEngine::memory()?;
        let params = Net8VectorTableParameters::<T> {
            quantity_of_logical_processors_to_compute: 2,
            bucket_size: 32,
            ..Default::default()
        };
        let point = |x, y| vec![T::from_f64(x), T::from_f64(y)];
        let validate = |tx: &mut Transaction<'_>| -> Result<()> {
            let ids = tx
                .vectors_get_all_net8("graph", Some(&params), false)?
                .map(|r| r.map(|(id, _)| id))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(ids, [1, 2, 3]);
            assert_eq!(tx.verify_vector_table("graph")?.nodes, 3);
            Ok(())
        };
        {
            let mut tx = db.get_transaction()?;
            tx.vectors_insert_net8("graph", Some(&mut [(1, point(3., 4.))]), Some(&params))?;
            tx.commit()?;
        }
        {
            let mut tx = db.get_transaction()?;
            let hits = tx.vectors_search_similar_net8(
                "graph",
                &mut point(3., 4.),
                1,
                Some(&params),
                true,
            )?;
            assert_eq!(hits[0].0, 1);
            tx.vectors_insert_net8(
                "graph",
                Some(&mut [(2, point(4., 3.)), (3, point(0., -2.))]),
                Some(&params),
            )?;
            validate(&mut tx)?;
            tx.commit()?;
        }
        validate(&mut db.get_transaction()?)
    }
    check::<f32>()?;
    check::<f64>()
}

#[test]
fn clear_after_search_releases_both_precisions_and_keeps_other_graph() -> Result<()> {
    for recreate in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["graph", "keep"])?;
        let mut f = single::<f32>();
        let mut d = single::<f64>();
        f.get_item = Some(std::rc::Rc::new(|_| Ok(Some(vec![1., 0.]))));
        d.get_item = Some(std::rc::Rc::new(|_| Ok(Some(vec![1., 0.]))));
        let weak_f = std::rc::Rc::downgrade(f.get_item.as_ref().unwrap());
        let weak_d = std::rc::Rc::downgrade(d.get_item.as_ref().unwrap());
        tx.vectors_insert_net8("graph", Some(&mut [(1, vec![1., 0.])]), Some(&f))?;
        assert_eq!(
            tx.vectors_search_similar_net8("graph", &mut [1., 0.], 1, Some(&f), true)?[0].0,
            1
        );
        assert_eq!(tx.vectors_count_net8("graph", Some(&d), false)?, 1);
        tx.vectors_insert_net8("keep", Some(&mut [(9, vec![1f32, 0.])]), None)?;
        drop((f, d));
        assert!(weak_f.upgrade().is_some() && weak_d.upgrade().is_some());
        tx.remove_all_keys_net8(Some("graph"), recreate)?;
        assert!(weak_f.upgrade().is_none() && weak_d.upgrade().is_none());
        assert_eq!(tx.vectors_count_net8::<f32>("graph", None, false)?, 0);
        assert_eq!(tx.vectors_count_net8::<f64>("graph", None, false)?, 0);
        tx.vectors_insert_net8("graph", Some(&mut [(3, vec![0f64, 1.])]), None)?;
        tx.commit()?;
        tx.commit()?;
        assert_eq!(tx.verify_vector_table("keep")?.nodes, 1);
        assert_eq!(
            tx.vectors_search_similar_net8("graph", &mut [0f64, 1.], 1, None, true)?[0].0,
            3
        );
    }
    Ok(())
}

#[test]
fn clearing_discards_pending_nodes_only_for_the_cleared_table() -> Result<()> {
    for recreate in [false, true] {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["v", "other"])?;
        for name in ["v", "other"] {
            tx.vectors_insert_net8(name, Some(&mut [(1, vec![1_f32, 0.])]), None)?;
        }
        tx.remove_all_keys_net8(Some("v"), recreate)?;
        assert_eq!(tx.vectors_count_net8::<f32>("v", None, false)?, 0);
        tx.commit()?;
        drop(tx);
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.count("v")?, 0);
        assert_eq!(tx.verify_vector_table("v")?.nodes, 0);
        assert_eq!(tx.verify_vector_table("other")?.nodes, 1);
        tx.vectors_insert_net8("v", Some(&mut [(2, vec![0_f32, 1.])]), None)?;
        tx.vectors_remove("v", &[2])?;
        assert_eq!(tx.verify_vector_table("v")?.deleted, 1);
        tx.rollback();
        assert_eq!(tx.count("v")?, 0);
    }
    Ok(())
}

#[test]
fn deferred_owner_error_terminates_sequence_before_normalization() -> Result<()> {
    use dbreeze::exceptions::DBreezeException;
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let owner = tx.managed_thread_id_net8;
    tx.replay_owner_fields_net8();
    tx.managed_thread_id_net8 = -1;
    let mut point = [3f64, 4.];
    {
        let mut search = tx.vectors_search_similar_iter_net8("v", &mut point, 1, None, true);
        let err = search.next().unwrap().unwrap_err();
        assert!(DBreezeException::from_io(&err).is_some());
        assert!(search.next().is_none());
    }
    assert_eq!(point, [3., 4.]);
    let mut items = [(1, point.to_vec())];
    assert!(tx.vectors_insert_net8("v", Some(&mut items), None).is_err());
    assert_eq!(items[0].1, point);
    assert!(tx.vectors_remove_net8::<f64>("v", None, None).is_err());
    tx.managed_thread_id_net8 = owner;
    assert_eq!(tx.vectors_count_net8::<f64>("v", None, false)?, 0);
    Ok(())
}
