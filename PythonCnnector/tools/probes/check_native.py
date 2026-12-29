"""Build a test-only connector outside the checkout. Never package these probes."""

import argparse
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def inject(path, marker, before):
    data = path.read_text("utf-8")
    if data.count(marker) != 1:
        raise RuntimeError(f"Check instrumentation point in {path}: {marker}")
    path.write_text(data.replace(marker, before + marker), "utf-8")


def stage(work):
    src = work / "source"
    binding = src / "PythonCnnector"
    src.mkdir()
    for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE", "LICENSE-DBreeze"):
        shutil.copyfile(ROOT / name, src / name)
    shutil.copytree(ROOT / "src", src / "src")
    shutil.copytree(ROOT / "benches", src / "benches")
    shutil.copytree(
        ROOT / "PythonCnnector",
        binding,
        ignore=shutil.ignore_patterns("target", "dist", "__pycache__", "_docs", "tools"),
    )
    shutil.copyfile(Path(__file__).with_name("gate.rs"), src / "src/gate.rs")
    with (src / "src/lib.rs").open("a", encoding="utf-8") as f:
        f.write("\n#[allow(missing_docs)] pub mod gate;\n")
    idx = src / "src/engine/indexer.rs"
    inject(
        idx,
        "while s.indexer.requested || s.indexer.running {",
        'crate::gate::event("wait");\n        ',
    )
    inject(
        idx,
        'self.notify_index("TextDefferedIndexingHasStarted", None);',
        'crate::gate::event("started");\n            ',
    )
    inject(
        idx,
        "let mut parked =",
        'if crate::gate::event("drain") { return Err(io::Error::other("test indexing failure")); }\n        ',
    )
    inject(idx, "s.ensure_operable()?;", 'crate::gate::event("woken");\n            ')
    inject(
        idx,
        "pub fn pending_index_tasks(&self)",
        """pub fn probe_notify(&self) -> Result<()> {
            let _guard = self.lock()?;
            self.health.changed.notify_all();
            Ok(())
        }
        """,
    )
    inject(
        binding / "src/engine.rs",
        "fn pending_index_tasks(&self,",
        """fn _pulse(&self) -> PyResult<()> {
            self.acquire()?.probe_notify().map_err(error)
        }
        """,
    )
    rank = src / "src/text_bm25/rank.rs"
    inject(rank, "if self\n            .cancellation", "crate::gate::checkpoint();\n        ")
    requests = binding / "src/search.rs"
    inject(requests, "let result = match op {", "dbreeze::gate::begin();\n        ")
    inject(requests, "match result {", "dbreeze::gate::checkpoint();\n        ")
    for label, marker in (
        ("hybrid", "let v = vectors(self, table, &h, q, q.vector_window)?;"),
        ("bm25", "let mut cursors ="),
        ("block", "let eligible = allowed(tx, table, h, &q.filter, bucket)?;"),
        ("hnsw", "let ids = tx.vectors_search_similar(graph, &input, k, true)?;"),
        ("exact", "for row in records(tx, table, &[DOC], h)? {"),
        ("explain", "for hit in &mut out.items {\n            q.check_cancelled()?;"),
        ("fusion", "out.items = fuse_rrf("),
    ):
        inject(rank, marker, f'crate::gate::event("{label}");\n')
    native = binding / "src/lib.rs"
    inject(native, "let _ = reply.send(f(t));", 'dbreeze::gate::event("job");\n')
    inject(native, "let r = row?;", 'dbreeze::gate::event("scan_row");\n')
    inject(
        native,
        "fn commit(&self,",
        """
    fn _wabi(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |t| t.text_insert_deferred("wabi", b"id", "", "alpha"))
    }
    fn _fail_worker(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |_| panic!("injected worker failure"))
    }
    """,
    )
    inject(
        native,
        "m.add_class::<CancellationToken>()?;",
        """
    #[pyfunction]
    fn _arm(name: String, first: usize, count: usize, fail: bool) {
        dbreeze::gate::arm(name, first, count, fail);
    }
    #[pyfunction]
    fn _seen(py: Python<'_>, name: String, count: usize) -> usize {
        py.detach(move || dbreeze::gate::seen(name, count))
    }
    #[pyfunction]
    fn _release() { dbreeze::gate::release(); }
    #[pyfunction]
    fn _max_ns() -> u64 { dbreeze::gate::take_max() }
    m.add_function(wrap_pyfunction!(_max_ns, m)?)?;
    m.add_function(wrap_pyfunction!(_arm, m)?)?;
    m.add_function(wrap_pyfunction!(_seen, m)?)?;
    m.add_function(wrap_pyfunction!(_release, m)?)?;
    """,
    )
    return binding


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    base = ROOT / ".artifacts"
    base.mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="connector-instrumented-", dir=base))
    print(work, flush=True)
    binding = stage(work)
    build = [
        sys.executable,
        "-m",
        "maturin",
        "build",
        "--release",
        "--locked",
        "--out",
        str(work / "private"),
        "--target-dir",
        str(work / "target"),
    ]
    if args.offline:
        build.append("--offline")
    subprocess.run(build, cwd=binding, check=True)
    target = work / "private-installed"
    (wheel,) = (work / "private").glob("*.whl")
    subprocess.run(
        [
            sys.executable,
            "-m",
            "pip",
            "install",
            "--no-index",
            "--no-deps",
            "--target",
            str(target),
            str(wheel),
        ],
        check=True,
    )
    subprocess.run(
        [sys.executable, "-I", "-B", str(Path(__file__).with_name("native_cases.py")), str(target)],
        cwd=work,
        timeout=180,
        check=True,
    )
