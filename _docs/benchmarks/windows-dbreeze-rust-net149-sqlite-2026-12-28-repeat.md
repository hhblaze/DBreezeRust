# DBreeze Rust, DBreeze .NET and SQLite 3.55.0 on Windows x64 — repeat measurement

Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz · 12 logical processors · Windows 10.0.26300 x64 · 28 December 2026

[Timings, checksums and file sizes](windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat-measurements.csv) · [Process memory](windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat-process.csv) · [Builds and input fingerprints](windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat-builds.json)

[Changes against both earlier runs](windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat-comparison.csv)

All three engines ran again on the same host. The Rust build used the current checkout including unreleased changes. DBreeze .NET used **1.149.2026.1227**, the release net8.0 DLL from the package. SQLite used the same Windows x64 DLL as the two preceding series. All 13 workloads exercise ordinary disk key-value operations. They do not run BM25 indexing or its worker.

Across the 13 workloads, the median throughput change since the earlier run on 28 December was **+10.9% for Rust, +5.0% for .NET and +9.3% for SQLite**. Against 27 December the corresponding changes were **−3.1%, +0.2% and +2.0%**. The first comparison includes changes in both DBreeze builds. Even the unchanged SQLite binary moved appreciably between sessions.

Random bulk insertion in Rust recovered from 1,202,349 to **1,402,888 writes/s**. This still trails the release measurement of 1,649,760 writes/s by 15.0%. The six new observations took 645.1–778.0 ms. Every one exceeded the release range of 570.0–624.1 ms. The two ranges justify a focused comparison of the Rust builds on the same machine session. This comparison alone cannot establish the cause.

In this repeat Rust led seven workloads, .NET led three, and SQLite led three by median throughput. Rust reached **34.48×** SQLite throughput for random inserts with one commit. SQLite reached **2.98×** Rust and **2.87×** .NET throughput for sequential inserts with a commit every 1,000 rows. The three 20-writer medians were within 2.2% of one another.

## Throughput

| Workload | Operations | Unit | DBreeze Rust | DBreeze .NET | SQLite | Rust / .NET | Rust / SQLite | .NET / SQLite |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sequential bulk insert † | 1,000,000 | writes/s | 2,675,540 | 1,806,950 | 378,751 | 1.48× | 7.06× | 4.77× |
| Sequential insert, batches of 1,000 † | 1,000,000 | writes/s | 69,429 | 72,207 | 207,047 | 0.96× | 0.34× | 0.35× |
| Parallel insert, 20 writers, batches of 50 † | 200,000 | writes/s | 15,590 | 15,760 | 15,926 | 0.99× | 0.98× | 0.99× |
| Random bulk insert | 1,000,000 | writes/s | 1,402,888 | 1,002,021 | 40,692 | 1.40× | 34.48× | 24.62× |
| Random point reads, 100% hits | 250,000 | queries/s | 523,061 | 564,778 | 154,642 | 0.93× | 3.38× | 3.65× |
| Mixed point reads, 90% hits | 250,000 | queries/s | 552,392 | 612,741 | 171,721 | 0.90× | 3.22× | 3.57× |
| Full forward traversal | 1,000,000 | rows/s | 3,026,387 | 2,885,394 | 2,512,254 | 1.05× | 1.20× | 1.15× |
| Full backward traversal | 1,000,000 | rows/s | 3,398,113 | 2,766,603 | 2,398,197 | 1.23× | 1.42× | 1.15× |
| Bounded range reads, 1,000 rows per query | 1,000,000 | rows/s | 2,589,426 | 2,596,731 | 2,741,456 | 1.00× | 0.94× | 0.95× |
| Parallel point reads, 4 readers | 400,000 | queries/s | 1,604,843 | 1,467,813 | 212,926 | 1.09× | 7.54× | 6.89× |
| Prefix traversal | 1,000,000 | rows/s | 2,314,684 | 2,636,512 | 2,349,902 | 0.88× | 0.99× | 1.12× |
| Random update | 250,000 | writes/s | 59,659 | 43,694 | 43,757 | 1.37× | 1.36× | 1.00× |
| Random delete † | 100,000 | writes/s | 173,754 | 109,398 | 31,306 | 1.59× | 5.55× | 3.49× |

