//! Release unused RemoteInstance handles in native and shared configurations.
//! Only the engine owner stops the worker. Readers and maintenance wait
//! for the final remote Close before another Open can reuse its file ID.
use super::{ActiveSession, DBreezeEngine, State};
use crate::Result;
use std::{
    collections::VecDeque,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const LIMIT: usize = 8;
const TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct RemoteIdle {
    waiting: VecDeque<(String, Instant)>,
    closing: Option<(String, thread::ThreadId)>,
    worker: Option<JoinHandle<()>>,
    stopping: bool,
}
impl RemoteIdle {
    fn candidate(
        &self,
        now: Instant,
        available: impl Fn(&str) -> bool,
    ) -> std::result::Result<usize, Duration> {
        for (i, (name, since)) in self.waiting.iter().enumerate() {
            let left = TIMEOUT.saturating_sub(now.duration_since(*since));
            if self.waiting.len() <= LIMIT && !left.is_zero() {
                return Err(left);
            }
            if available(name) {
                return Ok(i);
            }
        }
        Err(TIMEOUT)
    }

    pub(super) fn cancel(&mut self, name: &str) {
        if let Some(i) = self.waiting.iter().position(|(n, _)| n == name) {
            self.waiting.remove(i);
        }
    }

    pub(super) fn rename(&mut self, old: &str, new: &str) {
        self.cancel(new);
        if let Some((name, _)) = self.waiting.iter_mut().find(|(n, _)| n == old) {
            *name = new.to_owned();
        }
    }

    pub(super) fn closing(&self, name: &str) -> Result<bool> {
        let Some((table, owner)) = &self.closing else {
            return Ok(false);
        };
        if table != name {
            return Ok(false);
        }
        // A callback invoked by Close cannot wait for itself.
        if *owner == thread::current().id() {
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        Ok(true)
    }
}

impl State {
    pub(super) fn release_remote(&mut self, state: &Arc<Mutex<State>>, session: ActiveSession) {
        let now = Instant::now();
        for name in session.tables.into_keys() {
            if self
                .tables
                .get(&name)
                .and_then(|t| t.disk.as_ref())
                .is_some_and(|disk| disk.is_remote())
                && !self
                    .active
                    .values()
                    .any(|other| other.tables.contains_key(&name))
            {
                self.idle.waiting.push_back((name, now));
            }
        }
        if self.idle.waiting.is_empty() || self.idle.worker.is_some() || self.idle.stopping {
            return;
        }
        let shared = state.clone();
        match thread::Builder::new()
            .name("dbreeze-remote-idle".into())
            .spawn(move || sweep(shared))
        {
            Ok(worker) => self.idle.worker = Some(worker),
            Err(_) => self.fail("Scheme.SweepIdleDiskTables"),
        }
    }

    fn removable(&self, name: &str) -> bool {
        // A retained row can hold the current table or an earlier root of
        // the same disk. Either one still needs the old remote session.
        !self.preparing.contains(name)
            && self.tables.get(name).is_some_and(|t| {
                Arc::strong_count(t) == 1
                    && t.disk
                        .as_ref()
                        .is_some_and(|disk| Arc::strong_count(disk) == 1)
            })
    }

    // Invalidate weak handles before the last-owner check. An older row
    // may still share the disk even after the current table was replaced.
    pub(super) fn take_remote_for_close(&mut self, name: &str) -> Result<crate::storage::Disk> {
        self.read_version.invalidate();
        if !self.removable(name) {
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        let table = self
            .tables
            .remove(name)
            .expect("checked while holding State");
        let table = Arc::try_unwrap(table).map_err(|_| crate::invalid("table still in use"))?;
        Arc::try_unwrap(table.disk.expect("removable table has a disk"))
            .map_err(|_| crate::invalid("disk still in use"))
    }
}

fn sweep(shared: Arc<Mutex<State>>) {
    let Ok(mut state) = shared.lock() else { return };
    let health = state.health.clone();
    while !state.idle.stopping && health.failure.get().is_none() {
        let queue = &state.idle.waiting;
        if queue.is_empty() {
            let Ok(next) = health.changed.wait(state) else {
                return;
            };
            state = next;
            continue;
        }
        let now = Instant::now();
        let i = match state.idle.candidate(now, |name| state.removable(name)) {
            Ok(i) => i,
            Err(wait) => {
                // Detached rows do not signal the engine on Drop. Recheck
                // periodically, even if all entries above the limit are pinned.
                let Ok((next, _)) = health.changed.wait_timeout(state, wait) else {
                    return;
                };
                state = next;
                continue;
            }
        };
        let (name, _) = state.idle.waiting.remove(i).unwrap();
        let disk = match state.take_remote_for_close(&name) {
            Ok(disk) => disk,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                state.idle.waiting.push_back((name, now));
                continue;
            }
            Err(_) => {
                state.fail("Scheme.CloseDiskTables");
                health.changed.notify_all();
                return;
            }
        };
        state.idle.closing = Some((name, thread::current().id()));
        drop(state);
        // Close can perform blocking I/O or call user code. Allow work
        // on other names while this transport is in use.
        let result = catch_unwind(AssertUnwindSafe(|| disk.close_remote()));
        let Ok(next) = shared.lock() else { return };
        state = next;
        state.idle.closing = None;
        if !matches!(result, Ok(Ok(()))) {
            state.fail("Scheme.CloseDiskTables");
        }
        health.changed.notify_all();
    }
}

impl DBreezeEngine {
    pub(super) fn stop_remote_idle(&self) {
        let handle = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.idle.stopping = true;
            self.health.changed.notify_all();
            state.idle.worker.take()
        };
        if let Some(handle) = handle
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ninth_idle_handle_forces_eviction_without_waiting_for_the_deadline() {
        let mut idle = RemoteIdle::default();
        let now = Instant::now();
        for n in 0..8 {
            idle.waiting.push_back((n.to_string(), now));
        }
        assert_eq!(
            idle.candidate(now, |_| true),
            Err(Duration::from_millis(250))
        );
        assert_eq!(
            idle.candidate(now + Duration::from_millis(249), |_| true),
            Err(Duration::from_millis(1))
        );
        assert_eq!(
            idle.candidate(now + Duration::from_millis(250), |_| true),
            Ok(0)
        );
        idle.waiting.push_back(("8".into(), now));
        assert_eq!(idle.candidate(now, |_| true), Ok(0));
        assert_eq!(idle.candidate(now, |name| name != "0"), Ok(1));
        assert_eq!(idle.candidate(now, |_| false), Err(TIMEOUT));
        idle.cancel("0");
        assert_eq!(idle.candidate(now, |_| true), Err(TIMEOUT));
    }

    #[test]
    fn rename_replaces_the_destination_and_preserves_the_idle_deadline() {
        let mut idle = RemoteIdle::default();
        let now = Instant::now();
        idle.waiting.extend([
            ("old".into(), now),
            ("new".into(), now + Duration::from_millis(1)),
        ]);
        idle.rename("old", "new");
        assert_eq!(idle.waiting, [("new".into(), now)]);
        assert_eq!(idle.candidate(now + TIMEOUT, |_| true), Ok(0));
        idle.cancel("new");
        assert!(idle.waiting.is_empty());
    }
}
