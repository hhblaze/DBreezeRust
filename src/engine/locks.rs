//! Session locks and write reservations are independent in DBreeze.
//! All decisions are made under State's mutex. A waiting request retains
//! its place on wakeup, so only disjoint requests may overtake it.
use super::{DBreezeEngine, LockMode, State};
use crate::{
    Result, Transaction,
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
    invalid,
    user_tables::{table_names_contains, table_names_intersect},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Error, ErrorKind},
    thread::{ThreadId, current},
};

struct Request {
    owner: ThreadId,
    mode: LockMode,
    names: Vec<String>,
    // Only the historical session replay accepts null or malformed masks.
    // Keep validated write reservations on the ordinary comparison path.
    nulls: Option<Box<[bool]>>,
}

impl Request {
    fn session<'a>(
        mode: LockMode,
        names: impl ExactSizeIterator<Item = Option<&'a str>>,
    ) -> Result<Option<Self>> {
        if names.len() == 0 {
            return Ok(None);
        }
        let names = names
            .map(|name| {
                let pattern = name.ok_or(crate::utils::FieldError::ArgumentNull)?;
                crate::user_tables::user_table_pattern_is_ok(pattern).map(str::to_owned)
            })
            .collect::<Result<Vec<_>>>()?;
        // Keep this validated, normalized copy for all retries in acquire.
        Ok(Some(Self {
            owner: current().id(),
            mode,
            names,
            nulls: None,
        }))
    }

    fn new(mode: LockMode, names: &[&str]) -> Self {
        Self {
            owner: current().id(),
            mode,
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            nulls: None,
        }
    }
    fn raw(mode: i32, names: &[Option<&str>]) -> Self {
        Self {
            owner: current().id(),
            mode: if mode == 0 {
                LockMode::Exclusive
            } else {
                LockMode::Shared
            },
            names: names
                .iter()
                .map(|n| n.unwrap_or_default().to_owned())
                .collect(),
            nulls: names
                .iter()
                .any(|n| n.is_none_or(|s| s.contains('#')))
                .then(|| names.iter().map(Option::is_none).collect()),
        }
    }

    fn mask(&self, index: usize) -> Result<&[u8]> {
        if self.nulls.as_ref().is_some_and(|bits| bits[index]) {
            return Err(crate::utils::FieldError::NullReference.into());
        }
        Ok(self.names[index].as_bytes())
    }

    fn checked_conflict(&self, other: &Self) -> Result<bool> {
        if self.nulls.is_none() && other.nulls.is_none() {
            return Ok(self.conflicts(other));
        }
        // TableNamesIntersect runs before checking the lock modes and
        // stops at the first matching pair, even for two shared readers.
        let (outer, inner) = if self.names.len() <= other.names.len() {
            (self, other)
        } else {
            (other, self)
        };
        for i in 0..outer.names.len() {
            for j in 0..inner.names.len() {
                if crate::user_tables::intersect(outer.mask(i)?, inner.mask(j)?)? {
                    return Ok(
                        self.mode == LockMode::Exclusive || other.mode == LockMode::Exclusive
                    );
                }
            }
        }
        Ok(false)
    }

    fn conflicts(&self, other: &Self) -> bool {
        self.owner != other.owner
            && (self.mode == LockMode::Exclusive || other.mode == LockMode::Exclusive)
            && table_names_intersect(&self.names, &other.names)
    }
}

