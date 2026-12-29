# Python 0.118.1 compared with 0.118.0

Windows x64, CPython 3.13.15, release wheels, 29 December 2026. Both wheels embed DBreezeRust 0.118.0. This run measures calls from a long-lived Python transaction. Each process runs one workload on its own. [Reproduction steps](../../PythonCnnector/tools/README.md) and [all samples summarized by case](python-0.118.1.csv).

## Batched point reads

The same ordered keys and expected rows were checked before timing. Each fresh process used one warm-up and 21 measured calls per size. The table contains 1,000 signed integer keys. Every nineteenth value is null. Other values contain the indicated number of bytes. Keys are shuffled deterministically and repeated for larger requests. The empty and single-key controls are in the CSV.

Times are p50 / p95 in microseconds per batch. Throughput divides the number of requested keys by median elapsed time. The speedup compares a loop of 0.118.1 select calls with one 0.118.1 select_many. Peak RSS is the process high-water mark in MiB, including the interpreter, database and verification data. It is cumulative across increasing sizes within a configuration. The disk runs use a warm local database.

| Storage | Bytes | Miss | Keys | 0.118.0 select | 0.118.1 select | select_many | Speedup | Keys/s | Peak MiB loop / batch |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| memory | 32 | 0% | 10 | 302.0 / 312.4 | 369.9 / 542.5 | 45.7 / 48.8 | 8.1× | 218,818 | 26.21 / 25.97 |
| memory | 32 | 0% | 100 | 2,958.9 / 3,021.8 | 3,085.0 / 3,174.1 | 143.1 / 233.2 | 21.6× | 698,812 | 26.24 / 26.03 |
| memory | 32 | 0% | 1,000 | 29,583.5 / 29,712.7 | 31,587.6 / 35,551.8 | 1,117.0 / 1,254.3 | 28.3× | 895,255 | 26.88 / 27.05 |
| memory | 32 | 0% | 10,000 | 304,596.6 / 306,672.2 | 307,751.4 / 313,651.7 | 11,957.5 / 12,401.7 | 25.7× | 836,295 | 30.94 / 32.41 |
| memory | 32 | 20% | 10 | 315.5 / 344.5 | 314.5 / 331.9 | 45.3 / 50.8 | 6.9× | 220,751 | 26.16 / 26.09 |
| memory | 32 | 20% | 100 | 3,080.1 / 3,664.2 | 3,049.8 / 3,118.5 | 144.9 / 151.0 | 21.0× | 690,131 | 26.21 / 26.14 |
| memory | 32 | 20% | 1,000 | 30,941.1 / 31,348.4 | 30,991.3 / 31,510.1 | 1,085.3 / 1,179.9 | 28.6× | 921,404 | 26.64 / 26.91 |
| memory | 32 | 20% | 10,000 | 305,981.6 / 317,123.3 | 308,431.6 / 311,991.0 | 11,340.2 / 12,346.9 | 27.2× | 881,819 | 31.46 / 32.45 |
| memory | 256 | 0% | 10 | 291.2 / 315.3 | 337.8 / 389.4 | 45.6 / 49.8 | 7.4× | 219,298 | 26.73 / 26.41 |
| memory | 256 | 0% | 100 | 3,053.0 / 3,150.5 | 3,104.0 / 3,327.5 | 145.8 / 151.7 | 21.3× | 685,871 | 26.86 / 26.62 |
| memory | 256 | 0% | 1,000 | 30,501.7 / 31,013.2 | 30,553.5 / 31,147.7 | 1,218.8 / 1,399.3 | 25.1× | 820,479 | 28.86 / 28.89 |
| memory | 256 | 0% | 10,000 | 310,054.5 / 317,023.7 | 305,643.2 / 310,773.2 | 14,330.9 / 15,683.1 | 21.3× | 697,793 | 44.91 / 45.61 |
| memory | 256 | 20% | 10 | 313.5 / 318.9 | 312.4 / 339.3 | 50.7 / 58.6 | 6.2× | 197,239 | 26.66 / 26.58 |
| memory | 256 | 20% | 100 | 3,057.7 / 3,115.7 | 3,032.0 / 3,101.7 | 147.3 / 155.2 | 20.6× | 678,887 | 26.78 / 26.7 |
| memory | 256 | 20% | 1,000 | 31,990.7 / 36,148.0 | 30,701.8 / 32,083.7 | 1,323.3 / 1,446.1 | 23.2× | 755,687 | 28.8 / 28.71 |
| memory | 256 | 20% | 10,000 | 304,680.0 / 307,090.1 | 310,117.1 / 333,815.5 | 14,004.6 / 19,799.4 | 22.1× | 714,051 | 42.75 / 42.61 |
| disk | 32 | 0% | 10 | 335.2 / 374.5 | 318.9 / 367.7 | 47.0 / 48.9 | 6.8× | 212,766 | 26.32 / 25.94 |
| disk | 32 | 0% | 100 | 3,346.4 / 4,100.6 | 3,144.8 / 3,199.9 | 152.9 / 156.7 | 20.6× | 654,022 | 26.36 / 26.05 |
| disk | 32 | 0% | 1,000 | 32,900.3 / 34,034.6 | 31,618.5 / 34,051.8 | 1,253.4 / 1,373.3 | 25.2× | 797,830 | 27.09 / 27.11 |
| disk | 32 | 0% | 10,000 | 328,800.7 / 381,092.1 | 318,243.7 / 321,766.4 | 13,749.2 / 14,626.9 | 23.1× | 727,315 | 32.02 / 32.71 |
| disk | 32 | 20% | 10 | 301.9 / 338.2 | 322.6 / 375.0 | 58.9 / 70.1 | 5.5× | 169,779 | 25.99 / 26.05 |
| disk | 32 | 20% | 100 | 3,139.3 / 3,404.1 | 3,215.9 / 3,615.4 | 244.1 / 342.8 | 13.2× | 409,668 | 26.04 / 26.1 |
| disk | 32 | 20% | 1,000 | 31,104.2 / 32,351.4 | 31,104.7 / 31,603.3 | 1,289.4 / 2,349.3 | 24.1× | 775,555 | 26.49 / 27.2 |
| disk | 32 | 20% | 10,000 | 311,087.2 / 327,675.4 | 308,857.8 / 319,583.3 | 12,848.6 / 13,407.7 | 24.0× | 778,295 | 30.42 / 32.17 |
| disk | 256 | 0% | 10 | 310.7 / 314.2 | 317.6 / 328.9 | 44.2 / 49.0 | 7.2× | 226,244 | 26.7 / 26.68 |
| disk | 256 | 0% | 100 | 3,093.1 / 3,150.6 | 3,178.0 / 3,207.9 | 161.6 / 209.4 | 19.7× | 618,812 | 26.75 / 26.75 |
| disk | 256 | 0% | 1,000 | 31,578.4 / 32,814.0 | 31,602.5 / 31,993.9 | 1,489.7 / 1,619.7 | 21.2× | 671,276 | 29.53 / 29.34 |
| disk | 256 | 0% | 10,000 | 312,770.1 / 315,439.6 | 316,989.2 / 318,374.1 | 15,670.3 / 16,397.2 | 20.2× | 638,150 | 45.67 / 46.45 |
| disk | 256 | 20% | 10 | 313.5 / 323.3 | 312.1 / 314.2 | 50.0 / 57.3 | 6.2× | 200,000 | 26.46 / 26.36 |
| disk | 256 | 20% | 100 | 3,129.7 / 3,267.0 | 3,114.3 / 3,154.5 | 148.4 / 201.1 | 21.0× | 673,854 | 26.52 / 26.43 |
| disk | 256 | 20% | 1,000 | 30,870.8 / 31,253.4 | 31,304.4 / 31,856.4 | 1,357.8 / 1,543.5 | 23.1× | 736,485 | 28.44 / 28.95 |
| disk | 256 | 20% | 10,000 | 308,453.8 / 312,692.2 | 312,625.2 / 318,804.3 | 14,274.0 / 16,520.6 | 21.9× | 700,574 | 42.33 / 42.86 |

