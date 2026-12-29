//! CPython bindings for DBreeze.
//! Each Python transaction owns a worker. The worker borrows its Arc locally
//! and drops the DBreeze transaction on the thread that created it. Only owned
//! requests cross the channel; no Python reference is used without the GIL.
use dbreeze::{DBreezeEngine, Scan, Transaction, text_bm25::*};
use pyo3::{
    exceptions::{PyOSError, PyRuntimeError, PyValueError},
    prelude::*,
};
use serde_json::Value;
use std::{
    io::{self, Result as Io},
    path::PathBuf,
    sync::{Arc, mpsc},
    thread::{self, JoinHandle, ThreadId},
};

type Job = Box<dyn FnOnce(&mut Transaction<'_>) + Send>;
type Pair = (Vec<u8>, Option<Vec<u8>>);

fn error(e: io::Error) -> PyErr {
    if matches!(
        e.kind(),
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData
    ) {
        PyValueError::new_err(e.to_string())
    } else {
        PyOSError::new_err(e.to_string())
    }
}
fn closed() -> PyErr {
    PyRuntimeError::new_err("Closed")
}

#[pyclass]
struct Engine {
    db: Option<Arc<DBreezeEngine>>,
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
            db: Some(Arc::new(db)),
        })
    }
    fn close(&mut self, py: Python<'_>) -> PyResult<()> {
        if self.db.as_ref().is_some_and(|db| Arc::strong_count(db) > 1) {
            return Err(PyRuntimeError::new_err("ActiveTransaction"));
        }
        let db = self.db.take();
        py.detach(move || drop(db));
        Ok(())
    }
    fn begin(&self, py: Python<'_>) -> PyResult<Session> {
        let db = self.db.as_ref().ok_or_else(closed)?.clone();
        let (sender, receiver) = mpsc::channel::<Job>();
        let (ready, wait) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("dbreeze-python".into())
            .spawn(move || match db.get_transaction() {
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
            })
            .map_err(error)?;
        py.detach(move || wait.recv())
            .map_err(|_| closed())?
            .map_err(error)?;
        Ok(Session {
            owner: thread::current().id(),
            sender: Some(sender),
            worker: Some(worker),
        })
    }
}
#[pyclass]
struct Session {
    owner: ThreadId,
    sender: Option<mpsc::Sender<Job>>,
    worker: Option<JoinHandle<()>>,
}
impl Session {
    fn check(&self) -> PyResult<()> {
        if thread::current().id() != self.owner {
            return Err(PyRuntimeError::new_err("WrongThread"));
        }
        Ok(())
    }
    fn run<T: Send + 'static>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&mut Transaction<'_>) -> Io<T> + Send + 'static,
    ) -> PyResult<T> {
        self.check()?;
        let sender = self.sender.as_ref().ok_or_else(closed)?;
        let (reply, wait) = mpsc::sync_channel(1);
        sender
            .send(Box::new(move |t| {
                let _ = reply.send(f(t));
            }))
            .map_err(|_| closed())?;
        py.detach(move || wait.recv())
            .map_err(|_| closed())?
            .map_err(error)
    }
}
#[pymethods]
impl Session {
    fn close(&mut self, py: Python<'_>) -> PyResult<()> {
        self.check()?;
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            py.detach(move || worker.join())
                .map_err(|_| PyRuntimeError::new_err("WorkerFailed"))?;
        }
        Ok(())
    }
    fn commit(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |t| t.commit())
    }
    fn rollback(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |t| t.rollback_net8())
    }
    fn synchronize_tables(&self, py: Python<'_>, names: Vec<String>) -> PyResult<()> {
        self.run(py, move |t| {
            t.synchronize_tables(&names.iter().map(String::as_str).collect::<Vec<_>>())
        })
    }
    #[pyo3(signature=(table,key,value))]
    fn insert(
        &self,
        py: Python<'_>,
        table: String,
        key: Vec<u8>,
        value: Option<Vec<u8>>,
    ) -> PyResult<bool> {
        self.run(py, move |t| {
            Ok(match value {
                Some(v) => t.insert(&table, key, v)?,
                None => t.insert(&table, key, None::<i64>)?,
            }
            .was_updated)
        })
    }
    fn select(
        &self,
        py: Python<'_>,
        table: String,
        key: Vec<u8>,
    ) -> PyResult<(bool, Option<Vec<u8>>)> {
        self.run(py, move |t| {
            let row = t.select::<_, Vec<u8>>(&table, key)?;
            Ok((row.exists(), row.value()?))
        })
    }
    fn remove_key(&self, py: Python<'_>, table: String, key: Vec<u8>) -> PyResult<bool> {
        self.run(py, move |t| t.remove_key(&table, key))
    }
    #[pyo3(signature=(table,backward,limit,start,inclusive))]
    fn scan(
        &self,
        py: Python<'_>,
        table: String,
        backward: bool,
        limit: usize,
        start: Option<Vec<u8>>,
        inclusive: bool,
    ) -> PyResult<Vec<Pair>> {
        self.run(py, move |t| {
            let mut s = Scan::default().pin_snapshot().eager();
            if backward {
                s = s.backward();
            }
            if let Some(key) = start {
                s = s.start(key, inclusive)?;
            }
            t.scan::<Vec<u8>, Vec<u8>>(&table, s)?
                .take(limit)
                .map(|row| {
                    let r = row?;
                    let v = r.value()?;
                    Ok((r.key, v))
                })
                .collect()
        })
    }
    fn dispatch(
        &self,
        py: Python<'_>,
        method: String,
        table: String,
        data: String,
    ) -> PyResult<String> {
        self.run(py, move |t| dispatch(t, &method, &table, &data))
    }
}