#[derive(Default)]
pub(super) struct Reservations {
    held: HashMap<ThreadId, Request>,
    waiting: VecDeque<Request>,
}
impl Reservations {
    fn blockers<'a>(&'a self, req: &'a Request) -> impl Iterator<Item = ThreadId> + 'a {
        let earlier = self.waiting.iter().take_while(|r| r.owner != req.owner);
        self.held
            .values()
            .chain(earlier)
            .filter(|r| req.conflicts(r))
            .map(|r| r.owner)
    }
    fn blocked(&self, req: &Request) -> Result<bool> {
        let earlier = self.waiting.iter().take_while(|r| r.owner != req.owner);
        for other in self.held.values().chain(earlier) {
            if other.owner != req.owner && other.checked_conflict(req)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    // Only the newly added wait edges can close a cycle. Edges to earlier
    // conflicting waiters count as well as edges to current lock holders.
    fn cycles(&self, req: &Request) -> bool {
        let mut todo: Vec<_> = self.blockers(req).collect();
        let mut seen = HashSet::new();
        while let Some(owner) = todo.pop() {
            if owner == req.owner {
                return true;
            }
            if seen.insert(owner)
                && let Some(other) = self.waiting.iter().find(|r| r.owner == owner)
            {
                todo.extend(self.blockers(other));
            }
        }
        false
    }
    fn grant(&mut self, mut req: Request) {
        if let Some(held) = self.held.get_mut(&req.owner) {
            held.names.append(&mut req.names)
        } else {
            self.held.insert(req.owner, req);
        }
    }
    fn remove(&mut self, owner: ThreadId) {
        self.held.remove(&owner);
        self.waiting.retain(|r| r.owner != owner);
    }
}

impl DBreezeEngine {
    pub fn get_transaction(&self) -> Result<Transaction<'_>> {
        self.get_transaction_with_lock(LockMode::Shared, &[])
    }
    pub fn get_transaction_with_lock(
        &self,
        mode: LockMode,
        names: &[&str],
    ) -> Result<Transaction<'_>> {
        self.begin(|| Request::session(mode, names.iter().copied().map(Some)))
    }