The private dispatch counter observed one worker job for 10,000 keys and zero for the empty batch. For small values, 100 to 1,000 keys is a reasonable starting range. Larger batches hold both encoded keys and materialized results. Applications should choose the size using their own value widths and memory limits.

## Bounded scans

The table has 50,000 UTF-8 keys. Each timed page returns 16 rows except the empty interval. The prefix cases resume after the last key on the first page. Times are p50 / p95 in microseconds across 101 calls. A separate counter saw exactly nine rows cross the connector materialization loop for three pages of three and an empty interval.

| Storage | Page | 0.118.0 | 0.118.1 |
| --- | --- | ---: | ---: |
| memory | begin asc | 50.5 / 52.7 | 54.0 / 61.0 |
| memory | middle asc | 50.5 / 52.8 | 53.2 / 70.6 |
| memory | end asc | 50.6 / 57.7 | 53.1 / 60.4 |
| memory | prefix next asc | n/a | 53.8 / 62.1 |
| memory | begin desc | 50.6 / 52.1 | 52.7 / 57.5 |
| memory | middle desc | 50.4 / 50.9 | 53.3 / 59.4 |
| memory | end desc | 50.7 / 52.4 | 53.1 / 62.9 |
| memory | prefix next desc | n/a | 53.0 / 58.5 |
| memory | empty | n/a | 3.0 / 3.4 |
| disk | begin asc | 53.9 / 59.9 | 55.2 / 61.9 |
| disk | middle asc | 54.7 / 60.5 | 56.0 / 68.3 |
| disk | end asc | 54.4 / 56.2 | 56.6 / 58.5 |
| disk | prefix next asc | n/a | 57.0 / 59.0 |
| disk | begin desc | 54.4 / 63.2 | 56.6 / 65.1 |
| disk | middle desc | 54.1 / 59.4 | 56.6 / 59.9 |
| disk | end desc | 54.2 / 60.0 | 56.1 / 57.6 |
| disk | prefix next desc | n/a | 57.1 / 68.1 |
| disk | empty | n/a | 2.9 / 3.5 |

