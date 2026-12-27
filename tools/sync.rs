use dbreeze::{
    Result,
    diagnostic::{Counter, SpeedStatistic as Stats},
    utils::{DbReaderWriterLock, DbReaderWriterSpinLock},
};
fn locks(spin: bool) {
    let alphabet: &[u8] = if spin { b"rRwW" } else { b"rRwWuU" };
    for mut id in 0..alphabet.len().pow(4) {
        let l = DbReaderWriterLock::new();
        let s = DbReaderWriterSpinLock::new();
        let mut read = None;
        let mut write = None;
        let mut upgrade = None;
        let mut mask = 0;
        let mut name = String::new();
        for j in 0..4 {
            let c = alphabet[id % alphabet.len()];
            id /= alphabet.len();
            name.push(c.into());
            let ok = match c {
                b'r' => if spin {
                    s.enter_read_lock()
                } else {
                    l.enter_read_lock()
                }
                .map(|guard| read = Some(guard))
                .is_ok(),
                b'w' => if spin {
                    s.enter_write_lock()
                } else {
                    l.enter_write_lock()
                }
                .map(|guard| write = Some(guard))
                .is_ok(),
                b'u' => l
                    .enter_upgradeable_read_lock()
                    .map(|guard| upgrade = Some(guard))
                    .is_ok(),
                b'R' => read.take().map(|g| g.exit_read_lock()).is_some(),
                b'W' => write.take().map(|g| g.exit_write_lock()).is_some(),
                b'U' => upgrade
                    .take()
                    .map(|g| g.exit_upgradeable_read_lock())
                    .is_some(),
                _ => unreachable!(),
            };
            if ok {
                mask |= 1 << j;
            }
        }
        println!("{name} {mask}");
    }
}
fn statistics() {
    let c = Counter::new("ticks");
    c.stop();
    println!(
        "{} {} {}",
        c.quantity_runs(),
        c.elapsed_ticks(),
        c.elapsed_ms()
    );
    c.start();
    c.start();
    std::thread::sleep(std::time::Duration::from_millis(12));
    c.stop();
    println!(
        "{} {}",
        c.quantity_runs(),
        u8::from(c.elapsed_ticks() > 0 && c.elapsed_ms() > 0)
    );
    c.start();
    c.stop();
    println!("{}", c.quantity_runs());
    c.clear();
    println!(
        "{} {} {}",
        c.quantity_runs(),
        c.elapsed_ticks(),
        c.elapsed_ms()
    );
    Stats::clear_all();
    Stats::stop_counter("x");
    println!("{}", u8::from(Stats::get_counter("x").is_none()));
    for flag in [false, true] {
        Stats::set_to_console(flag);
        Stats::start_counter("test");
        Stats::start_counter("test");
        let first = Stats::get_counter("test").unwrap();
        let _ = c.print_out();
        let _ = Stats::print_out(None, false);
        let _ = Stats::print_out(Some("test"), false);
        let _ = Stats::print_out(Some("test"), true);
        println!(
            "{} {} {}",
            u8::from(Stats::to_console()),
            first.quantity_runs(),
            u8::from(Stats::get_counter("test").is_some())
        );
        Stats::start_counter("test");
        Stats::stop_counter("test");
        let _ = Stats::print_out(None, true);
        println!(
            "{} {}",
            first.quantity_runs(),
            u8::from(Stats::get_counter("test").is_none())
        );
        Stats::start_counter("zero");
        Stats::get_counter("zero").unwrap().clear();
        Stats::print_counter_net8(Some("zero"), true).unwrap();
        Stats::print_all_net8(true);
        assert!(Stats::get_counter("zero").is_none());
    }
}
fn main() -> Result<()> {
    locks(false);
    locks(true);
    statistics();
    let l = DbReaderWriterLock::new();
    let held = l.enter_read_lock()?;
    assert!(l.dispose().is_err());
    drop(held);
    l.dispose()?;
    assert!(l.enter_read_lock().is_err());
    Ok(())
}
