//! Explicit CLR lock ownership, exit and disposal exceptions, counter states.
use dbreeze::{
    Result,
    diagnostic::{Counter, SpeedStatistic as Stats},
    utils::{
        FieldError, LockError, Net8ReaderWriterLock as Lock, Net8ReaderWriterSpinLock as Spin,
    },
};
use std::{thread, time::Duration};

fn attempt<T>(result: Result<T>) -> char {
    let Err(e) = result else {
        return '.';
    };
    if FieldError::from_io(&e) == Some(FieldError::ArgumentNull) {
        return 'N';
    }
    match LockError::from_io(&e) {
        Some(LockError::Recursion) => 'R',
        Some(LockError::Synchronization) => 'S',
        Some(LockError::Disposed) => 'O',
        _ => panic!("{e}"),
    }
}

fn locks(spin: bool) {
    let (label, alphabet, length): (&str, &[u8], u32) = if spin {
        ("spin", b"rRwW", 6)
    } else {
        ("lock", b"rRwWuUd", 5)
    };
    for mut id in 0..alphabet.len().pow(length) {
        let l = Lock::new();
        let s = Spin::new();
        let mut steps = String::new();
        let mut outcome = String::new();
        for _ in 0..length {
            let c = alphabet[id % alphabet.len()];
            id /= alphabet.len();
            steps.push(c.into());
            outcome.push(attempt(match c {
                b'r' => {
                    if spin {
                        s.enter_read_lock()
                    } else {
                        l.enter_read_lock()
                    }
                }
                b'R' => {
                    if spin {
                        s.exit_read_lock()
                    } else {
                        l.exit_read_lock()
                    }
                }
                b'w' => {
                    if spin {
                        s.enter_write_lock()
                    } else {
                        l.enter_write_lock()
                    }
                }
                b'W' => {
                    if spin {
                        s.exit_write_lock()
                    } else {
                        l.exit_write_lock()
                    }
                }
                b'u' => l.enter_upgradeable_read_lock(),
                b'U' => l.exit_upgradeable_read_lock(),
                b'd' => l.dispose(),
                _ => unreachable!(),
            }));
        }
        println!("{label} {steps} {outcome}");
    }
}

fn foreign() -> Result<()> {
    for modes in ["r", "w", "u", "ur", "uw"] {
        let l = Lock::new();
        if modes.contains('u') {
            l.enter_upgradeable_read_lock()?;
        }
        if modes.contains('r') {
            l.enter_read_lock()?;
        }
        if modes.contains('w') {
            l.enter_write_lock()?;
        }
        let mut status = thread::scope(|s| {
            s.spawn(|| {
                [
                    attempt(l.exit_read_lock()),
                    attempt(l.exit_write_lock()),
                    attempt(l.exit_upgradeable_read_lock()),
                    attempt(l.dispose()),
                ]
                .into_iter()
                .collect::<String>()
            })
            .join()
            .unwrap()
        });
        if modes.contains('r') {
            l.exit_read_lock()?;
        }
        if modes.contains('w') {
            l.exit_write_lock()?;
        }
        if modes.contains('u') {
            l.exit_upgradeable_read_lock()?;
        }
        status.push(attempt(l.dispose()));
        status.push(attempt(l.enter_read_lock()));
        status.push(attempt(l.exit_read_lock()));
        println!("foreign {modes} {status}");
    }
    Ok(())
}

fn snapshot(c: Option<&Counter>) -> String {
    let Some(c) = c else {
        return "-".into();
    };
    if c.quantity_runs() == 0 {
        assert_eq!(c.elapsed_ms(), 0);
        assert_eq!(c.elapsed_ticks(), 0);
    }
    c.quantity_runs().to_string()
}
fn flag(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}
fn formats() -> Result<()> {
    let hex = |text: String| {
        if !Stats::to_console() {
            return "-".to_owned();
        }
        text.as_bytes()
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<String>()
    };
    for flag in [true, false] {
        Stats::set_to_console(flag);
        for name in [
            None,
            Some(""),
            Some("a\0b"),
            Some("{x}"),
            Some("😀"),
            Some("z\n\rя"),
        ] {
            Stats::clear_all();
            let c = Counter::new_net8(name);
            println!("format standalone {}", hex(c.print_out()));
            if let Some(name) = name {
                Stats::start_counter(name);
                Stats::get_counter(name).unwrap().clear();
                println!(
                    "format named {}",
                    hex(Stats::print_named_net8(Some(name), false)?.unwrap())
                );
                println!(
                    "format all {}",
                    hex(Stats::print_out(None, false).pop().unwrap())
                );
            }
        }
    }
    Stats::clear_all();
    Ok(())
}
fn timers() -> Result<()> {
    for name in [None, Some(""), Some("a"), Some("a\0b"), Some("🌞")] {
        let c = Counter::new_net8(name);
        c.start();
        c.start();
        thread::sleep(Duration::from_millis(5));
        c.stop();
        let ticks = c.elapsed_ticks();
        c.stop();
        let _ = c.print_out();
        assert!(ticks > 0);
        assert_eq!(c.elapsed_ticks(), ticks);
        assert_eq!(
            c.elapsed_ms(),
            ticks / if cfg!(windows) { 10000 } else { 1000000 }
        );
        let frozen = snapshot(Some(&c));
        c.clear();
        println!("counter {frozen} {}", snapshot(Some(&c)));
    }
    Stats::clear_all();
    println!(
        "null {}{}{}{}{}",
        attempt(Stats::start_counter_net8(None)),
        attempt(Stats::stop_counter_net8(None)),
        attempt(Stats::get_counter_net8(None)),
        attempt(Stats::print_counter_net8(None, false)),
        attempt(Stats::print_counter_net8(None, true))
    );
    let names = ["", "n", "N", "n\0", "😀"];
    for value in [true, false] {
        Stats::set_to_console(value);
        for i in 0..4096 {
            let name = Some(names[(i * 3 + i / 4) % names.len()]);
            let before = Stats::get_counter_net8(name)?;
            match (i + i / 17) % 13 {
                0 => Stats::stop_counter_net8(name)?,
                // Compare registry state without mixing variable elapsed
                // times into the transcript. sync.rs checks real stdout.
                op @ (1..=3) if value => {
                    let _ = Stats::print_named_net8(name, op == 2)?;
                }
                op @ (4..=6) if value => {
                    let _ = Stats::print_out(None, op == 6);
                }
                1 | 3 => {
                    Stats::print_counter_net8(name, false)?;
                }
                2 => {
                    Stats::print_counter_net8(name, true)?;
                }
                4 | 5 => {
                    Stats::print_all_net8(false);
                }
                6 => {
                    Stats::print_all_net8(true);
                }
                7 => Stats::clear_all(),
                8 => {
                    if let Some(c) = &before {
                        c.clear();
                    }
                }
                _ => Stats::start_counter_net8(name)?,
            }
            let current = Stats::get_counter_net8(name)?;
            let same = match (&before, &current) {
                (Some(a), Some(b)) => a.same_counter(b),
                (None, None) => true,
                _ => false,
            };
            let all = names
                .map(|n| snapshot(Stats::get_counter(n).as_ref()))
                .join(",");
            println!(
                "registry {i} {} {} {} {all}",
                flag(Stats::to_console()),
                flag(same),
                snapshot(before.as_ref())
            );
        }
        Stats::clear_all();
    }
    Ok(())
}
fn main() -> Result<()> {
    locks(false);
    locks(true);
    foreign()?;
    timers()?;
    formats()
}
