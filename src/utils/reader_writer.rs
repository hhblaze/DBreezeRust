//! Explicit DBreeze reader/writer locks. The .NET spin variant also uses
//! ReaderWriterLockSlim. Both wrappers block and forbid recursive acquisition.
use crate::{Result, invalid};
use std::{
    collections::HashSet,
    marker::PhantomData,
    rc::Rc,
    sync::{Condvar, Mutex},
    thread::{self, ThreadId},
};

/// Exception classes for incompatible lock operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockError {
    Recursion,
    Synchronization,
    Disposed,
}
impl LockError {
    pub fn from_io(error: &std::io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
    pub fn exception_name(self) -> &'static str {
        match self {
            Self::Recursion => "LockRecursionException",
            Self::Synchronization => "SynchronizationLockException",
            Self::Disposed => "ObjectDisposedException",
        }
    }
}
impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.exception_name())
    }
}
impl std::error::Error for LockError {}
impl From<LockError> for std::io::Error {
    fn from(error: LockError) -> Self {
        Self::new(std::io::ErrorKind::InvalidData, error)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Read,
    Write,
    Upgradeable,
}
#[derive(Default)]
struct Owners {
    readers: HashSet<ThreadId>,
    writer: Option<ThreadId>,
    upgrade: Option<ThreadId>,
    waiting: usize,
    writers: usize,
    disposed: bool,
}

impl Owners {
    fn permitted(&self, mode: Mode, id: ThreadId) -> bool {
        if self.writer == Some(id) || self.readers.contains(&id) {
            return false;
        }
        mode != Mode::Upgradeable || self.upgrade != Some(id)
    }
    fn available(&self, mode: Mode, id: ThreadId) -> bool {
        if self.writer.is_some() {
            return false;
        }
        match mode {
            Mode::Read => self.writers == 0 || self.upgrade == Some(id),
            Mode::Upgradeable => self.writers == 0 && self.upgrade.is_none(),
            Mode::Write => {
                self.readers.is_empty() && (self.upgrade.is_none() || self.upgrade == Some(id))
            }
        }
    }
}

#[derive(Default)]
struct Lock {
    state: Mutex<Owners>,
    changed: Condvar,
}
impl Lock {
    fn acquire(&self, mode: Mode) -> Result<()> {
        let id = thread::current().id();
        let err = |_| invalid("reader/writer lock poisoned");
        let mut state = self.state.lock().map_err(err)?;
        if state.disposed {
            return Err(LockError::Disposed.into());
        }
        if !state.permitted(mode, id) {
            return Err(LockError::Recursion.into());
        }
        if !state.available(mode, id) {
            state.waiting += 1;
            if mode == Mode::Write {
                state.writers += 1;
            }
            while !state.available(mode, id) {
                state = self.changed.wait(state).map_err(err)?;
            }
            if mode == Mode::Write {
                state.writers -= 1;
            }
            state.waiting -= 1;
        }
        match mode {
            Mode::Read => {
                state.readers.insert(id);
            }
            Mode::Write => state.writer = Some(id),
            Mode::Upgradeable => state.upgrade = Some(id),
        }
        Ok(())
    }
    fn release(&self, mode: Mode) -> Result<()> {
        let id = thread::current().id();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match mode {
            Mode::Read if state.readers.remove(&id) => {}
            Mode::Write if state.writer == Some(id) => state.writer = None,
            Mode::Upgradeable if state.upgrade == Some(id) => state.upgrade = None,
            _ => return Err(LockError::Synchronization.into()),
        }
        drop(state);
        self.changed.notify_all();
        Ok(())
    }
    fn enter(&self, mode: Mode) -> Result<Guard<'_>> {
        self.acquire(mode)?;
        Ok(Guard {
            lock: self,
            mode,
            thread_bound: PhantomData,
        })
    }
}
struct Guard<'a> {
    lock: &'a Lock,
    mode: Mode,
    thread_bound: PhantomData<Rc<()>>,
}
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        let _ = self.lock.release(self.mode);
    }
}

