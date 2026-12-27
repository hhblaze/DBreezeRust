use dbreeze::{
    Result,
    utils::{
        MultiKeyCodec, MultiKeyConcurrentSortedDictionary, MultiKeyDictionary,
        MultiKeySortedDictionary,
    },
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    thread,
};

#[test]
fn slot_reuse_mixed_tuples_and_cloning() -> Result<()> {
    let mut m = MultiKeyDictionary::<(i32, String, u64), Option<i32>>::new();
    for (a, b, c) in [
        (2, "Z", 9),
        (1, "Y", 5),
        (2, "A", 1),
        (2, "Z", 2),
        (3, "B", 5),
    ] {
        assert_eq!(m.add((a, b.to_owned(), c), Some(a)), None);
    }
    assert_eq!(m.add((1, "Y".into(), 5), None), Some(Some(1)));
    assert!(m.contains(&(1, "Y".into(), 5)));
    assert_eq!(m.get(&(1, "Y".into(), 5)), Some(&None));
    assert_eq!(
        m.get_by_key_start(&(2,))
            .map(|(k, _)| k.2)
            .collect::<Vec<_>>(),
        [9, 2, 1]
    );
    assert_eq!(m.get_by_key_start(&(2i64,)).len(), 0);
    assert_eq!(m.get_by_key_start(&(2, "A".to_owned(), 1u64)).len(), 1);
    assert_eq!(m.remove_prefix(&(2, "Z".to_owned()))?, 2);
    m.add((2, "C".to_owned(), 7), Some(-1));
    assert_eq!(
        m.get_by_key_start(&(2,))
            .map(|(k, _)| k.2)
            .collect::<Vec<_>>(),
        [7, 1]
    );
    assert_eq!(m.remove_prefix(&())?, 0);
    assert!(m.remove_prefix(&(2, 1, 1, 0)).is_err());
    let mut copy = m.clone();
    assert_eq!(copy.count(), 4);
    assert!(copy.serialize()?.is_none());
    copy.deserialize(&[])?;
    assert_eq!(copy.count(), 4);
    copy.clear();
    assert_eq!(copy.count(), 0);
    assert_eq!(m.count(), 4);
    let mut wide = MultiKeySortedDictionary::<_, i32>::new();
    let k = (0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    wide.add(k, 100);
    assert_eq!(wide.get(&k), Some(&100));
    assert_eq!(wide.remove_prefix(&(0, 1, 2, 3, 4, 5, 6, 7, 8))?, 1);
    Ok(())
}

#[test]
fn sorted_matches_btree_model_after_prefix_removals() -> Result<()> {
    let mut m = MultiKeySortedDictionary::<(u8, u8, u8), usize>::new();
    let mut model = BTreeMap::new();
    let mut seed = 17u32;
    for step in 0..20000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let (a, b, c) = (
            (seed >> 26) as u8,
            (seed >> 20) as u8 % 32,
            (seed >> 12) as u8 % 32,
        );
        let key = (a, b, c);
        match seed % 37 {
            0 => {
                let before = model.len();
                model.retain(|(x, _, _), _| *x != a);
                assert_eq!(m.remove_prefix(&(a,))?, before - model.len());
            }
            1..=4 => {
                let before = model.len();
                model.retain(|(x, y, _), _| (*x, *y) != (a, b));
                assert_eq!(m.remove_prefix(&(a, b))?, before - model.len());
            }
            5..=9 => assert_eq!(m.remove(&key), model.remove(&key).is_some()),
            _ => assert_eq!(m.add(key, step), model.insert(key, step)),
        }
        assert_eq!(m.count(), model.len());
        assert_eq!(m.get(&key), model.get(&key));
        if step % 251 == 0 {
            assert!(m.get_all().eq(model.iter()));
            assert!(
                m.get_by_key_start(&(a, b))
                    .eq(model.range((a, b, 0)..=(a, b, 255)))
            );
        }
    }
    Ok(())
}

