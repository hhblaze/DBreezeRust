# DBreeze .NET 1.149 vs. DBreeze Rust 0.117.0

Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz · 12 logical processors · Windows x64 10.0.26100 · .NET 8.0.34

[Historical HTML (Russian)](windows-dbreeze-rust-1.149.html) · [All measurements](windows-dbreeze-rust-1.149.csv) · [Peak memory](windows-dbreeze-rust-1.149-process.csv) · [HNSW results](windows-dbreeze-rust-1.149-top10.csv) · [Builds and input data](windows-dbreeze-rust-1.149-builds.json)

Across the 66 shared workloads, Rust was more than 5% ahead in 50 and .NET was more than 5% ahead in 4. The Rust-to-.NET ratio was between 0.95 and 1.05 in 12 workloads. The † marker identifies the 13 workloads in which the longest of six trials took more than 1.5 times as long as the shortest for at least one engine.

## Main operations

| Operation | Operations | Unit | .NET 1.149 | Rust 0.117.0 | Rust / .NET |
| :--- | ---: | ---: | ---: | ---: | ---: |
| 1M rows · Insert · sequential † | 1,000,000 | writes/s | 1,700,558 | 2,665,536 | 1.57× |
| 1M rows · Insert · random | 1,000,000 | writes/s | 791,999 | 1,539,754 | 1.94× |
| 1M rows · Select · hits | 250,000 | queries/s | 508,901 | 506,424 | 1.00× |
| 1M rows · Select · 4 readers | 400,000 | queries/s | 1,287,684 | 1,490,033 | 1.16× |
| 1M rows · Insert · 20 writers † | 200,000 | writes/s | 16,133 | 15,885 | 0.98× |
| 1M rows · SelectForward † | 1,000,000 | rows/s | 2,440,933 | 3,160,953 | 1.29× |
| 1M rows · Range · 1,000 rows | 1,000,000 | rows/s | 2,458,578 | 2,567,637 | 1.04× |
| 1M rows · Update · random | 250,000 | writes/s | 37,174 | 59,871 | 1.61× |
| 1M rows · Remove · random † | 100,000 | writes/s | 88,648 | 154,743 | 1.75× |
| disk · Nested · Select | 25,000 | queries/s | 1,674,038 | 3,178,741 | 1.90× |
| disk · TextInsert · indexing | 10,000 | docs/s | 20,892 | 64,729 | 3.10× |
| disk · Exact tag search | 200 | queries/s | 11,985 | 14,995 | 1.25× |
| disk · VectorsInsert · graph construction | 10,000 | vectors/s | 4,204 | 4,437 | 1.06× |
| disk · Search · Top 10 | 200 | queries/s | 2,431 | 2,768 | 1.14× |

<details><summary>On disk · 1 million rows</summary>

The data uses Int64 keys and 256-byte values. Point reads and edits use the database populated by sequential insertion.

| Operation | Operations | Unit | .NET 1.149 | Rust 0.117.0 | Rust / .NET |
| :--- | ---: | ---: | ---: | ---: | ---: |
| Insert · sequential † | 1,000,000 | writes/s | 1,700,558 | 2,665,536 | 1.57× |
| Insert · batched † | 1,000,000 | writes/s | 71,903 | 72,926 | 1.01× |
| Insert · random | 1,000,000 | writes/s | 791,999 | 1,539,754 | 1.94× |
| Update · random | 250,000 | writes/s | 37,174 | 59,871 | 1.61× |
| Remove · random † | 100,000 | writes/s | 88,648 | 154,743 | 1.75× |
| Select · hits | 250,000 | queries/s | 508,901 | 506,424 | 1.00× |
| Select · 90% hits | 250,000 | queries/s | 523,983 | 535,367 | 1.02× |
| Range · 1,000 rows | 1,000,000 | rows/s | 2,458,578 | 2,567,637 | 1.04× |
| Prefix · composite key † | 1,000,000 | rows/s | 2,080,131 | 2,296,101 | 1.10× |
| SelectForward † | 1,000,000 | rows/s | 2,440,933 | 3,160,953 | 1.29× |
| SelectBackward | 1,000,000 | rows/s | 2,504,003 | 3,558,677 | 1.42× |
| Select · 4 readers | 400,000 | queries/s | 1,287,684 | 1,490,033 | 1.16× |
| Insert · 20 writers † | 200,000 | writes/s | 16,133 | 15,885 | 0.98× |

