use super::*;

#[test]
fn fifo_limits_do_not_invalidate_active_pairs() {
    let mut pool = MatrixPool::default();
    let active = pool.get(9, -561);
    let value = active.rotation().0[0];
    for seed in 0..31 {
        pool.get(9, seed);
    }
    assert_eq!(pool.entries.len(), 32);
    assert!(Arc::ptr_eq(&active, &pool.get(9, -561)));
    pool.get(9, 31);
    assert_eq!(pool.entries.len(), 32);
    let again = pool.get(9, -561);
    assert!(!Arc::ptr_eq(&active, &again));
    assert_eq!(value.to_bits(), again.rotation().0[0].to_bits());
    assert_eq!(pool.reserved, 32 * Matrices::bytes(9));
    // Admission counts both f32 matrices and the coefficients before use.
    let large = pool.get(2048, 42);
    // Capacity evicts just one small pair here. The next 2048-dimensional
    // pair hits the byte limit even after the remaining small pairs leave.
    assert_eq!(
        pool.reserved,
        Matrices::bytes(2048) + 31 * Matrices::bytes(9)
    );
    let another = pool.get(2048, 43);
    assert_eq!(pool.entries.len(), 1);
    assert!(!Arc::ptr_eq(&large, &another));
    assert!(large.rotation.get().is_none() && large.projection.get().is_none());
    let oversize = pool.get(4096, 42);
    assert!(!Arc::ptr_eq(&oversize, &pool.get(4096, 42)));
    assert_eq!(pool.reserved, Matrices::bytes(2048));
    assert!(Arc::ptr_eq(&another, &pool.get(2048, 43)));
}

#[test]
fn local_plan_reuses_pair_for_mode_and_width_and_creates_projection_lazily() -> Result<()> {
    let cache = Cache::default();
    let mut params = TurboQuantParams {
        mode: TurboQuantMode::Mse,
        bit_width: 3,
        random_seed: i32::MAX - 7,
    };
    let point = [3., -4., 5., 6., 8., 1., -2., 9., 7.];
    let plan = cache.get(params, point.len())?;
    let encoded = plan.encode(&point, false)?;
    let pair = plan.matrices.clone();
    drop(plan);
    assert!(pair.rotation.get().is_some() && pair.projection.get().is_none());
    params.mode = TurboQuantMode::InnerProduct;
    params.bit_width = 2;
    let plan = cache.get(params, point.len())?;
    assert!(Arc::ptr_eq(&plan.matrices, &pair));
    let two = plan.encode(&point, false)?;
    drop(plan);
    assert!(pair.projection.get().is_some());
    params.bit_width = 1;
    let mut one = cache.get(params, point.len())?.encode(&point, false)?;
    assert_eq!((one.len(), two.len(), one[2], two[2]), (15, 15, 1, 2));
    one[2] = 2;
    assert_eq!(one, two);
    params.random_seed = 0;
    assert!(!Arc::ptr_eq(
        &cache.get(params, point.len())?.matrices,
        &pair
    ));
    assert_eq!(encoded.len(), 11);
    Ok(())
}

#[test]
fn independent_transactions_share_concurrent_first_use() {
    let barrier = std::sync::Barrier::new(8);
    let plans = std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let params = TurboQuantParams {
                        mode: TurboQuantMode::InnerProduct,
                        bit_width: 3,
                        random_seed: -245,
                    };
                    barrier.wait();
                    let cache = Cache::default();
                    let plan = cache.get(params, 17).unwrap();
                    let bytes = plan.encode(&[1.; 17], false).unwrap();
                    (plan.matrices.clone(), bytes)
                })
            })
            .collect();
        tasks
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    for (pair, bytes) in &plans {
        assert!(Arc::ptr_eq(&plans[0].0, pair));
        assert_eq!(&plans[0].1, bytes);
    }
}