## Search cost with an unset token

Each index contains 1,024 documents with two terms and two vector coordinates. All queries request explanations. HNSW uses a rebuilt graph. A reused token remains unset for all 51 measured calls. Timings are p50 / p95 in microseconds. The last column compares medians within 0.118.1. These are sequential runs. Small differences in either direction can reflect scheduling and cache effects.

| Storage | Search | 0.118.0 | 0.118.1 plain | 0.118.1 token | Change |
| --- | --- | ---: | ---: | ---: | ---: |
| memory | BM25 | 428.4 / 790.3 | 482.5 / 878.3 | 564.9 / 942.3 | +17.1% |
| memory | Exact | 1,256.3 / 1,800.0 | 1,684.6 / 2,648.5 | 1,215.9 / 1,814.2 | -27.8% |
| memory | HNSW | 261.1 / 277.9 | 270.5 / 342.5 | 272.3 / 367.8 | +0.7% |
| memory | RRF | 2,160.0 / 2,274.8 | 2,419.0 / 3,446.7 | 2,610.2 / 3,955.2 | +7.9% |
| disk | BM25 | 386.6 / 445.3 | 416.4 / 445.5 | 378.6 / 440.5 | -9.1% |
| disk | Exact | 1,591.5 / 1,638.3 | 1,250.9 / 1,309.4 | 1,257.8 / 1,587.7 | +0.6% |
| disk | HNSW | 255.0 / 293.8 | 257.0 / 285.1 | 252.2 / 294.0 | -1.9% |
| disk | RRF | 2,270.4 / 2,974.8 | 2,174.1 / 2,257.1 | 2,191.0 / 2,247.6 | +0.8% |

## Cooperative cancellation

The [private probe](../../PythonCnnector/tools/probes/check_native.py) pauses a running search at the indicated stage. Another thread sets the flag, then releases the gate. The first three columns cover the elapsed time from the call to cancel until the Python worker catches Cancelled, including gate release and thread scheduling. The last column is the largest interval between checks, including native search entry and exit, across 21 separate uncancelled requests of the same type. This includes instrumentation overhead. All numbers are microseconds on the in-memory fixture, with 21 cancellations per stage.

