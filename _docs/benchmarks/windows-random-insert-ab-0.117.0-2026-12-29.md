# Rust random bulk insert on Windows x64, 0.117.0 and the working tree

29 December 2026 · Intel Core i7-8700 · 12 logical processors · Windows 10.0.26300 · rustc 1.101.0 · one million rows per transaction

[Isolated runs](windows-random-insert-ab-0.117.0-2026-12-29-trials.csv) · [Original suite](windows-random-insert-ab-0.117.0-2026-12-29-classic.csv) · [Source and binary fingerprints](windows-random-insert-ab-0.117.0-2026-12-29-builds.json) · [Observed CPU load](windows-random-insert-ab-0.117.0-2026-12-29-load.svg)

## Finding

The historical difference of 15% in throughput **did not persist under comparable operating conditions**. System activity varied considerably, even between alternating runs. Most of the load-sensitive time was in the insert loop. There is no evidence here for a 15% cost of BM25 on ordinary inserts.

The [27 December release report](windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0.md) recorded 1,649,760 writes/s, or 606.1 ms per million. The [28 December repeat](windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat.md) recorded 1,402,888 writes/s, or 712.8 ms. The two measurements were from different sessions. They describe a 15.0% throughput decrease and a 17.6% increase in elapsed time. The old reports did not record host CPU activity during that workload. They cannot establish exactly what slowed those particular processes.

## Alternating runs

Both builds used the same deterministic seed 20260826, one million unique Int64 keys, 256-byte BLOBs, the standard caches and one transaction including Commit. Every measurement used a new process and a fresh disk database. A pair ran release then current in odd rounds, with the reverse order in even rounds. Runs were serial. No time-based outliers were discarded.

| Series | Pairs | Release median, ms | Current median, ms | Throughput change from medians | Median paired change | Current faster |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Isolated, all starts | 24 | 927.17 | 933.43 | −0.67% | −2.38% | 10 / 24 |
| Isolated, quiet start | 20 | 667.00 | 657.07 | +1.51% | +1.45% | 13 / 20 |
| Original 13 workloads | 6 | 668.82 | 742.02 | −9.87% | −14.25% | 2 / 6 |
| Pilot, explicit target | 16 | 658.34 | 662.24 | −0.59% | −0.30% | 6 / 16 |
| Pilot, host-default builds | 12 | 627.54 | 636.90 | −1.47% | −1.60% | 5 / 12 |
| Sequential control, host-default builds | 12 | 380.76 | 370.63 | +2.74% | +1.87% | 10 / 12 |

The first percentage uses the same statistic as the historical reports, release median elapsed time divided by current median elapsed time, minus one. The second takes the median of that change computed inside each pair. The row for the original 13 workloads uses only the random insert observation in each process. The two pilots and sequential control provide independent checks of build configuration and key order. No rows from different series were pooled to calculate these changes.

For the independent quiet-start series, the launcher waited before each pair until total CPU utilization was at most 10% over 500 ms. The two processes then ran back to back. Load was allowed to change during a pair and **all 20 pairs were retained**. In the 13 pairs whose observed load differed by at most five percentage points, the median paired change was +0.66%. The full quiet-start series had the following medians.

| Build | Outside CPU | Insert, ms | Commit, ms | Total, ms | Writes/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0.117.0 rebuilt | 12.21% | 527.33 | 141.94 | 667.00 | 1,499,260 |
| Current | 11.25% | 512.43 | 144.59 | 657.07 | 1,521,909 |

The median paired change was +1.45% with the middle half of observations between −2.49% and +4.84%. The current build was faster in 13 of 20 pairs. The small differences change sign between series. These samples do not demonstrate an intrinsic advantage for either build.

![Random bulk insert throughput and CPU activity outside each measured process](windows-random-insert-ab-0.117.0-2026-12-29-load.svg)

## How load affected the timings

The isolated series started without a load gate. In 24 pairs the median throughputs were 1,078,547 and 1,071,321 writes/s. The median paired change was −2.38%, with an interquartile range of −7.93% to +2.94%. Within the 12 pairs where outside CPU activity differed by at most five percentage points, the median paired change was −1.45%. The five-point comparison is a descriptive sensitivity check.

| Isolated random workload | Runs | CPU outside worker | Insert, ms | Commit, ms | Total, ms | Process cycles, millions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.117.0, ≤10% | 4 | 9.0% | 492.0 | 140.9 | 635.2 | 1597 |
| 0.117.0, ≥20% | 19 | 42.8% | 795.1 | 154.5 | 949.1 | 2533 |
| Current, ≤10% | 3 | 6.6% | 470.9 | 142.0 | 612.9 | 1546 |
| Current, ≥20% | 21 | 42.3% | 789.9 | 158.0 | 947.9 | 2520 |

