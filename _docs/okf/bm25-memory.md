---
type: report
title: DBreezeRust BM25 transaction and maintenance memory
description: Live allocations and private peaks in the page-backed index, plus proposed changes to bound scratch space.
sources:
  - id: staging
    resource: "../../src/text_bm25/storage.rs"
  - id: publish
    resource: "../../src/text_bm25/pages.rs"
  - id: contract
    resource: "../../src/text_bm25/mod.rs"
  - id: measures
    resource: "../../../_docs/findings/bm25-memory-2026-12-28/report.md"
  - id: proposal
    resource: "../../../_docs/okf/bm25-memory.md"
---

# DBreezeRust BM25 transaction and maintenance memory

Historical baseline before [deferred writes and streaming page updates](text-bm25.md). The [new working-tree measurements](../../../_docs/findings/bm25-background-2026-12-28/report.md) include both commit modes, verification summaries and scratch space.

28 December 2026. Working tree in Release, Windows x64, rustc 1.101.0. The private allocator probe is limited to disposable source copies. See [measurements and definitions](../../../_docs/findings/bm25-memory-2026-12-28/report.md) and [phase data](../../../_docs/findings/bm25-memory-2026-12-28/memory.csv).

## Observations

- At 250,000 documents with 19 shared terms the pending draft retained 597.6 MiB of allocator requests. Commit peaked at 1,021.1 MiB of outstanding allocations and 1,247.2 MiB of sampled process private bytes. At 100,000 documents, a draft read peaked at 499.0 MiB of process private bytes. Commit reached 501.9 MiB.
- A hundred 1,000-document calls in one transaction retained the same 239.1 MiB as one 100,000-document call. A hundred separate commits reduced the maximum private sample during staging and commit to 9.0 MiB but raised cumulative allocations from 1,072.6 to 3,155.3 MiB. A transaction boundary is observable by other readers.
- Reopened Verify and Rebuild at 250,000 documents each reached 111.3 MiB of outstanding allocations. The sampled private peaks were 120.3 and 120.8 MiB. Both retained about 32.5 MiB of allocations after returning with a populated default page cache. Verify allocated a cumulative 2,003.1 MiB. At 10,000 documents, changing from shared terms to 170,002 distinct terms raised its private peak from 9.5 to 84.6 MiB.
- Integral-valued coordinates in a 384-dimensional synthetic vector used one document per 4 KiB leaf. The .NET writer fit two. [Decoded JSON and cross-engine checks](../../../_docs/findings/bm25-memory-2026-12-28/vectors.csv) matched for 512 documents. Measure fractional values separately.

## Lifetime analysis and proposed changes

1. `text_bm25_insert_batch` validates into a private map before updating `Draft.docs`. This preserves batch failure semantics and the final operation per ID. The map holds the prepared documents, including field tokens and vector arrays, until the transaction ends. Avoid retaining both prepared and encoded documents. Preserve the current batch rollback boundary when externalizing large pending sets.
2. `view` constructs values, changed posting blocks, lengths, frequency counts and masks. Draft reads can trigger this work before `prepare` repeats it. Build a reusable sorted delta with point and prefix access. Fold old and final values by ID and by 128-ID group. Keep a direct path for small writes. Process input runs with bounded fan-in using the disk table's placement policy. Apply the same budget to multiple tables in one transaction.
3. `pages::publish` moves the changes map into a vector. `Writer::edit` copies changed keys and values into a merged leaf map. With an empty root this can include the entire input. Stream a sorted merge into `split` and emit the next separator as each page fills. Bound the queue of retired links as well as payloads. Keep protected revisions and the existing publication protocol.
4. `reconstruct` emits packed frequencies directly but retains the full expected map plus a separate ordered DF result. `pages::verify` retains visited addresses in a BTreeSet. Spill sorted expected blocks and addresses and compare exact streams. Rebuild can discard equal records immediately. Verify must still return its full DF map under the current API. A future summary variant could omit that output. Treat the full vector list in graph rebuild as a separate lifetime.
5. The [shared proposal](../../../_docs/okf/bm25-memory.md) specifies file isolation, MEMORY semantics, failure handling and cross-engine tests. Nothing here changes the current format or published API.

## Validation on the same working tree

Tests ran from DBreezeRust with scratch data under .artifacts. `cargo test --locked --offline --all-features` passed [1,009 tests in 67 groups](../../../_docs/findings/bm25-memory-2026-12-28/cargo-tests.csv) including the doctest, with no failures or ignored tests. `cargo fmt --check`, `cargo clippy --offline --locked --all-targets -- -D warnings` and all three PythonCnnector tests passed.

The first `tools/check.ps1` run passed the five Python tool groups (55 tests), formatting and Cargo checks, then failed to link the external vector probe. Cargo 1.101.0 used multiple per-package dependency directories. The vector ownership, queue name and restore guard launchers now use the same `Get-DBreezeRustDependencies` helper as the other probes. The full `tools/check.ps1 -TableMaintenanceOnly` rerun passed, including WABI, HNSW, restore and both directions of file exchange. The separate `tools/audit-144.ps1` run passed against the pinned .NET 1.149.2026.1227 release. Windows denied hard links in the sandbox. The targeted `--opening-links`, `--registered-links` and `--closed-links` runs outside the sandbox passed on fresh disposable fixtures.

`tools/interop.ps1` reported 99 PASS lines, including bidirectional writes, 351 matching remote replies, 24 matching files and resumed Rust recovery. It then stopped at `tools/build-hooks.ps1`. The [reference snapshot](porting-handoff-1.149.md) lacks `reference.sha256` and `hooks/DBreeze.dll`. The net8.0 release hash matched `1E5AF7B3…`. A regular DLL or a different instrumented build cannot stand in for the missing pinned build. Hook-dependent tests and the remaining steps of the extended script are unverified. These results do not constitute a complete release check.

## Ordinary key-value workloads

The [fresh three-engine comparison](../benchmarks/windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28.md) measured all 234 timings and 18 process peaks on the ordinary Release builds without the isolated memory experiment. Median peak private commit across the suite was 163.7 MiB for Rust, 67.8 MiB for .NET and 28.0 MiB for SQLite. Results and checksum signatures matched the archived workloads. The timing differences between runs do not isolate the effect of any source change.
