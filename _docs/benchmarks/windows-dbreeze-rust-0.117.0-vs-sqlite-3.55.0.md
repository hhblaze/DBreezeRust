# DBreeze Rust 0.117.0, DBreeze .NET 1.149, and SQLite 3.55.0 on Windows x64

Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz · 12 logical processors · Windows 10.0.26300 x64 · NTFS

[Raw timings and checksums](windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0-measurements.csv) · [Process memory](windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0-process.csv) · [Builds and input fingerprints](windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0-builds.json)

DBreeze .NET 1.149.2026.1227 ran in a separate six-trial series on the same machine and with the same inputs. The Rust and SQLite columns show the original paired measurements.

Rust led DBreeze .NET by more than 5% in seven workloads. DBreeze .NET led by more than 5% in two, mixed point reads and prefix traversal. The other four were within 5%.

DBreeze Rust reached **40.12×** SQLite throughput on random bulk inserts with one commit for the full load. SQLite reached **3.14×** Rust throughput on sequential inserts with a commit every 1,000 rows. Both results reflect the cache and durability settings described below.

## Throughput

| Workload | Operations | Unit | DBreeze Rust | DBreeze .NET | SQLite | Rust / .NET | Rust / SQLite | .NET / SQLite |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sequential bulk insert † | 1,000,000 | writes/s | 2,720,571 | 1,771,043 | 474,142 | 1.54× | 5.74× | 3.74× |
| Sequential insert, batches of 1,000 † | 1,000,000 | writes/s | 71,979 | 71,932 | 226,236 | 1.00× | 0.32× | 0.32× |
| Parallel insert, 20 writers, batches of 50 | 200,000 | writes/s | 16,089 | 15,730 | 14,605 | 1.02× | 1.10× | 1.08× |
| Random bulk insert | 1,000,000 | writes/s | 1,649,760 | 982,051 | 41,117 | 1.68× | 40.12× | 23.88× |
| Random point reads, 100% hits | 250,000 | queries/s | 522,830 | 546,342 | 147,104 | 0.96× | 3.55× | 3.71× |
| Mixed point reads, 90% hits | 250,000 | queries/s | 560,424 | 624,216 | 163,621 | 0.90× | 3.43× | 3.82× |
| Full forward traversal | 1,000,000 | rows/s | 3,194,310 | 2,837,848 | 2,352,201 | 1.13× | 1.36× | 1.21× |
| Full backward traversal | 1,000,000 | rows/s | 3,548,713 | 2,773,596 | 2,358,304 | 1.28× | 1.50× | 1.18× |
| Bounded range reads, 1,000 rows per query | 1,000,000 | rows/s | 2,721,086 | 2,675,943 | 2,574,605 | 1.02× | 1.06× | 1.04× |
| Parallel point reads, 4 readers | 400,000 | queries/s | 1,620,960 | 1,430,775 | 208,753 | 1.13× | 7.76× | 6.85× |
| Prefix traversal | 1,000,000 | rows/s | 2,356,230 | 2,693,627 | 2,282,012 | 0.87× | 1.03× | 1.18× |
| Random update | 250,000 | writes/s | 62,059 | 44,099 | 43,753 | 1.41× | 1.42× | 1.01× |
| Random delete | 100,000 | writes/s | 171,429 | 109,580 | 31,725 | 1.56× | 5.40× | 3.45× |

Throughput uses the median elapsed time of six measured trials per engine. Each ratio divides the throughput of the first engine by the throughput of the second. The † marker means the longest trial took more than 1.5 times as long as the shortest for at least one engine.

<details>
<summary>Elapsed time and spread</summary>