    /// Validate the mode and each mask before exposing the session to
    /// other callers. Zero is exclusive and one is shared.
    pub fn get_transaction_with_lock_net8(
        &self,
        mode: i32,
        names: Option<&[Option<&str>]>,
    ) -> Result<Transaction<'_>> {
        self.begin(|| {
            let mode = match mode {
                0 => LockMode::Exclusive,
                1 => LockMode::Shared,
                _ => return Err(crate::utils::FieldError::ArgumentOutOfRange.into()),
            };
            let names = names.ok_or(crate::utils::FieldError::ArgumentNull)?;
            Request::session(mode, names.iter().copied())
        })
    }

    /// Reproduce the 1.143 acceptance of invalid session masks on
    /// isolated fixtures only. A later caller can encounter their errors.
    pub fn get_transaction_with_lock_replay_net8(
        &self,
        mode: i32,
        names: Option<&[Option<&str>]>,
    ) -> Result<Transaction<'_>> {
        self.begin(|| {
            let names = names.ok_or(crate::utils::FieldError::ArgumentNull)?;
            Ok((!names.is_empty()).then(|| Request::raw(mode, names)))
        })
    }

    fn begin(&self, request: impl FnOnce() -> Result<Option<Request>>) -> Result<Transaction<'_>> {
        let mut s = self.lock()?;
        // Check before registration or waiting for session locks, including
        // calls through DBreezeRemoteEngine::engine(). Keep existing sessions.
        if let Some(active) = &s.config.remote
            && let Some(settings) = s.net8_settings()?
            && !settings
                .ri_communicator
                .as_ref()
                .is_some_and(|selected| std::sync::Arc::ptr_eq(&active.0, &selected.0))
        {
            return Err(
                Code::GetTransaction.wrap(crate::utils::FieldError::InvalidOperation.into())
            );
        }
        let owner = current().id();
        Code::NestedTransaction.require(!s.active.contains_key(&owner))?;
        let created = Transaction::utc_ticks();
        let session = request()?;
        let owns_session = session.is_some();
        if let Some(req) = session {
            // An aborted transaction has surrendered its writers, but its
            // explicit session lock still belongs to the original handle.
            Code::NestedTransaction.require(!s.sessions.held.contains_key(&owner))?;
            s = self.acquire(s, req, |state| &mut state.sessions)?;
        }
        s.active.insert(
            owner,
            super::ActiveSession {
                managed_id: Transaction::current_managed_thread_id_net8(),
                tables: HashMap::new(),
            },
        );
        Ok(Transaction::new(
            self,
            s.read_version.clone(),
            created,
            owns_session,
        ))
    }

    pub(crate) fn has_write_reservation(&self) -> Result<bool> {
        Ok(self.lock()?.writers.held.contains_key(&current().id()))
    }

    fn acquire<'a>(
        &self,
        mut s: std::sync::MutexGuard<'a, State>,
        req: Request,
        queue: fn(&mut State) -> &mut Reservations,
    ) -> Result<std::sync::MutexGuard<'a, State>> {
        let owner = req.owner;
        let q = queue(&mut s);
        if !q.blocked(&req)? {
            q.grant(req);
            return Ok(s);
        }
        if q.held.contains_key(&owner) && q.cycles(&req) {
            return Err(Error::new(
                ErrorKind::Deadlock,
                DBreezeException::from_code(Code::TransactionDeadlock)?,
            ));
        }
        q.waiting.push_back(req);
        loop {
            s = self
                .health
                .changed
                .wait(s)
                .map_err(|_| invalid("engine poisoned"))?;
            if let Err(e) = s.ensure_operable() {
                queue(&mut s).remove(owner);
                return Err(e);
            }
            let q = queue(&mut s);
            let pos = q
                .waiting
                .iter()
                .position(|r| r.owner == owner)
                .ok_or_else(|| invalid("reservation cancelled"))?;
            match q.blocked(&q.waiting[pos]) {
                Ok(false) => {
                    let req = q.waiting.remove(pos).unwrap();
                    q.grant(req);
                    return Ok(s);
                }
                Ok(true) => {}
                Err(error) => {
                    q.waiting.remove(pos);
                    self.health.changed.notify_all();
                    return Err(error);
                }
            }
        }
    }

    pub(crate) fn reserve(
        &self,
        names: &[&str],
        explicit: bool,
    ) -> Result<std::sync::MutexGuard<'_, State>> {
        let s = self.lock()?;
        if !explicit && let Some(name) = names.first() {
            s.idle.closing(name)?;
        }
        let owner = current().id();
        if let Some(held) = s.writers.held.get(&owner) {
            Code::ReserveTables.require(!explicit)?;
            if names.iter().all(|n| table_names_contains(&held.names, n)) {
                return Ok(s);
            }
            let notify = s.net8_settings()?.as_deref().map_or(
                s.config.notify_ahead_when_write_table_possible_deadlock,
                |cfg| cfg.notify_ahead_when_write_table_possible_deadlock,
            );
            if notify {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    DBreezeException::unreserved_write(names.first().copied().unwrap_or_default())?,
                ));
            }
        }
        self.acquire(s, Request::new(LockMode::Exclusive, names), |state| {
            &mut state.writers
        })
    }

    pub(crate) fn reserve_table(&self, name: &str) -> Result<std::sync::MutexGuard<'_, State>> {
        let state = self.reserve(&[name], false)?;
        super::publication::wait_readable(state, &self.health.changed, name)
    }

    pub(crate) fn release(&self, release_session: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let id = current().id();
        if let Some(session) = s.active.remove(&id) {
            // A reader may leave while another session is still writing.
            // Only the writer can clear a table's per-transaction switches.
            if s.writers.held.contains_key(&id) {
                for (name, entry) in &session.tables {
                    if entry.write_opened
                        && let Some(table) = s.tables.get(name)
                    {
                        table.release_overwrite_policy();
                    }
                }
            }
            if s.shared_net8.is_some() || s.config.remote.is_some() {
                s.release_remote(&self.state, session);
            }
        }
        s.writers.remove(id);
        if release_session {
            s.sessions.remove(id);
        }
        self.health.changed.notify_all();
    }

    // Drop after automatic termination must not touch the registration
    // or the writes of an unlocked successor on the same thread.
    pub(crate) fn release_session(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.sessions.remove(current().id());
        self.health.changed.notify_all();
    }
}