#[test]
fn concurrent_snapshots_and_prefix_removals() -> Result<()> {
    let m = MultiKeyConcurrentSortedDictionary::<(u32, u32), u32>::new();
    thread::scope(|s| -> Result<()> {
        let mut jobs = Vec::new();
        let db = &m;
        for i in 0..6 {
            jobs.push(s.spawn(move || -> Result<()> {
                for j in 0..1000 {
                    assert_eq!(db.add((i, j), j)?, None);
                    assert_eq!(db.get(&(i, j))?, Some(j));
                }
                Ok(())
            }));
        }
        for job in jobs {
            job.join().unwrap()?;
        }
        Ok(())
    })?;
    let snapshot = m.get_all()?;
    assert_eq!(m.count()?, 6000);
    assert_eq!(m.remove_prefix(&(1u32,))?, 1000);
    assert_eq!(snapshot[1000], ((1, 0), 0));
    assert!(m.get_by_key_start(&(1u32,))?.is_empty());
    assert_eq!(m.count()?, 5000);
    assert!(m.serialize()?.is_none());
    m.deserialize(&[])?;
    assert_eq!(m.count()?, 5000);
    Ok(())
}

#[test]
fn serialization_can_reenter_the_same_concurrent_map() -> Result<()> {
    type Map = MultiKeyConcurrentSortedDictionary<(u8, u8), u8>;
    let m = Arc::new_cyclic(|map: &Weak<Map>| {
        let weak = map.clone();
        let codec = MultiKeyCodec::<(u8, u8), u8>::new(
            move |rows| {
                let db = weak.upgrade().unwrap();
                db.add((0, 1), 2)?;
                Ok(rows.flat_map(|(&(i, j), &v)| [i, j, v]).collect())
            },
            |bytes| {
                if !bytes.len().is_multiple_of(3) {
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
                Ok(bytes
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|b| ((b[0], b[1]), b[2]))
                    .collect())
            },
        );
        Map::with_codec(Arc::new(codec))
    });
    m.add((3, 4), 5)?;
    let wire = m.serialize()?.unwrap();
    assert_eq!(wire, [3, 4, 5]);
    assert_eq!(m.count()?, 2);
    assert!(m.deserialize(&wire[..2]).is_err());
    assert_eq!(m.count()?, 2);
    m.deserialize(&wire)?;
    assert_eq!(m.get_all()?, [((3, 4), 5)]);
    Ok(())
}

#[test]
fn cloned_sorted_dictionary_keeps_values_prefixes_and_missing_keys_separate() -> Result<()> {
    let mut sorted = MultiKeySortedDictionary::<(i32, i32, i32), Option<String>>::new();
    let key = (1, 2, 3);
    sorted.add(key, Some("three".to_owned()));
    let mut copy = sorted.clone();
    assert_eq!(copy.count(), 1);
    assert_eq!(copy.get(&key).unwrap().as_deref(), Some("three"));
    assert!(copy.get_all().eq(sorted.get_all()));
    assert!(copy.get_by_key_start(&(1,)).eq(sorted.get_all()));
    copy.add((1, 2, 4), None);
    assert_eq!(copy.get(&(1, 2, 4)), Some(&None));
    assert_eq!(copy.get(&(1, 2, 5)), None);
    assert_eq!(copy.remove_prefix(&())?, 0);
    assert_eq!(copy.remove_prefix(&(1, 2, 3))?, 1);
    assert_eq!(copy.count(), 1);
    assert_eq!(sorted.get(&key).unwrap().as_deref(), Some("three"));
    assert_eq!(sorted.get(&(1, 2, 4)), None);
    Ok(())
}