</details>

<details><summary>On disk · Write strategies</summary>

The write strategies use RandomKeySorter, disabled overwrites, and sorted keys. Timings include flushing the queue and committing.

| Operation | Operations | Unit | .NET 1.149 | Rust 0.117.0 | Rust / .NET |
| :--- | ---: | ---: | ---: | ---: | ---: |
| Batched · NoOverwrite † | 1,000,000 | writes/s | 62,919 | 64,053 | 1.02× |
| Insert · RKS | 1,000,000 | writes/s | 410,042 | 692,908 | 1.69× |
| Update · RKS | 250,000 | writes/s | 53,647 | 73,868 | 1.38× |
| Update · RKS + NoOverwrite † | 250,000 | writes/s | 180,777 | 222,729 | 1.23× |
| Remove · sorted † | 100,000 | writes/s | 177,466 | 210,789 | 1.19× |

</details>

<details><summary>On disk · API</summary>

The workloads cover rows, nested tables, WABI, and HNSW. Point reads use a table with 100,000 randomly inserted keys.

| Operation | Operations | Unit | .NET 1.149 | Rust 0.117.0 | Rust / .NET |
| :--- | ---: | ---: | ---: | ---: | ---: |
| Insert · sequential | 100,000 | writes/s | 1,080,584 | 1,384,509 | 1.28× |
| Insert · random | 100,000 | writes/s | 813,048 | 1,173,904 | 1.44× |
| Update · random | 25,000 | writes/s | 79,667 | 100,349 | 1.26× |
| RemoveKey · random | 10,000 | writes/s | 333,126 | 443,487 | 1.33× |
| Select · hits | 100,000 | queries/s | 1,823,181 | 2,159,636 | 1.18× |
| Select · 90% hits | 100,000 | queries/s | 2,109,104 | 2,350,895 | 1.11× |
| Range · 32 rows | 3,125 | queries/s | 31,026 | 51,113 | 1.65× |
| Range · 1,000 rows | 100 | queries/s | 1,704 | 2,710 | 1.59× |
| Prefix · 256 rows | 390 | queries/s | 6,346 | 9,003 | 1.42× |
| SelectForward | 100,000 | rows/s | 1,815,226 | 2,758,529 | 1.52× |
| SelectBackward | 100,000 | rows/s | 1,770,501 | 2,850,834 | 1.61× |
| Select · 4 threads | 100,000 | queries/s | 3,482,331 | 4,767,046 | 1.37× |
| Insert · 4 threads | 100,000 | writes/s | 681,392 | 668,476 | 0.98× |
| Nested · Insert | 25,000 | writes/s | 550,198 | 558,481 | 1.02× |
| Nested · Select | 25,000 | queries/s | 1,674,038 | 3,178,741 | 1.90× |
| Nested · SelectForward | 25,000 | rows/s | 2,308,808 | 5,848,158 | 2.53× |
| TextInsert · indexing | 10,000 | docs/s | 20,892 | 64,729 | 3.10× |
| Exact tag search | 200 | queries/s | 11,985 | 14,995 | 1.25× |
| Substring search | 200 | queries/s | 11,681 | 16,272 | 1.39× |
| VectorsInsert · graph construction | 10,000 | vectors/s | 4,204 | 4,437 | 1.06× |
| Search · Top 10 | 200 | queries/s | 2,431 | 2,768 | 1.14× |