| Workload | DBreeze Rust median (min–max), ms | DBreeze .NET median (min–max), ms | SQLite median (min–max), ms |
| --- | ---: | ---: | ---: |
| Sequential bulk insert | 367.6 (356.6–377.9) | 564.6 (543.9–597.8) | 2,109.1 (2,072.3–3,285.3) |
| Sequential insert, batches of 1,000 | 13,892.9 (13,755.1–14,003.9) | 13,901.9 (13,815.1–13,951.4) | 4,420.2 (4,398.9–16,202.0) |
| Parallel insert, 20 writers, batches of 50 | 12,430.8 (12,309.1–12,477.3) | 12,714.5 (12,611.6–12,806.1) | 13,694.0 (10,626.3–15,362.6) |
| Random bulk insert | 606.1 (570.0–624.1) | 1,018.3 (978.7–1,215.1) | 24,320.8 (24,018.0–25,557.8) |
| Random point reads, 100% hits | 478.2 (464.7–504.8) | 457.6 (429.0–555.4) | 1,699.5 (1,603.5–1,801.4) |
| Mixed point reads, 90% hits | 446.1 (429.2–468.3) | 400.5 (381.5–467.3) | 1,527.9 (1,462.2–1,653.3) |
| Full forward traversal | 313.1 (299.4–326.8) | 352.4 (347.1–360.1) | 425.1 (409.9–435.7) |
| Full backward traversal | 281.8 (275.5–295.2) | 360.5 (347.0–370.2) | 424.0 (405.1–426.6) |
| Bounded range reads, 1,000 rows per query | 367.5 (363.5–405.7) | 373.7 (367.8–385.1) | 388.4 (373.1–400.6) |
| Parallel point reads, 4 readers | 246.8 (242.9–251.5) | 279.6 (258.7–322.7) | 1,916.1 (1,893.2–2,081.0) |
| Prefix traversal | 424.4 (417.7–432.0) | 371.2 (358.1–392.7) | 438.2 (428.8–451.2) |
| Random update | 4,028.4 (3,953.5–4,086.0) | 5,669.1 (5,494.8–5,753.2) | 5,713.9 (5,630.9–7,052.0) |
| Random delete | 583.3 (566.2–682.3) | 912.6 (899.7–940.4) | 3,152.1 (2,927.4–4,191.2) |

</details>

## Disk space and memory

File sizes are the median sum of logical file lengths in the database directory after all handles close. The update and delete workloads start from separate copies of the sequential database.

| Workload | DBreeze Rust, MiB | DBreeze .NET, MiB | SQLite, MiB |
| --- | ---: | ---: | ---: |
| Sequential bulk insert | 265.2 | 265.2 | 261.1 |
| Sequential insert, batches of 1,000 | 265.5 | 265.5 | 261.1 |
| Parallel insert, 20 writers, batches of 50 | 54.1 | 54.1 | 52.3 |
| Random bulk insert | 265.2 | 265.2 | 296.5 |
| Prefix traversal | 269.2 | 269.2 | 280.3 |
| Random update | 332.2 | 332.2 | 261.1 |
| Random delete | 271.9 | 271.9 | 261.1 |

Windows process peaks cover warm-up, the full workload suite, and verification together. The working set includes resident mapped pages. Peak private commit is the process commit counter. Each table entry is the median of six process peaks.

| Engine | Peak working set, MiB | Peak private commit, MiB |
| --- | ---: | ---: |
| DBreeze Rust | 332.3 | 163.7 |
| DBreeze .NET | 343.0 | 67.9 |
| SQLite | 32.1 | 27.8 |

## Method

