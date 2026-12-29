//! Take a short-lived lease before detaching from Python. Closing never waits
//! for a lease under the GIL, and the index worker never needs this mutex.
use super::{Session, closed, error};
use dbreeze::DBreezeEngine;
use pyo3::{exceptions::PyRuntimeError, prelude::*};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
};

#[pyclass(frozen)]
pub(super) struct Engine {
    db: Mutex<Option<Arc<DBreezeEngine>>>,
    // Distinguish open (or starting) sessions from other short engine calls.
    sessions: Arc<()>,
}

impl Engine {
    fn acquire(&self) -> PyResult<Arc<DBreezeEngine>> {
        self.db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(closed)
    }
}

#[pymethods]
impl Engine {
    #[new]
    #[pyo3(signature=(path=None,bm25_sort_buffer_size=None))]
    fn new(
        py: Python<'_>,
        path: Option<PathBuf>,
        bm25_sort_buffer_size: Option<usize>,
    ) -> PyResult<Self> {
        let db = py
            .detach(move || match bm25_sort_buffer_size {
                Some(bytes) => {
                    if path
                        .as_deref()
                        .and_then(|p| p.to_str())
                        .is_some_and(|s| s.trim().is_empty())
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "empty database path",
                        ));
                    }
                    dbreeze::Configuration {
                        folder: path,
                        ..Default::default()
                    }
                    .with_bm25_sort_buffer_size(bytes)
                    .open()
                }
                None => match path {
                    Some(p) => DBreezeEngine::open(p),
                    None => DBreezeEngine::memory(),
                },
            })
            .map_err(error)?;
        Ok(Self {
            db: Mutex::new(Some(Arc::new(db))),
            sessions: Arc::new(()),
        })
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        let db = {
            let mut slot = self.db.lock().unwrap_or_else(|e| e.into_inner());
            if Arc::strong_count(&self.sessions) > 1 {
                return Err(PyRuntimeError::new_err("ActiveTransaction"));
            }
            if slot.as_ref().is_some_and(|db| Arc::strong_count(db) > 1) {
                return Err(PyRuntimeError::new_err("Busy"));
            }
            slot.take()
        };
        py.detach(move || drop(db));
        Ok(())
    }

    fn pending_index_tasks(&self, py: Python<'_>) -> PyResult<u64> {
        let db = self.acquire()?;
        py.detach(move || db.pending_index_tasks()).map_err(error)
    }

    fn resume_text_indexing(&self, py: Python<'_>) -> PyResult<()> {
        let db = self.acquire()?;
        py.detach(move || db.resume_text_indexing()).map_err(error)
    }

    fn wait_for_text_indexing(&self, py: Python<'_>) -> PyResult<bool> {
        let db = self.acquire()?;
        py.detach(move || db.wait_for_text_indexing())
            .map_err(|e| {
                if e.kind() == io::ErrorKind::Other {
                    PyRuntimeError::new_err(("IndexingFailed", e.to_string()))
                } else {
                    error(e)
                }
            })?;
        Ok(true)
    }

    fn begin(&self, py: Python<'_>) -> PyResult<Session> {
        let (db, session) = {
            let slot = self.db.lock().unwrap_or_else(|e| e.into_inner());
            (
                slot.as_ref().ok_or_else(closed)?.clone(),
                self.sessions.clone(),
            )
        };
        let (sender, receiver) = mpsc::channel::<super::Job>();
        let (ready, wait) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("dbreeze-python".into())
            .spawn(move || {
                let _session = session;
                match db.get_transaction() {
                    Ok(mut tx) => {
                        if ready.send(Ok(())).is_err() {
                            return;
                        }
                        for job in receiver {
                            job(&mut tx);
                        }
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                    }
                }
            })
            .map_err(error)?;
        py.detach(move || wait.recv())
            .map_err(|_| super::worker_failed())?
            .map_err(error)?;
        Ok(Session {
            owner: thread::current().id(),
            sender: Some(sender),
            worker: Some(worker),
        })
    }
}
