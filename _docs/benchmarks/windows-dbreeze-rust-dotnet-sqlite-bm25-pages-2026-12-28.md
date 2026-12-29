# DBreeze Rust, DBreeze .NET and SQLite 3.55.0 on Windows x64

Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz · 12 logical processors · Windows 10.0.26300 x64 · 28 December 2026

[Timings, checksums and file sizes](windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28-measurements.csv) · [Process memory](windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28-process.csv) · [Builds and input fingerprints](windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28-builds.json)

This run measures the ordinary disk key-value API in working trees containing the first page-backed BM25 implementation. It uses the 13 workloads and inputs of the [reference comparison](windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0.md). All three engines were measured again. The two DBreeze builds include local changes and are identified by their hashes. Neither is a published package. The [BM25 memory study](../../../_docs/findings/bm25-memory-2026-12-28/report.md) measures indexing and maintenance separately.

Rust led .NET by more than 5% in six workloads. .NET led by more than 5% in four, including point reads and prefix traversal. Three were within 5%. SQLite led the 1,000-row commit workload at **2.85×** Rust and **2.87×** .NET throughput. For random inserts in a single transaction, Rust reached **31.75×** SQLite throughput and .NET reached **23.91×**.

Several trials had large outliers. The sixth .NET batched insert took 60.95 seconds against a 13.91-second median. SQLite random delete ranged from 3.15 to 26.51 seconds. All samples were retained. Compared with the archived run, the current median random insert rate was 27.1% lower for Rust, 7.8% lower for .NET and 7.9% lower for SQLite. The earlier series used different builds and ran at a different time. Establishing causality would require alternating the current and previous builds under the same conditions.

## Throughput

| Workload | Operations | Unit | DBreeze Rust | DBreeze .NET | SQLite | Rust / .NET | Rust / SQLite | .NET / SQLite |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sequential bulk insert † | 1,000,000 | writes/s | 2,413,150 | 1,487,064 | 370,381 | 1.62× | 6.52× | 4.01× |
| Sequential insert, batches of 1,000 † | 1,000,000 | writes/s | 72,344 | 71,868 | 206,144 | 1.01× | 0.35× | 0.35× |
| Parallel insert, 20 writers, batches of 50 † | 200,000 | writes/s | 15,707 | 15,784 | 13,107 | 1.00× | 1.20× | 1.20× |
| Random bulk insert | 1,000,000 | writes/s | 1,202,349 | 905,256 | 37,866 | 1.33× | 31.75× | 23.91× |
| Random point reads, 100% hits | 250,000 | queries/s | 451,764 | 550,245 | 138,610 | 0.82× | 3.26× | 3.97× |
| Mixed point reads, 90% hits | 250,000 | queries/s | 495,777 | 557,166 | 158,283 | 0.89× | 3.13× | 3.52× |
| Full forward traversal † | 1,000,000 | rows/s | 2,919,979 | 2,748,573 | 2,361,582 | 1.06× | 1.24× | 1.16× |
| Full backward traversal | 1,000,000 | rows/s | 3,174,029 | 2,635,437 | 2,241,605 | 1.20× | 1.42× | 1.18× |
| Bounded range reads, 1,000 rows per query † | 1,000,000 | rows/s | 2,512,047 | 2,617,632 | 2,480,054 | 0.96× | 1.01× | 1.06× |
| Parallel point reads, 4 readers † | 400,000 | queries/s | 1,306,329 | 1,425,868 | 179,289 | 0.92× | 7.29× | 7.95× |
| Prefix traversal | 1,000,000 | rows/s | 2,087,588 | 2,543,989 | 2,149,636 | 0.82× | 0.97× | 1.18× |
| Random update | 250,000 | writes/s | 55,980 | 40,251 | 37,187 | 1.39× | 1.51× | 1.08× |
| Random delete † | 100,000 | writes/s | 149,374 | 101,479 | 28,612 | 1.47× | 5.22× | 3.55× |