#[test]
fn clr_prefix_traversal_compares_only_reached_parts() -> Result<()> {
    use dbreeze::utils::{FieldError, multi_key::KeyPart};
    fn check<const SORTED: bool>() -> Result<()> {
        let mut d = MultiKeyDictionary::<(i32, i32, i32), usize, SORTED>::new_net8()?;
        let over: [KeyPart; 4] = [Some(&1), Some(&2), Some(&-99), Some(&0)];
        assert!(d.remove_prefix_net8(Some(&over)).is_err());
        for (i, key) in [(1, 2, 3), (1, 2, 4), (1, 3, 5)].into_iter().enumerate() {
            d.add(key, i);
        }
        assert_eq!(d.get_or_default(&(7, 8, 9)), 0);
        assert!(d.get(&(7, 8, 9)).is_none());
        assert_eq!(d.get(&(1, 2, 3)), Some(&0));
        assert_eq!(d.get_by_key_start(&(1, 2, -99, 0)).len(), 0);
        assert_eq!(d.get_by_key_start_net8(Some(&over))?.len(), 0);
        assert_eq!(d.get_by_key_start_net8(None)?.len(), 3);
        assert_eq!(d.get_by_key_start_net8(Some(&[Some(&7), None]))?.len(), 0);
        let err = d
            .get_by_key_start_net8(Some(&[Some(&1), None]))
            .err()
            .unwrap();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
        assert_eq!(d.remove_prefix_net8(Some(&[Some(&7), None]))?, 0);
        let invalid_type: [KeyPart; 2] = [Some(&1), Some(&2_i64)];
        if SORTED {
            let err = d.get_by_key_start_net8(Some(&invalid_type)).err().unwrap();
            assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        } else {
            assert_eq!(d.get_by_key_start_net8(Some(&invalid_type))?.len(), 0);
        }
        assert_eq!(d.remove_prefix_net8(Some(&[Some(&1)]))?, 3);
        let err = d.remove_prefix_net8(Some(&over)).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        d.clear();
        let err = d.remove_prefix_net8(None).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
        Ok(())
    }
    check::<true>()?;
    check::<false>()?;
    assert!(MultiKeyDictionary::<(u8,), u8>::new_net8().is_err());
    Ok(())
}

#[test]
fn concurrent_disposal_snapshots_and_dimension_reset() -> Result<()> {
    use dbreeze::utils::multi_key::{DictionaryError, KeyPart};
    let d = MultiKeyConcurrentSortedDictionary::<(i32, i32), usize>::new_net8()?;
    let over: [KeyPart; 3] = [Some(&1), None, None];
    d.add((1, 2), 42)?;
    assert!(d.get_by_key_start_net8(Some(&over))?.is_empty());
    let snapshot = d.get_by_key_start_net8(Some(&over[..1]))?;
    assert_eq!(snapshot, [((1, 2), 42)]);
    assert_eq!(d.get_or_default(&(1, 7))?, 0);
    assert!(d.remove_prefix_net8(Some(&over)).is_err());
    d.remove(&(1, 2))?;
    assert!(d.remove_prefix_net8(Some(&over)).is_err());
    assert_eq!(d.remove_prefix_net8(Some(&[Some(&1)]))?, 0);
    assert!(d.remove_prefix_net8(Some(&over)).is_err());
    assert!(d.get_by_key_start_net8(Some(&[None]))?.is_empty());
    let cloned = &d;
    std::thread::scope(|s| s.spawn(|| cloned.dispose()).join().unwrap());
    d.dispose();
    for err in [
        d.get_all().unwrap_err(),
        d.count().unwrap_err(),
        d.add((2, 3), 0).unwrap_err(),
        d.clear().unwrap_err(),
    ] {
        assert_eq!(
            err.get_ref().unwrap().downcast_ref::<DictionaryError>(),
            Some(&DictionaryError::Disposed)
        );
    }
    // Both operations return early without a configured codec.
    assert!(d.serialize()?.is_none());
    d.deserialize_net8(&[])?;
    assert_eq!(snapshot, [((1, 2), 42)]);
    Ok(())
}

#[test]
fn decoder_error_and_incomplete_sequence_preserve_the_old_rows() -> Result<()> {
    type Key = (u8, u8);
    fn failure(_: &[u8]) -> Result<Vec<(Key, u8)>> {
        Err(std::io::Error::other("decoder"))
    }
    type Rows = Vec<Result<(Key, u8)>>;
    fn partial(_: &[u8]) -> Result<Option<Rows>> {
        Ok(Some(vec![
            Ok(((3, 4), 5)),
            Err(std::io::Error::other("row")),
        ]))
    }
    let codec = Arc::new(MultiKeyCodec::new(|_| Ok(vec![]), failure));
    let mut plain = MultiKeyDictionary::<Key, u8>::with_codec(codec.clone());
    let concurrent = MultiKeyConcurrentSortedDictionary::with_codec(codec);
    plain.add((1, 2), 3);
    concurrent.add((1, 2), 3)?;
    assert!(plain.deserialize(&[]).is_err());
    assert_eq!(plain.count(), 1);
    assert!(plain.deserialize_net8(&[]).is_err());
    assert_eq!(plain.count(), 1);
    assert!(concurrent.deserialize_net8(&[]).is_err());
    assert_eq!(concurrent.count()?, 1);
    assert!(plain.deserialize_with_net8(&[], partial).is_err());
    assert!(concurrent.deserialize_with_net8(&[], partial).is_err());
    assert_eq!(plain.get(&(1, 2)), Some(&3));
    assert_eq!(plain.get(&(3, 4)), None);
    assert_eq!(concurrent.get_all()?, [((1, 2), 3)]);
    Ok(())
}

