//! Staged, test-only synchronization. Compiled in a disposable copy of the source.
use std::collections::BTreeMap;
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::Duration;

#[derive(Default)]
struct State {
    events: BTreeMap<String, usize>,
    gate: String,
    first: usize,
    last: usize,
    fail: bool,
}
static SYNC: LazyLock<(Mutex<State>, Condvar)> = LazyLock::new(Default::default);

pub fn arm(name: String, first: usize, count: usize, fail: bool) {
    let (lock, _) = &*SYNC;
    *lock.lock().unwrap() = State {
        gate: name,
        first,
        last: first + count - 1,
        fail,
        ..State::default()
    };
}
pub fn event(name: &str) -> bool {
    let (lock, cv) = &*SYNC;
    let mut state = lock.lock().unwrap();
    let n = *state
        .events
        .entry(name.into())
        .and_modify(|n| *n += 1)
        .or_insert(1);
    cv.notify_all();
    if state.gate == name && n >= state.first && n <= state.last {
        let fail = state.fail;
        while state.gate == name {
            state = cv.wait(state).unwrap();
        }
        fail
    } else {
        false
    }
}
pub fn seen(name: String, count: usize) -> usize {
    let (lock, cv) = &*SYNC;
    let (state, _) = cv
        .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(30), |s| {
            s.events.get(&name).copied().unwrap_or(0) < count
        })
        .unwrap();
    state.events.get(&name).copied().unwrap_or(0)
}
pub fn release() {
    let (lock, cv) = &*SYNC;
    lock.lock().unwrap().gate.clear();
    cv.notify_all();
}

// Per-request observation of the time between native cancellation checkpoints.
// Measured separately from the barrier cases. No timing code ships in a wheel.
thread_local! {
    static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}
static MAX_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn begin() {
    LAST.set(Some(std::time::Instant::now()));
}

pub fn checkpoint() {
    let now = std::time::Instant::now();
    if let Some(prior) = LAST.replace(Some(now)) {
        MAX_NS.fetch_max(
            (now - prior).as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

pub fn take_max() -> u64 {
    MAX_NS.swap(0, std::sync::atomic::Ordering::Relaxed)
}