Rates divide the operation count by the median elapsed time of six trials per engine. Ratios use unrounded rates. A dagger (†) marks a longest time over 1.5 times the shortest for at least one engine. Small differences inside the observed spread deserve caution.

<details>
<summary>Elapsed time and spread</summary>

| Workload | DBreeze Rust median (min–max), ms | DBreeze .NET median (min–max), ms | SQLite median (min–max), ms |
| --- | ---: | ---: | ---: |
| Sequential bulk insert | 373.8 (363.8–393.7) | 553.4 (543.1–1,237.5) | 2,640.3 (2,146.8–2,865.7) |
| Sequential insert, batches of 1,000 | 14,403.1 (13,709.3–59,303.4) | 13,849.1 (13,761.6–62,005.6) | 4,829.8 (4,760.1–5,369.7) |
| Parallel insert, 20 writers, batches of 50 | 12,828.5 (12,650.2–56,580.5) | 12,690.2 (12,632.7–12,784.0) | 12,558.3 (10,327.6–16,018.4) |
| Random bulk insert | 712.8 (645.1–778.0) | 998.0 (983.0–1,104.0) | 24,575.0 (24,303.9–25,112.0) |
| Random point reads, 100% hits | 478.0 (456.9–497.3) | 442.7 (420.4–503.0) | 1,616.6 (1,577.5–1,672.7) |
| Mixed point reads, 90% hits | 452.6 (432.3–484.8) | 408.0 (393.0–455.4) | 1,455.8 (1,430.4–1,533.9) |
| Full forward traversal | 330.4 (313.9–340.6) | 346.6 (341.3–372.5) | 398.0 (393.2–401.2) |
| Full backward traversal | 294.3 (282.4–303.7) | 361.5 (349.8–382.0) | 417.0 (400.8–440.6) |
| Bounded range reads, 1,000 rows per query | 386.2 (379.5–390.8) | 385.1 (357.5–409.6) | 364.8 (363.9–369.9) |
| Parallel point reads, 4 readers | 249.2 (241.6–278.4) | 272.5 (261.5–279.8) | 1,878.6 (1,866.3–2,121.5) |
| Prefix traversal | 432.0 (427.4–478.7) | 379.3 (362.4–391.5) | 425.5 (418.4–432.8) |
| Random update | 4,190.5 (4,135.2–4,244.9) | 5,721.6 (5,707.4–7,227.2) | 5,713.3 (5,701.4–6,068.4) |
| Random delete | 575.5 (567.8–594.9) | 914.1 (910.9–1,665.9) | 3,194.3 (2,998.0–3,288.0) |

</details>

## Change from the previous measurements

The first three columns compare the repeat with the [28 December working-tree measurement](windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28.md). The last three compare it with the [27 December release measurement](windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0.md). Positive changes mean more operations per second. Each change uses unrounded medians. The last row gives the middle of the 13 workload-specific changes for each engine. It does not represent a combined workload.

