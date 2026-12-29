# Python connector validation

Use a clean checkout and a standard CPython with the GIL enabled. Run the following from `PythonCnnector`. Keep Cargo output, temporary databases and virtual environments under the Rust checkout's `.artifacts` directory. The examples below use PowerShell and Windows x64. For Unix, use the corresponding executables under `bin`.

## Build and test

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$work = Join-Path (Resolve-Path ..) ('.artifacts/py-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path "$work/tests" -Force | Out-Null
$env:TMP = $env:TEMP = $env:DBREEZE_TEST_ROOT = "$work/tests"
$env:CARGO_TARGET_DIR = "$work/target"
$env:MYPY_CACHE_DIR = "$work/mypy"
foreach ($envName in 'tools','baseline','candidate') {
    python -m venv "$work/$envName"
}
$build = "$work/tools/Scripts/python.exe"
$old = "$work/baseline/Scripts/python.exe"
$new = "$work/candidate/Scripts/python.exe"
& $build -m pip install maturin==1.17.3 abi3audit==0.0.26 twine==7.0.0 mypy==2.5.0
& $old -m pip install --only-binary=:all: dbreeze==0.118.0
cargo fmt --check
cargo clippy --release --locked -- -D warnings
& $build -m maturin build --locked --release --out "$work/dist"
& $build -m maturin sdist -o "$work/dist"
$wheel = (Get-ChildItem "$work/dist/*.whl").FullName
$sdist = (Get-ChildItem "$work/dist/*.tar.gz").FullName
& $new -m pip install --no-index --no-deps $wheel
& $build -m pip install --no-index --no-deps $wheel
& $build -m mypy.stubtest dbreeze
& $build -m mypy --strict --python-version 3.10 python/dbreeze/__init__.pyi
& $build -m abi3audit --strict --summary $wheel
& $build -m twine check --strict $wheel $sdist
& $build -m pip wheel --no-build-isolation --no-deps --no-index $sdist -w "$work/rebuilt"
& $build -B tools/check_release.py $wheel $sdist (Get-ChildItem "$work/rebuilt/*.whl").FullName
& $build -B -c "import subprocess,sys; subprocess.run([sys.argv[1],'-I','-B','-m','unittest','discover','-s','tests','-v'],timeout=180,check=True)" $new
& $build -B tools/check_compatibility.py $old $new
& $new -I -B tools/check_examples.py
& $build -B tools/probes/check_native.py
& $build -B tools/benchmark.py $old $new "$work/performance.csv"
& $build -B tools/benchmark.py --paired $old $new "$work/paired.csv"
& $build -B tools/compare_search.py $old $new "$work/repeat.csv"
```

The final benchmark runs fresh processes in sequence. Do not run it alongside compilation or other measurements. It records whole-process peak resident memory, p50, p95, throughput and digests. The same workload uses the installed baseline wheel and the candidate. A tool environment with Python 3.11 or later is required for `tomllib`. The package itself supports CPython 3.10 and later.

Validate Windows x64, Linux x64 and ARM64, and macOS Intel. Install the matching wheel in a clean environment on each machine. Run the suite with an external process deadline. Also run `cargo test --locked --all-features` and `cargo clippy --locked --all-targets -- -D warnings` in the parent directory. When all four wheels and the sdist are present, pass them to `tools/check_release.py --complete`. Verify the Python tag against the connector version and the embedded engine against the exact dependency pin and wheel SBOM. The Python patch can advance within a Rust release series. Publishing the same Rust crate again is unnecessary.

## Acceptance and private probes

The updated specification is in `tests/SPEC.md`. The updated acceptance file `tests/test_connector.py` is unchanged. The baseline passes three of its fifteen methods, the candidate passes all fifteen. The earlier inputs under `tests/vnext_original/` refer to an indexing timeout that the owner excluded. That first revision passes eleven methods on the candidate. The archived test has a .original suffix to exclude it from automatic discovery. Test process deadlines still apply.

- N1–N2 hold the index worker at a barrier. Signal the condition variable three times and verify that the waiter rechecks its condition after each wakeup. Confirm another Python thread can observe the queue, that wait cannot return early and that close reports Busy.
- N3 injects a failure before processing, observes it twice, resumes twice and verifies one pass. N4 distinguishes queue entries from document IDs with WABI, two BM25 tables and mixed work.
- N5–N7 stop actual in-flight searches at native checkpoints, including HNSW, the transition to the vector channel and the second query in a batch. Check shared and unrelated signals, caller-controlled commit and rollback, and recovery after cancellation.
- N8 compares random ordered ranges and pages with a Python model on disk and in memory. N9 covers transaction ownership, repeated close, worker failure, reentry, decode failures and reopening.
- The private tool builds a separate source copy under `.artifacts`. It injects synchronization, counters and an intentional worker panic only in that copy. The expected panic tests the disconnected worker channel. Never distribute the private wheel. Run the public suite against the regular wheel, which must expose no probe functions.

A release needs a separate owner instruction. The build, tests and benchmark above do not publish anything.
