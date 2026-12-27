//! Named DBreeze stopwatches. A counter handle stays valid when the global
//! registry is cleared. Elapsed ticks use Stopwatch units on each target.
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Timing {
    runs: u64,
    elapsed: Duration,
    started: Option<Instant>,
}
impl Timing {
    fn elapsed(&self) -> Duration {
        self.elapsed + self.started.map_or(Duration::ZERO, |start| start.elapsed())
    }
    fn ticks(d: Duration) -> i64 {
        // Windows Stopwatch uses QueryPerformanceCounter. The supported
        // Windows x64 runtime uses 10 MHz. Unix Stopwatch uses nanoseconds.
        let units = if cfg!(windows) { 100 } else { 1 };
        (d.as_nanos() / units).min(i64::MAX as u128) as i64
    }
}
#[derive(Clone)]
pub struct Counter {
    name: Arc<str>,
    timing: Arc<Mutex<Timing>>,
}
impl Counter {
    /// String.Format prints a null counter name as an empty string.
    pub fn new_net8(name: Option<&str>) -> Self {
        Self::new(name.unwrap_or_default())
    }

    /// Identity of the shared stopwatch, independent of its public name.
    pub fn same_counter(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.timing, &other.timing)
    }

    pub fn new(name: impl Into<Arc<str>>) -> Self {
        Self {
            name: name.into(),
            timing: Default::default(),
        }
    }
    fn state(&self) -> MutexGuard<'_, Timing> {
        self.timing.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Every start counts, even if the stopwatch is already running.
    pub fn start(&self) {
        let mut t = self.state();
        t.runs = t.runs.wrapping_add(1);
        t.started.get_or_insert_with(Instant::now);
    }
    pub fn stop(&self) {
        let mut t = self.state();
        if let Some(start) = t.started.take() {
            t.elapsed += start.elapsed();
        }
    }
    pub fn elapsed_ms(&self) -> i64 {
        self.state().elapsed().as_millis() as i64
    }
    pub fn elapsed_ticks(&self) -> i64 {
        Timing::ticks(self.state().elapsed())
    }
    pub fn quantity_runs(&self) -> u64 {
        self.state().runs
    }
    pub fn clear(&self) {
        *self.state() = Timing::default();
    }
    fn report(&self, clear: bool, stop: bool) -> String {
        let mut state = self.state();
        let elapsed = state.elapsed();
        let text = format!(
            "{}: {}; Time: {} ms; {} ticks ",
            self.name,
            state.runs,
            elapsed.as_millis(),
            Timing::ticks(elapsed)
        );
        if clear {
            *state = Timing::default();
        } else if stop {
            state.elapsed = elapsed;
            state.started = None;
        }
        text
    }
    /// Return the formatted line to the caller without writing to stdout.
    #[must_use]
    pub fn print_out(&self) -> String {
        self.report(false, false)
    }
}

#[derive(Default)]
struct Registry {
    keys: HashMap<Arc<str>, usize>,
    counters: Vec<Counter>,
}
static ALL: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);
static CONSOLE: AtomicBool = AtomicBool::new(false);
fn registry() -> MutexGuard<'static, Registry> {
    ALL.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct SpeedStatistic;
impl SpeedStatistic {
    /// Controls stdout for the two CLR-style calls that return no text.
    pub fn to_console() -> bool {
        CONSOLE.load(Ordering::Relaxed)
    }
    pub fn set_to_console(value: bool) {
        CONSOLE.store(value, Ordering::Relaxed)
    }
    pub fn start_counter(name: &str) {
        let mut r = registry();
        let index = if let Some(&n) = r.keys.get(name) {
            n
        } else {
            let n = r.counters.len();
            let c = Counter::new(name);
            r.keys.insert(c.name.clone(), n);
            r.counters.push(c);
            n
        };
        r.counters[index].start();
    }
    pub fn stop_counter(name: &str) {
        let r = registry();
        if let Some(&i) = r.keys.get(name) {
            r.counters[i].stop();
        }
    }
    pub fn get_counter(name: &str) -> Option<Counter> {
        let r = registry();
        r.keys.get(name).map(|&i| r.counters[i].clone())
    }
    pub fn clear_all() {
        let mut r = registry();
        for c in &r.counters {
            c.stop();
        }
        r.counters.clear();
        r.keys.clear();
    }
    /// A named reset keeps its entry. An all-counter reset stops and detaches
    /// the entries in registration order. Previously acquired handles survive.
    pub fn print_out(name: Option<&str>, reset: bool) -> Vec<String> {
        let mut r = registry();
        if let Some(name) = name {
            return r
                .keys
                .get(name)
                .map(|&i| r.counters[i].report(reset, false))
                .into_iter()
                .collect();
        }
        let lines = r.counters.iter().map(|c| c.report(false, reset)).collect();
        if reset {
            r.counters.clear();
            r.keys.clear();
        }
        lines
    }
}

impl SpeedStatistic {
    /// A named registry operation rejects a null reference, even though
    /// Counter::new_net8 accepts one for a standalone stopwatch.
    pub fn start_counter_net8(name: Option<&str>) -> crate::Result<()> {
        Self::start_counter(name.ok_or(crate::utils::FieldError::ArgumentNull)?);
        Ok(())
    }
    pub fn stop_counter_net8(name: Option<&str>) -> crate::Result<()> {
        Self::stop_counter(name.ok_or(crate::utils::FieldError::ArgumentNull)?);
        Ok(())
    }
    pub fn get_counter_net8(name: Option<&str>) -> crate::Result<Option<Counter>> {
        Ok(Self::get_counter(
            name.ok_or(crate::utils::FieldError::ArgumentNull)?,
        ))
    }
    /// Take all samples and optionally detach them before writing to stdout.
    /// Previously returned handles stay valid.
    pub fn print_all_net8(reset: bool) {
        if Self::to_console() {
            // Release the registry and counter locks before output.
            for line in Self::print_out(None, reset) {
                println!("{line}");
            }
        } else if reset {
            Self::clear_all();
        }
    }

    /// The named Release overload keeps its registry entry on reset.
    pub fn print_counter_net8(name: Option<&str>, reset: bool) -> crate::Result<()> {
        if Self::to_console() {
            if let Some(line) = Self::print_named_net8(name, reset)? {
                use std::io::Write;
                writeln!(std::io::stdout().lock(), "{line}")?;
            }
            return Ok(());
        }
        let name = name.ok_or(crate::utils::FieldError::ArgumentNull)?;
        let entries = registry();
        if let Some(&i) = entries.keys.get(name)
            && reset
        {
            entries.counters[i].clear();
        }
        Ok(())
    }

    /// The named PrintOut overload. None is a null name here. Use
    /// print_out(None, reset) for the overload that visits all counters.
    pub fn print_named_net8(name: Option<&str>, reset: bool) -> crate::Result<Option<String>> {
        let name = name.ok_or(crate::utils::FieldError::ArgumentNull)?;
        let r = registry();
        Ok(r.keys
            .get(name)
            .map(|&i| r.counters[i].report(reset, false)))
    }
}