| Workload | Rust vs 28 Dec | .NET vs 28 Dec | SQLite vs 28 Dec | Rust vs 27 Dec | .NET vs 27 Dec | SQLite vs 27 Dec |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sequential bulk insert | +10.9% | +21.5% | +2.3% | −1.7% | +2.0% | −20.1% |
| Sequential insert, batches of 1,000 | −4.0% | +0.5% | +0.4% | −3.5% | +0.4% | −8.5% |
| Parallel insert, 20 writers, batches of 50 | −0.7% | −0.1% | +21.5% | −3.1% | +0.2% | +9.0% |
| Random bulk insert | +16.7% | +10.7% | +7.5% | −15.0% | +2.0% | −1.0% |
| Random point reads, 100% hits | +15.8% | +2.6% | +11.6% | 0.0% | +3.4% | +5.1% |
| Mixed point reads, 90% hits | +11.4% | +10.0% | +8.5% | −1.4% | −1.8% | +5.0% |
| Full forward traversal | +3.6% | +5.0% | +6.4% | −5.3% | +1.7% | +6.8% |
| Full backward traversal | +7.1% | +5.0% | +7.0% | −4.2% | −0.3% | +1.7% |
| Bounded range reads, 1,000 rows per query | +3.1% | −0.8% | +10.5% | −4.8% | −3.0% | +6.5% |
| Parallel point reads, 4 readers | +22.9% | +2.9% | +18.8% | −1.0% | +2.6% | +2.0% |
| Prefix traversal | +10.9% | +3.6% | +9.3% | −1.8% | −2.1% | +3.0% |
| Random update | +6.6% | +8.6% | +17.7% | −3.9% | −0.9% | 0.0% |
| Random delete | +16.3% | +7.8% | +9.4% | +1.4% | −0.2% | −1.3% |
| Median change across 13 workloads | +10.9% | +5.0% | +9.3% | −3.1% | +0.2% | +2.0% |

### Spread across six trials

Number of workloads in which the longest observation exceeded 1.5 times the shortest for that engine. All valid measurements were retained.

| Engine | 27 Dec release | 28 Dec earlier | 28 Dec repeat |
| --- | ---: | ---: | ---: |
| DBreeze Rust | 0 | 1 | 2 |
| DBreeze .NET | 0 | 4 | 3 |
| SQLite | 2 | 5 | 1 |

Batched insert time in Rust was 13.71, 59.30, 27.57, 14.23, 13.74 and 14.57 seconds in execution order. In .NET five trials took 13.76–13.93 seconds and one took 62.01 seconds. The earlier series had a 60.95-second .NET observation. Rust also recorded a 56.58-second 20-writer trial against a 12.83-second median. The logs do not identify a cause for these pauses.

The previous SQLite delete outlier did not recur. Its range narrowed from 3.15–26.51 to 3.00–3.29 seconds. Both the repeat and the 27 December series used the same .NET and SQLite binaries. Variations in operating conditions remain possible. No conclusions about BM25 throughput can be drawn from the ordinary key-value suite.

### Which comparisons use the same binaries?

- **Rust** used the packaged Windows 0.117.0 library on 27 December. The previous working tree and the repeat both report version 0.117.0 but have different library hashes. The measured Rust workload sources match across all three runs.
- **.NET** used the identical release DLL on 27 December and in this repeat. The earlier 28 December run used an unsigned working-tree build with the same assembly version. Suite.cs and Parallel.cs have identical hashes across all three series.
- **SQLite** used the identical 3.55.0 DLL in all three series. This provides a useful check on variation in the host and the runs. It cannot isolate the cause of changes in the DBreeze columns.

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
| DBreeze Rust | 333.2 | 163.8 |
| DBreeze .NET | 342.8 | 68.1 |
| SQLite | 32.1 | 27.6 |

Median sizes matched both earlier reports to 0.1 MiB for all workloads. Only the .NET parallel insert differed at byte precision, by +7 bytes versus 27 December and −53 bytes versus the earlier 28 December run. All three engines stayed within 1 MiB of their two previous medians for both memory counters.

### Memory across runs

Median of six process peaks in MiB. Columns are in chronological order within each metric.

| Engine | WS 27 Dec | WS 28 Dec earlier | WS repeat | Private 27 Dec | Private 28 Dec earlier | Private repeat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DBreeze Rust | 332.3 | 332.9 | 333.2 | 163.7 | 163.7 | 163.8 |
| DBreeze .NET | 343.0 | 342.8 | 342.8 | 67.9 | 67.8 | 68.1 |
| SQLite | 32.1 | 32.1 | 32.1 | 27.8 | 28.0 | 27.6 |

## Method