</details>

<details><summary>In memory · API</summary>

The operations, keys, and values match the disk series. WABI and HNSW use separate datasets.

| Operation | Operations | Unit | .NET 1.149 | Rust 0.117.0 | Rust / .NET |
| :--- | ---: | ---: | ---: | ---: | ---: |
| Insert · sequential | 100,000 | writes/s | 2,518,625 | 3,549,542 | 1.41× |
| Insert · random | 100,000 | writes/s | 1,570,660 | 1,631,247 | 1.04× |
| Update · random † | 25,000 | writes/s | 328,059 | 1,902,522 | 5.80× |
| RemoveKey · random | 10,000 | writes/s | 1,249,407 | 1,602,102 | 1.28× |
| Select · hits | 100,000 | queries/s | 2,706,085 | 2,439,988 | 0.90× |
| Select · 90% hits | 100,000 | queries/s | 3,245,299 | 2,587,891 | 0.80× |
| Range · 32 rows | 3,125 | queries/s | 50,604 | 102,786 | 2.03× |
| Range · 1,000 rows | 100 | queries/s | 2,749 | 3,459 | 1.26× |
| Prefix · 256 rows | 390 | queries/s | 9,825 | 11,527 | 1.17× |
| SelectForward | 100,000 | rows/s | 2,936,948 | 3,669,833 | 1.25× |
| SelectBackward | 100,000 | rows/s | 2,866,352 | 3,645,112 | 1.27× |
| Select · 4 threads | 100,000 | queries/s | 2,624,982 | 3,953,350 | 1.51× |
| Insert · 4 threads | 100,000 | writes/s | 3,399,742 | 7,107,169 | 2.09× |
| Nested · Insert | 25,000 | writes/s | 2,544,788 | 2,405,500 | 0.95× |
| Nested · Select | 25,000 | queries/s | 2,748,159 | 4,780,069 | 1.74× |
| Nested · SelectForward | 25,000 | rows/s | 4,260,904 | 7,869,183 | 1.85× |
| TextInsert · indexing | 10,000 | docs/s | 31,930 | 110,340 | 3.46× |
| Exact tag search | 200 | queries/s | 21,183 | 21,218 | 1.00× |
| Substring search | 200 | queries/s | 22,938 | 23,221 | 1.01× |
| VectorsInsert · graph construction | 10,000 | vectors/s | 4,855 | 4,891 | 1.01× |
| Search · Top 10 | 200 | queries/s | 2,820 | 3,957 | 1.40× |

</details>

<details><summary>Insertion order and parallel reads</summary>

The database is opened before reading. Both the single-threaded and four-thread runs issue the same 100,000 queries in total.

| Operation | Operations | Unit | .NET 1.149 | Rust 0.117.0 | Rust / .NET |
| :--- | ---: | ---: | ---: | ---: | ---: |
| After sequential insertion † | 100,000 | rows/s | 1,648,610 | 2,417,623 | 1.47× |
| After random insertion † | 100,000 | rows/s | 994,225 | 1,101,116 | 1.11× |
| Select · 100K keys · 1 thread † | 100,000 | queries/s | 906,463 | 833,995 | 0.92× |
| Select · 100K keys · 4 threads | 100,000 | queries/s | 1,946,249 | 2,231,341 | 1.15× |
| Select · 1M keys · 1 thread | 100,000 | queries/s | 313,561 | 337,266 | 1.08× |
| Select · 1M keys · 4 threads | 100,000 | queries/s | 697,137 | 846,311 | 1.21× |

</details>

## Search quality

Recall@10 was 64.95% (1,299 out of 2,000) against exact cosine search. All 24 search trials returned the same 2,000 IDs in the same order. The WABI test repeated queries within one transaction and revisited the index block.

## Memory

The peaks cover each process from start to exit. The working set includes mapped pages. Private memory is measured by peak Windows commit. In the insertion-order series, the Rust process also tests 32 MiB and 320 MiB cache limits.