Each column is a separate median. A single current binary went from 612.9 ms to 947.9 ms between the low and high activity groups. The insert loop moved from 470.9 to 789.9 ms and Commit from 142.0 to 158.0 ms. Elapsed time and outside CPU share had Pearson correlations of 0.965 for the release source and 0.926 for current in these unrestricted trials. The correlation of **within-pair differences** was 0.91, with 0.93 for the insert loop and 0.35 for Commit. These correlations are observational. They cannot identify a competing program or distinguish cache pressure, memory contention, scheduling and storage delays.

The transfer counters showed approximately 278.06 MB of process writes in every isolated random trial. The median process commit peaks in the unrestricted series were 30.49 and 30.60 MiB. Across the two builds the database directories closed at exactly 278,056,000 bytes. More bytes written, a larger output table or materially different memory use do not explain the gap.

## Original workload context

Each process also ran the unmodified classic 13-workload sequence with the random load following the sequential load, batched inserts and parallel writes. The current executable is the exact file from the 28 December repeat. All 156 measured signatures matched the archived operation counts, return counts and checksums. Here the raw comparison still shows a **9.87%** throughput difference from the two medians. The adjacent processes did not consistently run at the same system load.

| Round | First | Release, ms | Outside CPU | Current, ms | Outside CPU |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | 0.117.0 | 783.73 | 30.6% | 2424.34 | 89.3% |
| 2 | Current | 619.13 | 8.9% | 762.27 | 24.0% |
| 3 | 0.117.0 | 629.53 | 6.5% | 846.18 | 40.6% |
| 4 | Current | 686.01 | 22.6% | 595.81 | 6.5% |
| 5 | 0.117.0 | 924.10 | 42.4% | 632.33 | 9.1% |
| 6 | Current | 651.62 | 13.4% | 721.77 | 18.6% |

The exact same current executable took 595.8 ms at 6.5% outside CPU and 2,424.3 ms at 89.3%. The slowest run is retained. The two trials per build below 10% outside CPU had median times of 624.3 ms for the release and 614.1 ms for current. This subset is small and selected after measurement. The independent pre-start check above addresses that limitation.

## Code path and practical optimization

The 163 files in the release source tree were compared with the checkout after normalizing line endings. Six existing files changed and five BM25 files were added. [Transaction::insert and insert_or_skip](../../src/transactions.rs), [Table::replace_value](../../src/liana_trie.rs), [the disk trie](../../src/disk_trie.rs) and [record streaming](../../src/liana_trie/pending.rs) keep the same ordinary insertion algorithm. The transaction now holds optional BM25 state and checks for it during commit. The benchmark stages no BM25 writes. It never schedules a BM25 task. Changes in code layout and compiler output remain possible.

The disk trie can reuse the previous branch for adjacent equal prefixes. On a new edge it can append an increasing label. Otherwise it may have to descend from the root, locate a label and insert into the middle of a sorted edge vector. In this permutation, 245 out of 999,999 adjacent input keys share their seven leading bytes. With sorted keys, 996,093 adjacent pairs do. This counts opportunities for locality, not measured cache misses.

The current binary ran three strategies in a rotating, reversed order for 12 rounds. The same source permutation was materialized before the timer in all cases. For the third option, construction of the key/reference list is included in the measured sort interval. Values were drawn from the historical 1,024-entry payload pool.

| Current strategy | Sort and preparation, ms | Insert, ms | Commit, ms | Total, ms | Writes/s | Peak private, MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct random inserts | 0.00 | 583.57 | 147.71 | 731.11 | 1,367,780 | 30.55 |
| Sort the existing key array | 16.32 | 246.10 | 146.06 | 404.80 | 2,470,341 | 26.46 |
| Build and sort key/reference pairs | 42.16 | 238.04 | 142.08 | 422.74 | 2,365,516 | 49.33 |

Sorting key/reference pairs won all 12 comparisons against direct random input. The ratio of median times was 1.73×. The median of within-round speedups was 1.69× and the smallest was 1.54×. The four rounds with outside CPU within five percentage points still showed a median 1.58× speedup. The median peak private commit increased by about 18.8 MiB. The key-only option works when a value can be obtained cheaply from its key, as in this fixture. Real applications with larger or scattered payloads should measure their own workload.

**Recommendation.** Keep ordinary Insert and durability behavior unchanged. For an already buffered bulk load with unique Int64 keys, sort by key before insertion when the caller can change physical insertion order. Retain the single commit. For repeated keys, preserve operation order among equal keys, or keep the original sequence when intermediate results or physical addresses matter. Avoid silently sorting arbitrary transaction operations. For very large streams, benchmark bounded sorted segments separately before adopting them.

For regression tracking use paired trials, counterbalanced order, logged load and phase timings. Keep all raw measurements. Repeat sessions with divergent load before attributing a difference to a code change.

## Scope of the evidence

The published crate SHA-256 matches the archived release record. The release arm was rebuilt from that package with the original manifest, lock file and the Windows MSVC release target. The original Windows ZIP was unavailable. The rebuilt library hash differs from the original packaged library hash. The current library and the current classic executable both match the December 28 measurement byte for byte. The main and pilot builds, target settings and hashes are identified in the [build manifest](windows-random-insert-ab-0.117.0-2026-12-29-builds.json).