- **Scope.** The 13 workloads follow the [DBreeze .NET vs. SQLite v1 report](https://github.com/hhblaze/DBreeze/blob/master/Documentation/Audit/DBreeze_vs_SQLite_v1.html) and the [original .NET benchmark suite](https://github.com/hhblaze/DBreeze/blob/master/DBreeze.Net8.Benchmarks/SqliteComparisonSuite.cs).
- **Inputs.** The main database uses 1,000,000 Int64 keys and 256-byte BLOB values drawn from deterministic 1,024-value pools. Seed 20260826 reproduces the original key permutation byte for byte. The prefix workload uses 1,000 groups. The bounded-range test runs 1,000 queries returning 1,000 rows each. DBreeze uses a big-endian composite key and SQLite uses a composite primary key in a *WITHOUT ROWID* table.
- **Transactions.** The bulk inserts, update, and delete use one commit per run. Sequential batches commit every 1,000 writes. The parallel case uses 20 writers with 10,000 rows per writer and 50 rows per commit.
- **SQLite settings.** The benchmark calls the official SQLite 3.55.0 Windows x64 DLL directly from Rust and uses prepared statements. SQLite uses WAL, synchronous=FULL, a 1,000-page automatic checkpoint, and a 5-second busy timeout. Both engines use their default page-cache settings. SQLite retains its default cache target of about 2,000 KiB per connection. Parallel writes use a 60-second timeout. Each parallel writer uses a dedicated table inside the same database file. SQLite allows one WAL writer at a time. [SQLite download](https://sqlite.org/download.html) · [SQLite WAL concurrency](https://sqlite.org/wal.html#concurrency)
- **Timing.** The benchmark uses a warm Windows file cache. Each engine runs a 10,000-row warm-up in the same process before every measurement. The Rust and SQLite series contains six paired trials with alternating order. DBreeze .NET uses six subsequent trials, with tiered compilation disabled and a garbage collection before each workload outside the timed interval. Timers include database operations, write commits, and automatic checkpoints triggered by SQLite during those commits. They exclude fixture generation, connection opening, post-run verification, and the final database close or checkpoint. SQLite creates the schema and prepares statements before timing. Both DBreeze engines create the table on the first timed write in the fresh single-writer insert cases. For the parallel cases, the timed interval starts once the workers are ready and ends after the joins.
- **Read and write checks.** All three engines materialize the full BLOB values and calculate the same read checksums. The runner compares operation counts, returned rows, and checksums across engines and all repetitions. Writes also check table counts and sample values, and the parallel insert checks every written row. Read checks cover key order for full, bounded, and prefix scans.
- **Limits.** The main point-read case issues 250,000 queries, and the parallel case issues 400,000 across four readers. Their aggregate throughputs describe these workloads and use different total query counts.

The original Rust and SQLite series ran from 2026-12-27T12:54:46+01:00 to 2026-12-27T13:05:44+01:00 and recorded **156** timings and **12** process memory records. DBreeze Rust used the packaged Windows x64 release compiled with rustc 1.101.0 (4fe83d837 2026-12-22).

The DBreeze .NET series ran from 2026-12-27T13:18:38+01:00 to 2026-12-27T13:22:51+01:00 and recorded **78** additional timings and **6** process memory records. It used the release net8.0 assembly 1.149.2026.1227 on .NET 8.0.34. The driver hashed the loaded assembly and reproduced both input fixtures byte for byte before running the measurements.

## Reproduce

Run the benchmark from the repository root on Windows x64 with Python 3 and the matching Rust toolchain. Supply the verified SQLite Windows x64 archive and the extracted DBreeze Rust 0.117.0 Windows release. The launcher writes scratch databases, logs, and raw results under the project's .artifacts directory.

```powershell
./tools/windows-sqlite/run.ps1 -SQLiteArchive path/to/sqlite-dll-win-x64-3550000.zip -ReleaseDirectory path/to/dbreeze-windows
```

[Benchmark launcher](../../tools/windows-sqlite/run.ps1) · [Workload harness](../../tools/windows-sqlite/bench.rs) · [Crate release](https://crates.io/crates/dbreeze/0.117.0)

To rerun the DBreeze .NET series, use the same project layout, the pinned .NET 8 reference package, and the .NET SDK. The driver validates the new series against the saved Rust and SQLite rows.

```powershell
./tools/windows-sqlite/run-dotnet.ps1
```

[DBreeze .NET benchmark launcher](../../tools/windows-sqlite/run-dotnet.ps1) · [Release reference](../okf/porting-handoff-1.149.md)