| Group | Engine | Peak working set (MiB) | Peak private commit (MiB) |
| :--- | ---: | ---: | ---: |
| Main operations and write strategies · 1 million rows | .NET 1.149 | 377.26 | 133.12 |
| Main operations and write strategies · 1 million rows | Rust 0.117.0 | 333.18 | 185.82 |
| API · disk · rows and nested tables | .NET 1.149 | 118.00 | 46.89 |
| API · disk · rows and nested tables | Rust 0.117.0 | 110.74 | 57.63 |
| API · memory · rows and nested tables | .NET 1.149 | 251.12 | 231.72 |
| API · memory · rows and nested tables | Rust 0.117.0 | 120.24 | 117.97 |
| API · disk · WABI and HNSW | .NET 1.149 | 73.74 | 45.47 |
| API · disk · WABI and HNSW | Rust 0.117.0 | 29.57 | 21.65 |
| API · memory · WABI and HNSW | .NET 1.149 | 71.27 | 46.00 |
| API · memory · WABI and HNSW | Rust 0.117.0 | 30.27 | 25.43 |
| Insertion order and parallel reads | .NET 1.149 | 283.30 | 46.24 |
| Insertion order and parallel reads | Rust 0.117.0 | 458.78 | 263.34 |

## Database sizes

These figures are medians of the total logical size of the files in the database directory after each operation, including the journal and other auxiliary files. Update and Remove ran on separate copies of the original database.

| Operation | .NET directory (bytes) | Rust directory (bytes) |
| :--- | ---: | ---: |
| Insert · sequential | 278,056,000 | 278,056,000 |
| Insert · batched | 278,389,987 | 278,389,987 |
| Insert · random | 278,056,560 | 278,056,000 |
| Update · random | 348,333,135 | 348,306,000 |
| Remove · random | 285,122,419 | 285,150,716 |
| Insert · 20 writers | 56,693,493 | 56,696,526 |
| Batched · NoOverwrite | 279,960,259 | 279,960,259 |
| Insert · RKS | 291,263,523 | 278,056,000 |
| Update · RKS | 355,372,419 | 348,306,000 |
| Update · RKS + NoOverwrite | 366,971,900 | 352,860,999 |
| Remove · sorted | 285,122,419 | 285,150,716 |

## Rust page cache

| Limit (MiB) | Pass | queries/s | Pages (MiB) |
| :--- | ---: | ---: | ---: |
| 32 | 1 | 905,343 | 6.73 |
| 32 | 2 | 1,472,678 | 6.73 |
| 320 | 1 | 549,462 | 217.38 |
| 320 | 2 | 2,621,864 | 217.38 |

## Method and builds

Each engine ran six measured trials after warm-up. The runs alternated between .NET first and Rust first. Throughput is the number of operations divided by the median elapsed time. The read tests checked values and checksums. Write timings include commit. The Windows file cache was left warm, and tiered compilation was disabled for .NET. In the main series, one reader issues 250,000 queries and four readers issue 400,000 in total. Use the fixed-volume read series to assess scaling. A Rust-to-.NET ratio above 1 indicates higher Rust throughput.

| Engine | Build | SHA-256 |
| :--- | ---: | ---: |
| DBreeze.Net8 | 1.149.2026.1226 · net8.0 · release candidate | A1465834C29FFB76527C9C88F33F9576BB7E3EC74320AA11F7E51F57307A26D4 |
| DBreezeRust | rustc 1.101.0 (4fe83d837 2026-12-22) · 7a00048503e2 | 9E83C5F5E1F500380331B7FEB018EAE46337A23454F4E0C8741BA70F9014CE45 |

Measurements ran from 2026-12-26T20:50:10+01:00 to 2026-12-26T21:07:59+01:00. The run recorded 816 measurements and 72 pairs of process counters.