impl State {
    // TransactionUnit.If_TableIsReservedForWrite uses an exact dictionary
    // lookup. A wildcard controls locking, but only opening the matching
    // table for write adds its literal name to that dictionary.
    pub(crate) fn uses_write_root(&self, name: &str) -> bool {
        let owner = current().id();
        self.writers.held.get(&owner).is_some_and(|request| {
            request.names.iter().any(|n| n == name)
                || self
                    .active
                    .get(&owner)
                    .and_then(|s| s.tables.get(name))
                    .is_some_and(|entry| entry.write_opened)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    fn wait_for_queue(e: &DBreezeEngine, sessions: bool, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let s = e.lock().unwrap();
            let q = if sessions { &s.sessions } else { &s.writers };
            if q.waiting.len() == n {
                return;
            }
            drop(s);
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {n} queued requests"
            );
            thread::yield_now()
        }
    }

    fn acquire<'a>(
        e: &'a DBreezeEngine,
        session: bool,
        mode: LockMode,
        names: &[&str],
    ) -> Transaction<'a> {
        if session {
            return e.get_transaction_with_lock(mode, names).unwrap();
        }
        let mut t = e.get_transaction().unwrap();
        t.synchronize_tables(names).unwrap();
        t
    }

    // A regular Insert, without SynchronizeTables, must queue behind the
    // current writer. Observe the actual queue rather than a timed sleep.
    #[test]
    fn plain_insert_waits_for_the_transaction_even_after_commit_or_rollback() -> Result<()> {
        for disk in [false, true] {
            let path = std::path::PathBuf::from(".artifacts/test").join(format!(
                "implicit-queue-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            {
                let db = if disk {
                    DBreezeEngine::open(&path)?
                } else {
                    DBreezeEngine::memory()?
                };
                for action in ["commit", "rollback", "drop"] {
                    let mut first = db.get_transaction()?;
                    first.insert(action, 1i64, 11i32)?;
                    thread::scope(|s| -> Result<()> {
                        let next = s.spawn(|| -> Result<()> {
                            let mut tx = db.get_transaction()?;
                            let result = tx.insert(action, 1i64, 22i32)?;
                            assert_eq!(result.was_updated, action == "commit");
                            tx.commit()
                        });
                        wait_for_queue(&db, false, 1);
                        match action {
                            "commit" => first.commit()?,
                            "rollback" => first.rollback(),
                            _ => {}
                        }
                        assert_eq!(db.lock()?.writers.waiting.len(), 1);
                        drop(first);
                        next.join().unwrap()
                    })?;
                    let reader = db.get_transaction()?;
                    assert_eq!(reader.select::<_, i32>(action, 1i64)?.value()?, Some(22));
                }
            }
            if disk {
                std::fs::remove_dir_all(path)?;
            }
        }
        Ok(())
    }

    // Hold the entire write set until all drafts have been discarded.
    #[test]
    fn queued_writer_keeps_its_commit_after_predecessor_cleanup() {
        let db = DBreezeEngine::memory().unwrap();
        let e = &db;
        for unfinished in [false, true] {
            let name = if unfinished { "discard" } else { "finished" };
            thread::scope(|s| {
                let mut first = e.get_transaction().unwrap();
                first.insert(name, 1i32, 11i32).unwrap();
                first
                    .insert_table(name, 3u8, 0)
                    .unwrap()
                    .insert(1i32, 11i32)
                    .unwrap();
                first.commit().unwrap();
                if unfinished {
                    first.insert(name, 2i32, 99i32).unwrap();
                    first
                        .insert_table(name, 3u8, 0)
                        .unwrap()
                        .insert(2i32, 99i32)
                        .unwrap();
                }
                let successor = s.spawn(move || {
                    let mut tx = e.get_transaction().unwrap();
                    tx.synchronize_tables(&[name]).unwrap();
                    assert!(!tx.select::<_, i32>(name, 2i32).unwrap().exists());
                    tx.insert(name, 2i32, 22i32).unwrap();
                    {
                        let mut child = tx.insert_table(name, 3u8, 0).unwrap();
                        assert_eq!(child.select::<i32>(2i32).unwrap(), None);
                        child.insert(2i32, 22i32).unwrap();
                        assert!(child.remove_key(1i32).unwrap());
                    }
                    tx.commit().unwrap();
                });
                wait_for_queue(e, false, 1);
                drop(first);
                successor.join().unwrap();
            });
            let read = e.get_transaction().unwrap();
            assert_eq!(
                read.select::<_, i32>(name, 1i32).unwrap().value().unwrap(),
                Some(11)
            );
            assert_eq!(
                read.select::<_, i32>(name, 2i32).unwrap().value().unwrap(),
                Some(22)
            );
            let child = read.select_table(name, 3u8, 0).unwrap();
            assert_eq!(child.select::<i32>(1i32).unwrap(), None);
            assert_eq!(child.select::<i32>(2i32).unwrap(), Some(22));
        }
    }

    #[test]
    fn queued_group_waits_for_the_last_draft_even_on_a_reserved_empty_table() -> Result<()> {
        for disk in [false, true] {
            for already_waiting in [false, true] {
                let path = std::path::PathBuf::from(".artifacts/test").join(format!(
                    "handoff-{}-{}-{already_waiting}",
                    std::process::id(),
                    Transaction::utc_ticks()
                ));
                let mut db = if disk {
                    DBreezeEngine::open(&path)?
                } else {
                    DBreezeEngine::memory()?
                };
                let e = &db;
                thread::scope(|scope| -> Result<()> {
                    let (ready, start) = mpsc::sync_channel(0);
                    let (end, finish) = mpsc::sync_channel(0);
                    let first = scope.spawn(move || -> Result<()> {
                        let mut tx = e.get_transaction()?;
                        tx.synchronize_tables(&["tail", "hand*", "spare"])?;
                        tx.insert("handoff", 1, 11)?;
                        tx.insert_table("handoff", 3u8, 0)?.insert(1, 11)?;
                        tx.insert("tail", 1, 11)?;
                        tx.commit()?;
                        tx.insert("handoff", 4, 44)?;
                        tx.insert_table("handoff", 3u8, 0)?.insert(4, 44)?;
                        tx.insert("tail", 4, 44)?;
                        ready.send(()).unwrap();
                        finish.recv_timeout(Duration::from_secs(10)).unwrap();
                        Ok(())
                    });
                    start.recv_timeout(Duration::from_secs(10)).unwrap();
                    let last = e.drafts()["tail"].upgrade().unwrap();
                    let paused = last.hold_for_cleanup_test();
                    let queue = || {
                        let mut workers = Vec::new();
                        for name in ["handoff", "tail", "spare"] {
                            workers.push(scope.spawn(move || -> Result<()> {
                                let mut next = e.get_transaction()?;
                                next.synchronize_tables(&[name])?;
                                assert!(!next.select::<_, i32>(name, 4)?.exists());
                                next.insert(name, 2, 22)?;
                                if name == "handoff" {
                                    next.insert_table(name, 3u8, 0)?.insert(2, 22)?;
                                }
                                next.commit()
                            }));
                        }
                        wait_for_queue(e, false, 3);
                        workers
                    };
                    let workers = already_waiting.then(queue);
                    end.send(()).unwrap();
                    // The owner unpublishes all drafts before discarding
                    // them in name order. Keep the final draft locked.
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while !e.drafts().is_empty() {
                        assert!(Instant::now() < deadline);
                        thread::yield_now();
                    }
                    let workers = workers.unwrap_or_else(queue);
                    {
                        let mut other = e.get_transaction()?;
                        other.insert("unrelated", 1, 1)?;
                        other.commit()?;
                    }
                    assert_eq!(e.lock()?.writers.waiting.len(), 3);
                    drop(paused);
                    first.join().unwrap()?;
                    for worker in workers {
                        worker.join().unwrap()?;
                    }
                    Ok(())
                })?;
                if disk {
                    drop(db);
                    db = DBreezeEngine::open(&path)?;
                }
                let read = db.get_transaction()?;
                for name in ["handoff", "tail", "spare"] {
                    assert_eq!(
                        read.select::<_, i32>(name, 1)?.value()?,
                        (name != "spare").then_some(11)
                    );
                    assert_eq!(read.select::<_, i32>(name, 2)?.value()?, Some(22));
                    assert!(!read.select::<_, i32>(name, 4)?.exists());
                }
                let child = read.select_table("handoff", 3u8, 0)?;
                assert_eq!(child.select::<i32>(1)?, Some(11));
                assert_eq!(child.select::<i32>(2)?, Some(22));
                assert_eq!(child.select::<i32>(4)?, None);
                assert_eq!(read.select::<_, i32>("unrelated", 1)?.value()?, Some(1));
            }
        }
        Ok(())
    }

    #[test]
    fn aborted_writer_keeps_its_session_until_drop_without_releasing_its_successor() -> Result<()> {
        let engine = DBreezeEngine::memory()?;
        let e = &engine;
        for mode in [LockMode::Shared, LockMode::Exclusive] {
            let mut first = e.get_transaction_with_lock(mode, &["s"])?;
            first.insert("a", 1, 11)?;
            assert!(first.insert("unreserved", 1, 11).is_err());
            assert!(first.is_terminated());
            for name in ["s", "other"] {
                let err = e.get_transaction_with_lock(mode, &[name]).err().unwrap();
                assert_eq!(
                    DBreezeException::from_io(&err).unwrap().code,
                    Code::NestedTransaction
                );
            }
            // An unrelated unlocked transaction can open and close on
            // this thread. Neither action releases the old session.
            drop(e.get_transaction()?);
            thread::scope(|scope| -> Result<()> {
                let contender = scope.spawn(|| -> Result<()> {
                    let _lock = e.get_transaction_with_lock(LockMode::Exclusive, &["s"])?;
                    Ok(())
                });
                wait_for_queue(e, true, 1);
                let mut next = e.get_transaction()?;
                next.insert("c", 1, 33)?;
                drop(first);
                contender.join().unwrap()?;
                assert!(e.get_transaction().is_err());
                next.commit()
            })?;
            let read = e.get_transaction_with_lock(LockMode::Exclusive, &["s"])?;
            assert_eq!(read.select::<_, i32>("c", 1)?.value()?, Some(33));
        }
        Ok(())
    }

    fn check_fifo(session: bool) {
        let db = DBreezeEngine::memory().unwrap();
        let e = &db;
        thread::scope(|s| {
            let mut first = acquire(e, session, LockMode::Shared, &["a"]);
            let (send, recv) = mpsc::channel();
            let next = send.clone();
            s.spawn(move || {
                let _tx = acquire(
                    e,
                    session,
                    LockMode::Exclusive,
                    &["a", "users/#/data", "arc*#", "log$#"],
                );
                next.send(1).unwrap();
            });
            wait_for_queue(e, session, 1);
            let last = send.clone();
            s.spawn(move || {
                let _tx = acquire(e, session, LockMode::Shared, &["users/a/data"]);
                last.send(2).unwrap();
            });
            wait_for_queue(e, session, 2);
            s.spawn(move || {
                let _tx = acquire(e, session, LockMode::Exclusive, &["users/a/meta"]);
                send.send(3).unwrap();
            });
            assert_eq!(recv.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
            first.commit().unwrap();
            first.rollback();
            wait_for_queue(e, session, 2);
            if session {
                let state = e.lock().unwrap();
                let pending = &state.sessions.waiting[0];
                assert_eq!(pending.names, ["a", "users/#/data", "arc*", "log$"]);
                assert!(pending.nulls.is_none());
            }
            drop(first);
            assert_eq!(recv.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
            assert_eq!(recv.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
        });
        assert!(db.lock().unwrap().active.is_empty());
    }
    // Hold exactly the mutex used by publish, without depending on the
    // scheduler or on how long a particular filesystem takes to sync.
    #[test]
    fn rollback_unpublishes_drafts_while_another_writer_holds_state() {
        let db = DBreezeEngine::memory().unwrap();
        let e = &db;
        thread::scope(|s| {
            let (sync, prepared) = mpsc::channel();
            let (proceed, ready) = mpsc::channel();
            let writer = s.spawn(move || {
                let mut tx = e.get_transaction().unwrap();
                tx.synchronize_tables(&["a", "b"]).unwrap();
                for n in 1..=4 {
                    tx.insert("a", n, n).unwrap();
                    tx.insert("b", n, -n).unwrap();
                    sync.send(()).unwrap();
                    ready.recv().unwrap();
                    tx.rollback();
                    sync.send(()).unwrap();
                    ready.recv().unwrap();
                }
                tx.insert("a", 9, 9).unwrap();
                tx.commit().unwrap();
            });
            let mut reader = e.get_transaction().unwrap();
            reader.read_visibility_scope_modifier_generate_new_table_for_read = true;
            reader.read_visibility_scope_modifier_dirty_read = true;
            for n in 1..=4 {
                prepared.recv_timeout(Duration::from_secs(5)).unwrap();
                let row = reader
                    .select_with_read_visibility_scope::<i32, i32>("a", n)
                    .unwrap();
                let pinned = e.drafts()["b"].upgrade().unwrap();
                let state = e.lock().unwrap();
                proceed.send(()).unwrap();
                let result = prepared.recv_timeout(Duration::from_secs(5));
                drop(state);
                result.expect("local rollback blocked on engine state");
                assert!(e.drafts().is_empty());
                assert_eq!(row.value().unwrap(), Some(n));
                for table in ["a", "b"] {
                    assert!(
                        !reader
                            .select_with_read_visibility_scope::<i32, i32>(table, n)
                            .unwrap()
                            .exists()
                    );
                }
                drop(pinned);
                proceed.send(()).unwrap();
            }
            writer.join().unwrap();
            assert!(e.drafts().is_empty());
            assert_eq!(reader.count("a").unwrap(), 1);
            assert_eq!(reader.count("b").unwrap(), 0);
        });
    }

    #[test]
    fn exclusive_waiter_prevents_shared_overtaking() {
        check_fifo(true)
    }
    #[test]
    fn write_set_is_reserved_atomically_in_order() {
        check_fifo(false)
    }

    #[test]
    fn a_cycle_through_an_earlier_waiter_terminates_the_extending_writer() {
        let db = DBreezeEngine::with_config(crate::Configuration {
            notify_ahead_when_write_table_possible_deadlock: false,
            ..Default::default()
        })
        .unwrap();
        let e = &db;
        thread::scope(|s| {
            let mut first = e.get_transaction().unwrap();
            first.insert("a", 1, 1).unwrap();
            let second = s.spawn(|| {
                let mut tx = e.get_transaction().unwrap();
                tx.synchronize_tables(&["a", "b"]).unwrap();
                assert_eq!(tx.count("a").unwrap(), 0);
                tx.insert("a", 1, 2).unwrap();
                tx.commit().unwrap();
            });
            wait_for_queue(e, false, 1);
            let error = first.insert("b", 1, 1).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Deadlock);
            assert!(first.is_terminated());
            assert!(first.commit().is_err());
            second.join().unwrap();
            let mut successor = e.get_transaction().unwrap();
            successor.synchronize_tables(&["a"]).unwrap();
            drop(first);
            assert!(e.get_transaction().is_err());
            assert_eq!(
                successor.select::<_, i32>("a", 1).unwrap().value().unwrap(),
                Some(2)
            );
            assert_eq!(e.lock().unwrap().writers.held.len(), 1);
        })
    }
}