- **Builds.** The current Cargo library (0.117.0, Release) was linked into the [Rust and SQLite runner](../../tools/windows-sqlite/bench.rs). The released net8.0 library (1.149.2026.1227) was loaded by a driver using the existing .NET benchmark workload bodies. Its SHA-256 was checked at startup. The SDK was 11.0.101, runtime 8.0.34. The driver and runtime match the 27 December .NET run.
- **Inputs.** Each main load uses 1,000,000 Int64 keys and 256-byte BLOBs selected from deterministic pools of 1,024 values. Seed 20260826 reproduces the key permutation. The .NET generator and Python preparation reproduced both historical fixture hashes byte for byte. Prefix traversal uses 1,000 groups. DBreeze uses a big-endian composite key and SQLite uses a composite primary key with WITHOUT ROWID. Range reads issue 1,000 queries returning 1,000 rows each.
- **Writes.** A bulk load, update or delete uses one commit. Batched inserts commit every 1,000 rows. The parallel case uses 20 writers with 10,000 rows each and a commit every 50. SQLite keeps their tables in one database. It allows one WAL writer at a time.
- **Durability and caching.** The [SQLite runner](../../tools/windows-sqlite/sqlite.rs) calls the verified Windows x64 SQLite 3.55.0 DLL with prepared statements, WAL, synchronous=FULL, a 1,000-page automatic checkpoint and 5-second busy timeout (60 seconds for parallel writers). Default engine caches and a warm Windows file cache were used. Cache sizes and durability implementations differ across engines.
- **Timing.** Six paired trials alternated Rust and SQLite order from 2026-12-28T23:13:06+01:00 to 2026-12-28T23:26:01+01:00. Six .NET trials followed from 2026-12-28T23:26:01+01:00 to 2026-12-28T23:31:10+01:00. Each used a fresh process with a 10,000-row warm-up in that process. The .NET driver disabled tiered compilation and collected garbage before each timed workload. A separate smoke run for each engine was excluded. There was no simultaneous benchmark load. The .NET series ran later, so machine state can contribute to differences.
- **Boundaries.** Timers include commits and any synchronous automatic checkpoint. They exclude fixture generation, connection setup, post-run verification and final close or checkpoint. SQLite prepares statements and creates its schema before timing. DBreeze creates fresh single-writer tables on the first timed write. Parallel intervals start with workers ready and include joining them. Point and four-reader workloads use different total query counts.
- **Validation.** Every reader materializes the full value. Checks include ordered scans, counts, sample values for writes and all parallel inserted rows. All 234 measured records have the expected operation count, returned count and checksum across all three engines, all six rounds and both earlier series of 234 rows each. There are 18 distinct measured process records. Throughput comparisons describe this machine and configuration. This run alone cannot attribute a change to any particular source edit.

## Reproduce

From the DBreezeRealm root on Windows x64, with both checkouts, Python 3.13, the matching toolchains, cached NuGet dependencies and the verified SQLite Windows x64 ZIP and the DBreeze 1.149.2026.1227 NuGet package. Use a new directory under DBreezeRust/.artifacts.

```powershell
& ./DBreezeRust/tools/dotnet-env.ps1
$work = Join-Path (Resolve-Path DBreezeRust/.artifacts) ("three-way-" + [guid]::NewGuid())
$python = "$env:USERPROFILE/AppData/Local/Programs/Python/Python313/python.exe"
& ./tools/three_way/build.ps1 -SQLiteArchive path/to/sqlite-dll-win-x64-3550000.zip -Work $work -Python $python -NetReleasePackage "DBreeze/Deployment/Nuget/DBreeze.1.149.2026.1227.nupkg"
& $python -B tools/three_way/checkout.py $work --run
if ($LASTEXITCODE) { throw 'Measurement failed' }
& $python -B tools/three_way/results.py $work "$work/combined"
if ($LASTEXITCODE) { throw 'Consolidation failed' }
$dir = "DBreezeRust/_docs/benchmarks"
& $python -B tools/three_way/compare.py "$work/combined" "$dir/windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28" "$dir/windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0" --out "$work/changes.csv"
```

[History comparison](../../../tools/three_way/compare.py) · [Benchmark launcher](../../../tools/three_way/build.ps1) · [Driver preparation and trials](../../../tools/three_way/checkout.py) · [Validation and tables](../../../tools/three_way/results.py)