#[test]
fn writing_clr_count_does_not_change_subtree_lengths() -> Result<()> {
    let mut m = MultiKeyDictionary::<(i32, i32), u32>::new();
    m.add((1, 1), 10);
    m.set_count_net8(i64::MAX);
    m.add((1, 1), 20);
    assert_eq!(m.count_net8(), i64::MAX);
    m.add((1, 2), 30);
    assert_eq!(m.count_net8(), i64::MIN);
    assert_eq!(m.count(), 2);
    assert_eq!(m.get_all().len(), 2);
    let cloned = m.clone();
    assert_eq!(cloned.count_net8(), i64::MIN);
    assert_eq!(m.remove_prefix(&(1,))?, 2);
    assert_eq!(m.count_net8(), i64::MAX - 1);
    m.set_count_net8(-7);
    m.deserialize(&[])?;
    assert_eq!(m.count_net8(), -7);
    m.deserialize_with_net8(&[], |_| Ok(Some(std::iter::empty())))?;
    assert_eq!(m.count_net8(), 0);
    Ok(())
}

#[test]
fn rejected_nullable_tuple_does_not_reserve_an_insertion_slot() -> Result<()> {
    use dbreeze::utils::{FieldError, multi_key::DictionaryError};
    let mut m = MultiKeyDictionary::<(i32, i32, i32), u8>::new_net8()?;
    let bad = (Some(2), Some(2), None);
    let error = m.add_net8(bad, 0).unwrap_err();
    assert_eq!(
        error.get_ref().unwrap().downcast_ref::<DictionaryError>(),
        Some(&DictionaryError::NullKey)
    );
    assert_eq!(m.count(), 0);
    m.add((1, 1, 1), 2);
    m.add((2, 1, 1), 3);
    m.add((2, 2, 3), 4);
    assert_eq!(m.get_all().map(|(_, v)| *v).collect::<Vec<_>>(), [2, 3, 4]);
    assert_eq!(m.add_net8((Some(2), Some(2), Some(3)), 7)?, Some(4));
    let p: [dbreeze::utils::multi_key::KeyPart; 2] = [Some(&2), None];
    let mut iter = m.iter_by_key_start_net8(Some(&p));
    assert_eq!(
        FieldError::from_io(&iter.next().unwrap().unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    assert!(iter.next().is_none());
    let c = MultiKeyConcurrentSortedDictionary::<(i32, i32, i32), u8>::new_net8()?;
    assert_eq!(
        FieldError::from_io(&c.add_net8(bad, 0).unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    assert_eq!(c.count()?, 0);
    Ok(())
}

#[test]
fn mutable_codec_reentry_and_errors_do_not_leave_locks_held() -> Result<()> {
    use dbreeze::utils::{LockError, Net8MultiKeyCodec};
    let d = Arc::new(MultiKeyConcurrentSortedDictionary::<(i32, i32), i32>::new_net8()?);
    let peer = Arc::new(MultiKeyConcurrentSortedDictionary::<(i32, i32), i32>::new_net8()?);
    d.add((1, 2), 3)?;
    let mut codec = Net8MultiKeyCodec::default();
    assert_eq!(d.serialize_net8(&codec)?, None);
    let active = d.clone();
    codec.byte_array_serializator = Some(Arc::new(move |rows| {
        assert_eq!(rows.iter().count(), 1);
        assert_eq!(rows.iter().next(), Some((&(1, 2), &3)));
        assert_eq!(peer.count()?, 0);
        active.add((4, 5), 6)?;
        assert_eq!(rows.iter().collect::<Vec<_>>(), [(&(1, 2), &3)]);
        Ok(None)
    }));
    assert_eq!(
        LockError::from_io(&d.serialize_net8(&codec).unwrap_err()),
        Some(LockError::Recursion)
    );
    assert_eq!(d.count()?, 1);
    assert_eq!(d.serialize_snapshot_net8(&codec)?, None);
    assert_eq!(d.count()?, 2);
    assert!(d.remove(&(4, 5))?);
    codec.byte_array_serializator = Some(Arc::new(|rows| Ok(Some(vec![rows.iter().len() as u8]))));
    assert_eq!(d.serialize_net8(&codec)?, Some(vec![1]));
    let active = d.clone();
    codec.byte_array_de_serializator = Some(Arc::new(move |data| {
        assert_eq!(active.count()?, 1);
        assert!(data.is_none());
        let target = active.clone();
        let start = std::iter::once(Ok(((9, 8), 7)));
        let rest = std::iter::once_with(move || {
            target.clear()?;
            Ok(((3, 4), 5))
        });
        Ok(Some(Box::new(start.chain(rest))))
    }));
    d.deserialize_using_net8(None, &codec)?;
    assert_eq!(d.get_all()?, [((3, 4), 5), ((9, 8), 7)]);
    d.clear()?;
    assert_eq!(d.count()?, 0);
    Ok(())
}

#[test]
fn graph_clone_compacts_slots_and_preserves_empty_ancestors() -> Result<()> {
    fn test<const SORTED: bool>() -> Result<()> {
        use std::sync::Mutex;
        let mut d = MultiKeyDictionary::<(i32, i32), Arc<Mutex<i32>>, SORTED>::new();
        let value = Arc::new(Mutex::new(42));
        for key in [(3, 2), (4, 5), (1, 1), (3, 1), (3, 9), (7, 4)] {
            d.add(key, value.clone());
        }
        d.remove(&(3, 1));
        d.remove(&(4, 5));
        d.remove_prefix(&(1,))?;
        d.set_count_net8(i64::MAX);
        d.sync = Some(Arc::new(dbreeze::utils::DbReaderWriterLock::new()));
        let mut copy = d.clone_net8()?;
        assert!(!Arc::ptr_eq(
            copy.sync.as_ref().unwrap(),
            d.sync.as_ref().unwrap()
        ));
        assert_eq!(copy.count_net8(), i64::MAX);
        let cloned = copy.get(&(3, 2)).unwrap().clone();
        assert!(!Arc::ptr_eq(&value, &cloned));
        assert!(Arc::ptr_eq(&cloned, copy.get(&(7, 4)).unwrap()));
        *cloned.lock().unwrap() = 7;
        assert_eq!(*value.lock().unwrap(), 42);
        for key in [(5, 0), (3, 4), (4, 9)] {
            d.add(key, value.clone());
            copy.add(key, cloned.clone());
            assert_eq!(copy.count_net8(), d.count_net8());
            if SORTED {
                assert!(
                    d.get_all()
                        .map(|(k, _)| k)
                        .eq(copy.get_all().map(|(k, _)| k))
                );
            }
        }
        if !SORTED {
            let keys = |map: &MultiKeyDictionary<_, _, SORTED>| {
                map.get_all().map(|(k, _)| *k).collect::<Vec<_>>()
            };
            assert_eq!(keys(&d), [(3, 2), (3, 4), (3, 9), (4, 9), (5, 0), (7, 4)]);
            assert_eq!(
                keys(&copy),
                [(3, 2), (3, 9), (3, 4), (4, 9), (7, 4), (5, 0)]
            );
        }
        let busy = value.lock().unwrap();
        assert!(d.clone_net8().is_err());
        drop(busy);
        Ok(())
    }
    test::<false>()?;
    test::<true>()
}

#[test]
fn shared_tuple_key_and_value_use_one_context() -> Result<()> {
    let key = Arc::new(vec![2i32, 3]);
    let mut d = MultiKeySortedDictionary::new();
    d.add((key.clone(), 42), key.clone());
    let copy = d.clone_net8()?;
    let ((k, _), v) = copy.get_all().next().unwrap();
    assert!(Arc::ptr_eq(k, v));
    assert!(!Arc::ptr_eq(&key, v));
    assert!(Arc::ptr_eq(copy.get(&(key, 42)).unwrap(), v));
    Ok(())
}

#[test]
fn concurrent_decode_publishes_all_rows_together() -> Result<()> {
    use std::{sync::mpsc::sync_channel, time::Duration};
    let m = MultiKeyConcurrentSortedDictionary::<(i32, i32), Option<i32>>::new_net8()?;
    m.add((1, 2), Some(3))?;
    let (ready, reading) = sync_channel(1);
    let (resume, next) = sync_channel(1);
    let wait = Duration::from_secs(10);
    thread::scope(|s| -> Result<()> {
        let map = &m;
        let worker = s.spawn(move || {
            map.deserialize_with_net8(&[], |_| {
                let first = std::iter::once(Ok(((7, 8), Some(1))));
                let last = std::iter::once_with(move || {
                    ready.send(()).unwrap();
                    next.recv_timeout(wait).unwrap();
                    Ok(((7, 8), Some(2)))
                });
                Ok(Some(first.chain(last).chain([Ok(((8, 9), None))])))
            })
        });
        reading.recv_timeout(wait).unwrap();
        assert_eq!(m.get_all()?, [((1, 2), Some(3))]);
        resume.send(()).unwrap();
        worker.join().unwrap()
    })?;
    assert_eq!(m.get_all()?, [((7, 8), Some(2)), ((8, 9), None)]);
    Ok(())
}

#[test]
fn failed_load_keeps_count_sync_and_previous_rows() -> Result<()> {
    use dbreeze::utils::{DbReaderWriterLock, Net8MultiKeyCodec};
    fn check<const SORTED: bool>() -> Result<()> {
        let mut d = MultiKeyDictionary::<(i32, i32), i32, SORTED>::new_net8()?;
        d.add((1, 2), 3);
        d.set_count_net8(-7);
        let lock = Arc::new(DbReaderWriterLock::new());
        d.sync = Some(lock.clone());
        let mut codec = Net8MultiKeyCodec::default();
        d.deserialize_using_net8(None, &codec)?;
        codec.byte_array_de_serializator = Some(Arc::new(|_| Ok(None)));
        assert_eq!(
            d.deserialize_using_net8(None, &codec).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        codec.byte_array_de_serializator = Some(Arc::new(|_| {
            Ok(Some(Box::new(
                [Ok(((4, 5), 6)), Err(std::io::Error::other("last row"))].into_iter(),
            )))
        }));
        assert!(d.deserialize_using_net8(None, &codec).is_err());
        assert_eq!(d.count_net8(), -7);
        assert_eq!(d.get_all().collect::<Vec<_>>(), [(&(1, 2), &3)]);
        d.deserialize_with_net8(&[], |_| Ok(Some([Ok(((7, 8), 9))])))?;
        assert_eq!(d.count_net8(), 1);
        assert_eq!(d.get_all().collect::<Vec<_>>(), [(&(7, 8), &9)]);
        assert!(Arc::ptr_eq(&lock, d.sync.as_ref().unwrap()));
        Ok(())
    }
    check::<false>()?;
    check::<true>()
}

#[test]
fn cloned_rows_are_immediately_available_to_the_serializer() -> Result<()> {
    use dbreeze::utils::Net8MultiKeyCodec;
    fn check<const SORTED: bool>() -> Result<()> {
        let mut original = MultiKeyDictionary::<(i32, i32), u8, SORTED>::new_net8()?;
        original.add((1, 2), 9);
        let mut copy = original.clone_net8()?;
        let codec = Net8MultiKeyCodec {
            byte_array_serializator: Some(Arc::new(|rows| {
                assert_eq!(rows.try_iter().next().unwrap()?, (&(1, 2), &9));
                Ok(Some(rows.iter().map(|(_, v)| *v).collect()))
            })),
            ..Default::default()
        };
        assert_eq!(copy.serialize_net8(&codec)?, Some(vec![9]));
        assert_eq!(copy.get_all_net8()?.next(), Some((&(1, 2), &9)));
        assert_eq!(copy.get_by_key_start_net8(Some(&[Some(&1)]))?.len(), 1);
        copy.clear();
        assert_eq!(original.serialize_net8(&codec)?, Some(vec![9]));
        Ok(())
    }
    check::<false>()?;
    check::<true>()
}