Rates divide the operation count by the median elapsed time of six trials per engine. Ratios use unrounded rates. A dagger (†) marks a longest time over 1.5 times the shortest for at least one engine. Small differences inside the observed spread deserve caution.

<details>
<summary>Elapsed time and spread</summary>

| Workload | DBreeze Rust median (min–max), ms | DBreeze .NET median (min–max), ms | SQLite median (min–max), ms |
| --- | ---: | ---: | ---: |
| Sequential bulk insert | 414.4 (373.9–599.0) | 672.5 (562.5–1,325.9) | 2,699.9 (2,288.2–4,452.3) |
| Sequential insert, batches of 1,000 | 13,822.8 (13,751.2–14,105.8) | 13,914.5 (13,815.5–60,954.2) | 4,851.0 (4,597.4–6,085.1) |
| Parallel insert, 20 writers, batches of 50 | 12,733.5 (12,574.9–13,086.9) | 12,671.4 (12,533.7–12,730.6) | 15,258.5 (13,895.6–21,216.6) |
| Random bulk insert | 831.7 (705.7–994.2) | 1,104.7 (1,027.5–1,414.8) | 26,408.8 (25,782.7–28,483.2) |
| Random point reads, 100% hits | 553.4 (491.1–631.6) | 454.3 (434.7–490.2) | 1,803.6 (1,697.5–2,338.2) |
| Mixed point reads, 90% hits | 504.3 (466.6–559.1) | 448.7 (407.3–579.9) | 1,579.5 (1,507.0–1,708.6) |
| Full forward traversal | 342.5 (309.6–363.3) | 363.8 (342.6–515.9) | 423.4 (401.7–434.2) |
| Full backward traversal | 315.1 (296.9–357.3) | 379.4 (356.3–415.9) | 446.1 (435.6–481.2) |
| Bounded range reads, 1,000 rows per query | 398.1 (378.4–487.4) | 382.0 (374.8–462.8) | 403.2 (374.0–1,040.1) |
| Parallel point reads, 4 readers | 306.2 (258.3–318.9) | 280.5 (257.8–348.0) | 2,231.0 (2,030.0–3,544.5) |
| Prefix traversal | 479.0 (439.4–570.0) | 393.1 (380.7–542.9) | 465.2 (436.6–629.4) |
| Random update | 4,465.9 (4,359.4–5,039.6) | 6,211.1 (5,845.1–7,777.5) | 6,722.8 (6,178.7–7,111.8) |
| Random delete | 669.5 (602.1–791.1) | 985.4 (925.8–1,738.9) | 3,495.1 (3,150.2–26,511.0) |

</details>

## Disk space and memory

Median sum of logical file lengths in each database directory after all handles close. Updates and deletes use separate copies of the sequential database. These sizes exclude temporary peaks and filesystem allocation overhead.

| Workload | DBreeze Rust, MiB | DBreeze .NET, MiB | SQLite, MiB |
| --- | ---: | ---: | ---: |
| Sequential bulk insert | 265.2 | 265.2 | 261.1 |
| Sequential insert, batches of 1,000 | 265.5 | 265.5 | 261.1 |
| Parallel insert, 20 writers, batches of 50 | 54.1 | 54.1 | 52.3 |
| Random bulk insert | 265.2 | 265.2 | 296.5 |
| Prefix traversal | 269.2 | 269.2 | 280.3 |
| Random update | 332.2 | 332.2 | 261.1 |
| Random delete | 271.9 | 271.9 | 261.1 |

Median of six Windows process peaks. Each includes warm-up, verification and all workloads. The working set includes resident mapped pages. Private commit records committed process memory. Neither counter attributes allocations to individual workloads.

| Engine | Peak working set, MiB | Peak private commit, MiB |
| --- | ---: | ---: |
| DBreeze Rust | 332.9 | 163.7 |
| DBreeze .NET | 342.8 | 67.8 |
| SQLite | 32.1 | 28.0 |

