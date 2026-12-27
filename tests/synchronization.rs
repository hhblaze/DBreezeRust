use dbreeze::{
    Result,
    diagnostic::{Counter, SpeedStatistic},
    utils::{
        DbReaderWriterLock, DbReaderWriterSpinLock, MultiKeyDictionary, MultiKeySortedDictionary,
    },
};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

#[test]
fn upgrade_waits_for_peer_and_downgrades() -> Result<()> {
    let l = DbReaderWriterLock::new();
    let upgrade = l.enter_upgradeable_read_lock()?;
    assert!(l.enter_upgradeable_read_lock().is_err());
    let ordinary = l.enter_read_lock()?;
    assert!(l.enter_write_lock().is_err());
    ordinary.exit_read_lock();
    thread::scope(|s| -> Result<()> {
        let (ready, rx) = mpsc::channel();
        let other = &l;
        s.spawn(move || {
            let _guard = other.enter_read_lock().unwrap();
            ready.send(()).unwrap();
            thread::sleep(Duration::from_millis(15));
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let writing = l.enter_write_lock()?;
        assert!(l.enter_read_lock().is_err());
        assert!(l.enter_write_lock().is_err());
        writing.exit_write_lock();
        let ordinary = l.enter_read_lock()?;
        upgrade.exit_upgradeable_read_lock();
        assert!(l.enter_write_lock().is_err());
        drop(ordinary);
        Ok(())
    })?;
    drop(l.enter_write_lock()?);
    Ok(())
}

#[test]
fn blocked_writer_is_woken_after_last_reader() -> Result<()> {
    let lock = DbReaderWriterSpinLock::new();
    let read = lock.enter_read_lock()?;
    thread::scope(|scope| {
        let (ready, entered) = mpsc::channel();
        let (writer, done) = mpsc::channel();
        let borrowed = &lock;
        scope.spawn(move || {
            ready.send(()).unwrap();
            let _w = borrowed.enter_write_lock().unwrap();
            writer.send(()).unwrap();
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(done.recv_timeout(Duration::from_millis(10)).is_err());
        drop(read);
        done.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    Ok(())
}

#[test]
fn external_dictionary_lock_and_retry_after_failed_disposal() -> Result<()> {
    let mut a = MultiKeyDictionary::<(i32, i32), String>::new();
    let mut b = MultiKeySortedDictionary::<(i32, i32), String>::new();
    assert!(a.sync.is_none() && b.sync.is_none());
    let lock = Arc::new(DbReaderWriterLock::default());
    a.sync = Some(lock.clone());
    b.sync = Some(lock.clone());
    let w = lock.enter_write_lock()?;
    a.add((1, 2), "one".into());
    b.add((1, 2), "two".into());
    assert!(lock.dispose().is_err());
    drop(w);
    let r = a.sync.as_ref().unwrap().enter_read_lock()?;
    assert_eq!(b.get(&(1, 2)).map(String::as_str), Some("two"));
    assert!(b.sync.as_ref().unwrap().enter_write_lock().is_err());
    drop(r);
    lock.dispose()?;
    lock.dispose()?;
    assert!(lock.enter_read_lock().is_err());
    Ok(())
}

#[test]
fn stopwatch_ticks_and_detached_counter_handles() {
    let c = Counter::new("idle");
    assert_eq!(c.print_out(), "idle: 0; Time: 0 ms; 0 ticks ");
    c.start();
    c.start();
    thread::sleep(Duration::from_millis(12));
    c.stop();
    let ticks = c.elapsed_ticks();
    assert_eq!(
        c.elapsed_ms(),
        ticks / if cfg!(windows) { 10000 } else { 1000000 }
    );
    assert_eq!(c.quantity_runs(), 2);
    assert!(ticks > 0);
    c.stop();
    assert_eq!(ticks, c.elapsed_ticks());
    c.clear();
    assert_eq!(c.elapsed_ticks(), 0);
    SpeedStatistic::clear_all();
    SpeedStatistic::start_counter("z");
    SpeedStatistic::start_counter("a");
    let z = SpeedStatistic::get_counter("z").unwrap();
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..200 {
                    SpeedStatistic::start_counter("z");
                    SpeedStatistic::stop_counter("z");
                }
            });
        }
    });
    assert_eq!(z.quantity_runs(), 1601);
    let lines = SpeedStatistic::print_out(None, false);
    assert!(lines[0].starts_with("z: 1601;"));
    assert!(lines[1].starts_with("a: 1;"));
    assert_eq!(SpeedStatistic::print_out(Some("a"), true).len(), 1);
    assert_eq!(SpeedStatistic::get_counter("a").unwrap().quantity_runs(), 0);
    assert!(SpeedStatistic::print_counter_net8(None, true).is_err());
    SpeedStatistic::print_counter_net8(Some("z"), false).unwrap();
    SpeedStatistic::print_all_net8(false);
    assert_eq!(z.quantity_runs(), 1601);
    SpeedStatistic::clear_all();
    assert_eq!(z.quantity_runs(), 1601);
    assert!(SpeedStatistic::get_counter("z").is_none());
    SpeedStatistic::start_counter("x");
    let x = SpeedStatistic::get_counter("x").unwrap();
    SpeedStatistic::print_counter_net8(Some("x"), true).unwrap();
    assert_eq!(x.quantity_runs(), 0);
    assert!(SpeedStatistic::get_counter("x").unwrap().same_counter(&x));
    x.start();
    SpeedStatistic::print_all_net8(true);
    assert!(SpeedStatistic::get_counter("x").is_none());
    assert_eq!(x.quantity_runs(), 1);
}

#[test]
fn explicit_clr_exits_reject_wrong_owners_and_disposal_can_be_retried() -> Result<()> {
    use dbreeze::utils::{LockError, Net8ReaderWriterLock, Net8ReaderWriterSpinLock};
    let l = Net8ReaderWriterLock::new();
    l.enter_upgradeable_read_lock()?;
    l.enter_read_lock()?;
    let error = l.enter_write_lock().unwrap_err();
    assert_eq!(LockError::from_io(&error), Some(LockError::Recursion));
    l.exit_read_lock()?;
    l.enter_write_lock()?;
    thread::scope(|s| {
        s.spawn(|| {
            for result in [
                l.exit_write_lock(),
                l.exit_upgradeable_read_lock(),
                l.exit_read_lock(),
            ] {
                assert_eq!(
                    LockError::from_io(&result.unwrap_err()),
                    Some(LockError::Synchronization)
                );
            }
        })
        .join()
        .unwrap()
    });
    assert_eq!(
        LockError::from_io(&l.dispose().unwrap_err()),
        Some(LockError::Synchronization)
    );
    l.exit_write_lock()?;
    assert_eq!(
        LockError::from_io(&l.dispose().unwrap_err()),
        Some(LockError::Synchronization)
    );
    l.exit_upgradeable_read_lock()?;
    l.dispose()?;
    l.dispose()?;
    for result in [
        l.enter_read_lock(),
        l.enter_upgradeable_read_lock(),
        l.enter_write_lock(),
    ] {
        assert_eq!(
            LockError::from_io(&result.unwrap_err()),
            Some(LockError::Disposed)
        );
    }
    let spin = Net8ReaderWriterSpinLock::new();
    spin.enter_read_lock()?;
    assert_eq!(
        LockError::from_io(&spin.enter_read_lock().unwrap_err()),
        Some(LockError::Recursion)
    );
    spin.exit_read_lock()?;
    assert_eq!(
        LockError::from_io(&spin.exit_read_lock().unwrap_err()),
        Some(LockError::Synchronization)
    );
    Ok(())
}

#[test]
fn manual_clr_dispose_distinguishes_owner_and_foreign_reader() -> Result<()> {
    use dbreeze::utils::{LockError, Net8ReaderWriterLock};
    let l = Net8ReaderWriterLock::new();
    l.enter_read_lock()?;
    thread::scope(|s| s.spawn(|| l.dispose()).join().unwrap())?;
    l.exit_read_lock()?;
    assert_eq!(
        LockError::from_io(&l.enter_read_lock().unwrap_err()),
        Some(LockError::Disposed)
    );
    l.dispose()?;
    Ok(())
}

#[test]
fn concurrent_direct_starts_keep_every_increment() {
    let c = Counter::new_net8(None);
    assert_eq!(c.print_out(), ": 0; Time: 0 ms; 0 ticks ");
    assert!(c.same_counter(&c.clone()));
    assert!(!c.same_counter(&Counter::new("")));
    let n = if cfg!(target_arch = "aarch64") {
        2500
    } else {
        250000
    };
    let ready = std::sync::Barrier::new(4);
    thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                ready.wait();
                for _ in 0..n {
                    c.start();
                }
            });
        }
    });
    c.stop();
    assert_eq!(c.quantity_runs(), 4 * n);
}

#[test]
fn null_named_counter_operations_are_distinct_from_all_counters() {
    use dbreeze::utils::FieldError;
    for err in [
        SpeedStatistic::start_counter_net8(None).unwrap_err(),
        SpeedStatistic::stop_counter_net8(None).unwrap_err(),
        SpeedStatistic::get_counter_net8(None).err().unwrap(),
        SpeedStatistic::print_named_net8(None, true).unwrap_err(),
    ] {
        assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
    }
}