macro_rules! guard {
    ($name:ident,$exit:ident) => {
        #[must_use = "retain this guard for the duration of the lock"]
        pub struct $name<'a>(Guard<'a>);
        impl $name<'_> {
            /// Release now. Dropping the guard has the same effect.
            pub fn $exit(self) {
                drop(self.0);
            }
        }
    };
}
guard!(ReadLockGuard, exit_read_lock);
guard!(WriteLockGuard, exit_write_lock);
guard!(UpgradeableReadLockGuard, exit_upgradeable_read_lock);

macro_rules! lock {
    ($name:ident) => {
        #[derive(Default)]
        pub struct $name(Lock);
        impl $name {
            pub fn new() -> Self {
                Self::default()
            }
            pub fn enter_read_lock(&self) -> Result<ReadLockGuard<'_>> {
                self.0.enter(Mode::Read).map(ReadLockGuard)
            }
            pub fn enter_write_lock(&self) -> Result<WriteLockGuard<'_>> {
                self.0.enter(Mode::Write).map(WriteLockGuard)
            }
        }
    };
}
lock!(DbReaderWriterLock);
lock!(DbReaderWriterSpinLock);

impl DbReaderWriterLock {
    /// At most one upgradeable reader may coexist with ordinary readers.
    /// Keep this guard while entering and leaving the write lock to downgrade.
    pub fn enter_upgradeable_read_lock(&self) -> Result<UpgradeableReadLockGuard<'_>> {
        self.0
            .enter(Mode::Upgradeable)
            .map(UpgradeableReadLockGuard)
    }
    /// Close an idle lock. Failure leaves it usable and disposal may be retried.
    pub fn dispose(&self) -> Result<()> {
        let mut s = self
            .0
            .state
            .lock()
            .map_err(|_| invalid("reader/writer lock poisoned"))?;
        if s.writer.is_some() || !s.readers.is_empty() || s.upgrade.is_some() || s.waiting != 0 {
            return Err(LockError::Synchronization.into());
        }
        s.disposed = true;
        Ok(())
    }
}

// Separate types prevent a manual Exit from invalidating a live RAII guard.
macro_rules! manual_lock {
    ($name:ident) => {
        /// CLR-style paired operations. Every successful entry requires
        /// an explicit exit from the same thread, including on errors.
        #[derive(Default)]
        pub struct $name(Lock);
        impl $name {
            pub fn new() -> Self {
                Self::default()
            }
            pub fn enter_read_lock(&self) -> Result<()> {
                self.0.acquire(Mode::Read)
            }
            pub fn enter_write_lock(&self) -> Result<()> {
                self.0.acquire(Mode::Write)
            }
            pub fn exit_read_lock(&self) -> Result<()> {
                self.0.release(Mode::Read)
            }
            pub fn exit_write_lock(&self) -> Result<()> {
                self.0.release(Mode::Write)
            }
        }
    };
}
manual_lock!(Net8ReaderWriterLock);
manual_lock!(Net8ReaderWriterSpinLock);

impl Net8ReaderWriterLock {
    pub fn enter_upgradeable_read_lock(&self) -> Result<()> {
        self.0.acquire(Mode::Upgradeable)
    }
    pub fn exit_upgradeable_read_lock(&self) -> Result<()> {
        self.0.release(Mode::Upgradeable)
    }
    /// Retry after leaving the lock or after all waiters have finished.
    /// A caller holding the lock cannot close it.
    pub fn dispose(&self) -> Result<()> {
        let mut state = self
            .0
            .state
            .lock()
            .map_err(|_| invalid("reader/writer lock poisoned"))?;
        if state.disposed {
            return Ok(());
        }
        let id = thread::current().id();
        if state.readers.contains(&id)
            || state.writer == Some(id)
            || state.upgrade == Some(id)
            || state.waiting != 0
        {
            return Err(LockError::Synchronization.into());
        }
        state.disposed = true;
        Ok(())
    }
}