fn dispatch(t: &mut Transaction<'_>, op: &str, table: &str, data: &str) -> Io<String> {
    match op {
        "create" => t.text_bm25_create(table, &serde_json::from_str(data)?)?,
        "put" => t.text_bm25_insert_batch(table, serde_json::from_str::<Vec<Document>>(data)?)?,
        "delete" => t.text_bm25_remove_batch(table, &serde_json::from_str::<Vec<i64>>(data)?)?,
        "put_deferred" => {
            t.text_bm25_insert_batch_deferred(table, serde_json::from_str::<Vec<Document>>(data)?)?
        }
        "delete_deferred" => {
            t.text_bm25_remove_batch_deferred(table, &serde_json::from_str::<Vec<i64>>(data)?)?
        }
        "pending" => return Ok(t.text_bm25_pending(table)?.to_string()),
        "summary" => return Ok(serde_json::to_string(&t.text_bm25_verify_summary(table)?)?),
        "verify" => return Ok(serde_json::to_string(&t.text_bm25_verify(table)?)?),
        "stats" => return Ok(serde_json::to_string(&t.text_bm25_stats(table)?)?),
        "compact" => return Ok(t.text_bm25_compact(table)?.to_string()),
        "rebuild" => t.text_bm25_rebuild(
            table,
            serde_json::from_str::<Option<String>>(data)?.as_deref(),
        )?,
        "text" | "hybrid" | "vector" => {
            let queries: Vec<Query> = serde_json::from_str(data)?;
            let answers = queries
                .iter()
                .map(|q| match op {
                    "text" => t.text_bm25_search(table, q),
                    "vector" => t.text_vector_search(table, q),
                    _ => t.text_hybrid_rrf_search(table, q),
                })
                .collect::<Io<Vec<_>>>()?;
            return Ok(serde_json::to_string(&answers)?);
        }
        _ => return Err(io::Error::other("InvalidParameter")),
    }
    Ok("null".into())
}
#[pyfunction]
fn analyze(text: &str) -> Vec<String> {
    tokenize(text)
}
#[pyfunction]
fn rrf(py: Python<'_>, data: String) -> PyResult<String> {
    py.detach(move || -> Io<String> {
        let d: Value = serde_json::from_str(&data)?;
        let allowed: Option<std::collections::BTreeSet<i64>> =
            serde_json::from_value(d["allowed"].clone())?;
        let channels: Vec<Channel> = serde_json::from_value(d["lists"].clone())?;
        let hits = fuse_rrf(
            &channels,
            allowed.as_ref(),
            serde_json::from_value(d["c"].clone())?,
            serde_json::from_value(d["limit"].clone())?,
        )?;
        Ok(serde_json::to_string(&hits)?)
    })
    .map_err(error)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Engine>()?;
    m.add_class::<Session>()?;
    m.add_function(wrap_pyfunction!(analyze, m)?)?;
    m.add_function(wrap_pyfunction!(rrf, m)?)?;
    Ok(())
}
