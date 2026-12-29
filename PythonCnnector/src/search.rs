//! Search cancellation travels separately from the JSON request. The caller
//! can set the atomic flag even while the owning session is running a query.
use dbreeze::{Transaction, text_bm25::Query};
use pyo3::prelude::*;
use std::{
    io::{ErrorKind, Result},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// One-way, thread-safe stop signal for one search or a group of searches.
#[pyclass(frozen, module = "dbreeze")]
#[derive(Default)]
pub(super) struct CancellationToken {
    pub(super) flag: Arc<AtomicBool>,
}

#[pymethods]
impl CancellationToken {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// Request cancellation. Repeated calls are harmless.
    fn cancel(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    /// Whether cancellation has been requested.
    #[getter]
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
}

// None means confirmed cancellation. Never reinterpret unrelated I/O errors.
pub(super) fn search(
    t: &mut Transaction<'_>,
    op: &str,
    table: &str,
    data: &str,
    token: Option<Arc<AtomicBool>>,
) -> Result<Option<String>> {
    let cancelled = || token.as_ref().is_some_and(|f| f.load(Ordering::Relaxed));
    if cancelled() {
        return Ok(None);
    }
    let queries: Vec<Query> = serde_json::from_str(data)?;
    let mut answers = Vec::with_capacity(queries.len());
    for mut q in queries {
        if cancelled() {
            return Ok(None);
        }
        q.cancellation = token.clone();
        let result = match op {
            "text" => t.text_bm25_search(table, &q),
            "vector" => t.text_vector_search(table, &q),
            "hybrid" => t.text_hybrid_rrf_search(table, &q),
            _ => return Err(std::io::Error::from(ErrorKind::InvalidInput)),
        };
        match result {
            Err(e)
                if e.kind() == ErrorKind::Interrupted
                    && cancelled()
                    && e.to_string() == "Cancelled" =>
            {
                return Ok(None);
            }
            other => answers.push(other?),
        }
    }
    if cancelled() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(&answers)?))
}