The parent collected Windows GetSystemTimes and GetProcessTimes counters per worker. Outside CPU is the increase in busy machine time minus the worker's CPU time, divided by total machine capacity. The isolated window uses two barriers outside the timed interval. The classic window uses completion of the preceding parallel workload through the random result line, including setup and verification around the timed loop. Windows counters have finite resolution. The cycle counter is QueryProcessCycleTime. Process transfers include pipes, and private commit is a process-lifetime peak measured before post-run validation.

## Reproducing the comparison

Use Windows x64, the matching MSVC Rust toolchain, PowerShell and Python 3.13. Run serially from the DBreezeRust root. All temporary databases must be disposable. The matching public crate is [dbreeze 0.117.0](https://crates.io/crates/dbreeze/0.117.0). Use the SHA-256 in the build manifest. Extract it under a new .artifacts subdirectory, using Cargo.toml.orig as Cargo.toml to keep the original standalone workspace. Keep its Cargo.lock. The fixture directory must contain the validated 10000.bin and 1000000.bin from [the classic launcher](../../tools/windows-sqlite/run.ps1). The benchmark does not need to start SQLite.

The phase probe uses the same permutation, key encoding and input pool as the classic workload. The classic worker starts with a 10,000-row warm-up of all 13 scenarios. The isolated probe warms up the selected workload on 10,000 rows. It clones the input order outside the timer for all variants. The clock runs from transaction acquisition through disposal. Timing marks separate insertion, commit and disposal, and include explicitly measured sort preparation where enabled. Every isolated case checks the count, sample values at regular intervals and the deterministic workload checksum. In the matched pilot, slot numbering restarts for the sequential control in each round. The correctness series checks all one million values on each of four loads. The checksum by itself is calculated from the input, so it cannot replace the read-back checks.

```powershell
$work = (Resolve-Path '.artifacts/my-random-ab').Path
$fixtures = (Resolve-Path '.artifacts/my-classic-fixtures').Path
$release = "$work/dbreeze-0.117.0"
$py = 'python'
$env:TEMP = $env:TMP = $work
$env:CARGO_NET_OFFLINE = 'true'
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
. ./tools/rust-deps.ps1
$target = 'x86_64-pc-windows-msvc'
$env:CARGO_TARGET_DIR = "$work/release-target"
Push-Location $release
try { $releaseDeps = Get-DBreezeRustDependencies -BuildOptions @('--release','--target',$target) }
finally { Pop-Location }
$releaseLib = "$work/release-target/$target/release/libdbreeze.rlib"
$env:CARGO_TARGET_DIR = "$work/head-target"
$headDeps = Get-DBreezeRustDependencies -BuildOptions @('--release')
$headLib = "$work/head-target/release/libdbreeze.rlib"
$probe = 'tools/insert-check/random_ab.rs'
$suite = 'tools/windows-sqlite/bench.rs'
$flags = @('--edition=2024','-O','-D','warnings')
rustc @flags --crate-name dbreeze_random_ab --extern "dbreeze=$releaseLib" @releaseDeps $probe -o "$work/pristine.exe"
rustc @flags --crate-name dbreeze_random_ab --extern "dbreeze=$headLib" @headDeps $probe -o "$work/head.exe"
rustc @flags --crate-name dbreeze_sqlite_bench --extern "dbreeze=$releaseLib" @releaseDeps $suite -o "$work/classic-release.exe"
rustc @flags --crate-name dbreeze_sqlite_bench --extern "dbreeze=$headLib" @headDeps $suite -o "$work/classic-current.exe"
Copy-Item -LiteralPath "$fixtures/sqlite3.dll" -Destination $work
$ab = 'tools/insert-check/random_ab.py'
& $py -B $ab $work $fixtures correctness pristine head --rounds 1 --cases random sorted-refs --verify-all
& $py -B $ab $work $fixtures paired pristine head --rounds 24
& $py -B tools/insert-check/random_suite.py $work $fixtures classic-release classic-current --rounds 6
& $py -B $ab $work $fixtures order head --rounds 12 --cases random sorted sorted-refs
& $py -B $ab $work $fixtures quiet pristine head --rounds 20 --quiet-seconds 180
```

The measured current classic executable was reused verbatim from the previous repeat. Rebuilding the executable may change its file hash. The extra exploratory runs used the same release sources normalized to LF with the original release manifest. The initial probe did not yet have the sort branches. The target-specific build is labeled **release** in the primary pilot and the host-default build is labeled **native** in the matched pilot. Both pilots use **current** for the checkout. Their measurements are kept separate from the main comparison.

[Phase driver](../../tools/insert-check/random_ab.rs) · [Trial controller](../../tools/insert-check/random_ab.py) · [Classic comparison](../../tools/insert-check/random_suite.py) · [Original workload](../../tools/windows-148/core.rs)