## Method

- **Builds.** The current Cargo library (0.117.0, Release) was linked into the [Rust and SQLite runner](../../tools/windows-sqlite/bench.rs). The unsigned net8.0 library (1.149.2026.1227) was loaded by a driver using the existing .NET benchmark workload bodies. Its SHA-256 was checked at startup. The SDK was 11.0.101, runtime 8.0.34. The historical release launchers and reference results were left intact.
- **Inputs.** Each main load uses 1,000,000 Int64 keys and 256-byte BLOBs selected from deterministic pools of 1,024 values. Seed 20260826 reproduces the key permutation. The .NET generator and Python preparation reproduced both historical fixture hashes byte for byte. Prefix traversal uses 1,000 groups. DBreeze uses a big-endian composite key and SQLite uses a composite primary key with WITHOUT ROWID. Range reads issue 1,000 queries returning 1,000 rows each.
- **Writes.** A bulk load, update or delete uses one commit. Batched inserts commit every 1,000 rows. The parallel case uses 20 writers with 10,000 rows each and a commit every 50. SQLite keeps their tables in one database. It allows one WAL writer at a time.
- **Durability and caching.** The [SQLite runner](../../tools/windows-sqlite/sqlite.rs) calls the verified Windows x64 SQLite 3.55.0 DLL with prepared statements, WAL, synchronous=FULL, a 1,000-page automatic checkpoint and 5-second busy timeout (60 seconds for parallel writers). Default engine caches and a warm Windows file cache were used. Cache sizes and durability implementations differ across engines.
- **Timing.** Six paired trials alternated Rust and SQLite order from 2026-12-28T21:08:28+01:00 to 2026-12-28T21:20:58+01:00. Six .NET trials followed from 2026-12-28T21:20:58+01:00 to 2026-12-28T21:26:13+01:00. Each used a fresh process with a 10,000-row warm-up in that process. The .NET driver disabled tiered compilation and collected garbage before each timed workload. A separate smoke run for each engine was excluded. There was no simultaneous benchmark load. The .NET series ran later, so machine state can contribute to differences.
- **Boundaries.** Timers include commits and any synchronous automatic checkpoint. They exclude fixture generation, connection setup, post-run verification and final close or checkpoint. SQLite prepares statements and creates its schema before timing. DBreeze creates fresh single-writer tables on the first timed write. Parallel intervals start with workers ready and include joining them. Point and four-reader workloads use different total query counts.
- **Validation.** Every reader materializes the full value. Checks include ordered scans, counts, sample values for writes and all parallel inserted rows. All 234 measured records have the expected operation count, returned count and checksum across all three engines, all six rounds and the 234 historical rows. There are 18 distinct measured process records. Throughput comparisons describe this machine and configuration. This run alone cannot attribute a change to any particular source edit.

## Reproduce

From the DBreezeRealm root on Windows x64, with both checkouts, Python 3.13, the matching toolchains, cached NuGet dependencies and the verified SQLite Windows x64 ZIP. Use a new directory under DBreezeRust/.artifacts.

```powershell
& ./DBreezeRust/tools/dotnet-env.ps1
$work = Join-Path (Resolve-Path DBreezeRust/.artifacts) ("three-way-" + [guid]::NewGuid())
$python = "$env:USERPROFILE/AppData/Local/Programs/Python/Python313/python.exe"
& ./tools/three_way/build.ps1 -SQLiteArchive path/to/sqlite-dll-win-x64-3550000.zip -Work $work -Python $python
& $python -B tools/three_way/checkout.py $work --run
if ($LASTEXITCODE) { throw 'Measurement failed' }
& $python -B tools/three_way/results.py $work "$work/combined"
```

[Checkout launcher](../../../tools/three_way/build.ps1) · [Driver preparation and trials](../../../tools/three_way/checkout.py) · [Validation and tables](../../../tools/three_way/results.py)