| Stage | p50 | p95 | Maximum | Maximum checkpoint gap |
| --- | ---: | ---: | ---: | ---: |
| BM25 postings block | 68.7 | 79.5 | 109.4 | 44.9 |
| Exact cosine | 35.7 | 38.6 | 45.1 | 167.2 |
| HNSW traversal | 2,464.6 | 2,933.6 | 2,957.6 | 2,481.8 |
| Between hybrid channels | 62.9 | 74.2 | 75.5 | 45.1 |
| BM25 explanation | 36.3 | 43.4 | 49.6 | 76.2 |
| RRF merge | 83.6 | 134.9 | 169.8 | 118.3 |

HNSW had the longest observed delay. The current engine checks the flag around graph traversal, so a signal can wait for a traversal to finish. The measurements do not impose an upper bound on larger graphs, result sets or different hardware. No additional engine checkpoints were introduced.

## Paired check of token overhead

The first sequential series varied substantially between runs. This follow-up uses 20 warm-ups, then 500 measured calls per variant. Within 0.118.1 the order alternates between plain then token and token then plain. The same 1,024-document fixture is used in each process. All returned results were checked. Use this table to estimate the incremental cost of supplying an unset token. The earlier series is retained above to show variability.

| Storage | Search | 0.118.0 p50 / p95 µs | Plain p50 / p95 µs | Token p50 / p95 µs | Median change |
| --- | --- | ---: | ---: | ---: | ---: |
| memory | BM25 | 414.5 / 445.5 | 413.3 / 443.1 | 414.0 / 449.6 | +0.17% |
| memory | Exact | 1,605.8 / 1,655.4 | 1,204.8 / 1,250.8 | 1,210.8 / 1,252.2 | +0.49% |
| memory | HNSW | 259.3 / 296.2 | 249.7 / 282.6 | 251.4 / 285.6 | +0.68% |
| memory | RRF | 2,232.9 / 2,316.9 | 2,194.3 / 2,278.7 | 2,189.3 / 2,264.1 | -0.23% |
| disk | BM25 | 419.5 / 451.3 | 399.1 / 431.9 | 400.4 / 433.1 | +0.33% |
| disk | Exact | 1,326.3 / 1,363.9 | 1,257.4 / 1,312.3 | 1,257.1 / 1,360.7 | -0.02% |
| disk | HNSW | 262.1 / 294.8 | 495.3 / 850.8 | 492.6 / 817.1 | -0.56% |
| disk | RRF | 2,261.7 / 2,362.9 | 2,196.4 / 5,088.7 | 2,183.4 / 5,138.2 | -0.59% |

The observed differences in medians ranged from -0.59% to +0.68%. This is a measurement on one machine, with no universal overhead guarantee. [Paired data](python-0.118.1-paired.csv).

## Six alternating runs on disk

The paired run also showed a large HNSW difference between wheel versions. This follow-up compares six fresh processes per version, reversing wheel order on alternate rounds and keeping all samples. Each process runs the same queries and 500 calls per variant after 20 warm-ups. Values in the first two columns are the median of the six p50s and their min–max range, in microseconds. The final column compares the token and plain medians for the candidate. [Complete runs](python-0.118.1-repeat.csv).

| Search | 0.118.0 plain | 0.118.1 plain | Version change | 0.118.1 with token | Token change |
| --- | ---: | ---: | ---: | ---: | ---: |
| BM25 | 703.0 (613.0–875.7) | 595.7 (410.4–703.9) | -15.27% | 596.8 (411.8–723.0) | +0.18% |
| Exact | 2,246.8 (2,134.7–3,113.1) | 2,099.8 (1,227.0–2,610.4) | -6.54% | 2,147.8 (1,223.4–2,575.7) | +2.29% |
| HNSW | 361.8 (336.6–422.2) | 379.0 (273.1–625.2) | +4.75% | 376.8 (273.5–622.7) | -0.59% |
| RRF | 3,871.5 (2,256.8–4,711.3) | 3,314.6 (2,194.4–3,972.1) | -14.39% | 3,257.1 (2,197.8–4,003.4) | -1.73% |

The large single-run gap did not persist at the same magnitude. HNSW was 4.75% slower by the median of six medians, with overlapping ranges and substantial run-to-run variation. This series alone cannot separate a small version effect from host variability. The token comparison within the candidate ranged from −1.73% to +2.29% on disk across the four searches.
