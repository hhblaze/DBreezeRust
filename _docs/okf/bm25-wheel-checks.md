---
type: report
title: DBreezeRust BM25 and hybrid retrieval through CPython
description: Initial Windows x64 measurements on synthetic collections with a release wheel.
sources:
  - id: binding
    resource: "../../PythonCnnector/src/lib.rs"
  - id: ranking
    resource: "../../src/text_bm25/rank.rs"
  - id: workload
    resource: "DBreezeRealm tools/search_profile.py, local run on 2026-12-28"
  - id: relevance
    resource: "DBreezeRealm tools/search_quality.py, local known-item test on 2026-12-28"
  - id: existing
    resource: "../../benches/crud.rs"
---

# Initial BM25 experiment through CPython

These timings predate [page reuse](text-bm25.md). They describe a local test build and do not establish current performance.

A single run on Windows x64 used CPython 3.13.15, rustc 1.101.0 and an optimized local wheel. Each row used a fresh process. For each document the body contains a common word, one of 1,000 item IDs and one of 97 group IDs. The keyword filter has eight values. Inputs are generated deterministically. Each commit covers at most 1,000 records.

The lexical measurement used a transaction with 20 warm-up queries followed by 200 queries, one item term per query and a limit of five. Times include Python conversion and dispatch to the native transaction thread. The batch column reports mean microseconds per query in batches of 20. The first call came after insertion, without an OS cache flush.

| Documents | Storage | Build ms | Median commit ms | p50 µs | p95 µs | p99 µs | QPS | Batch µs |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 430 | RAM | 6.4 | 0.120 | 59.6 | 75.2 | 86.6 | 16295 | 11.9 |
| 430 | Disk | 288.9 | 78.702 | 71.2 | 92.8 | 126.7 | 13483 | 18.5 |
| 10000 | RAM | 172.8 | 0.748 | 74.7 | 85.8 | 96.3 | 13219 | 23.7 |
| 10000 | Disk | 2374.9 | 186.682 | 107.2 | 150.9 | 182.0 | 8687 | 34.3 |
| 100000 | RAM | 2977.4 | 4.190 | 136.8 | 164.8 | 193.4 | 7111 | 85.4 |
| 100000 | Disk | 26565.4 | 203.039 | 187.4 | 234.5 | 274.6 | 5182 | 107.7 |

## Maintenance and space

The common-term query uses a keyword equality filter. Delete includes one commit for ten IDs. Rebuild uses stored tokens and one commit. Peak working set covers the entire Python process including verification. The database directory was measured after close, before compaction.

| Documents | Storage | Common term ms | Delete ms | Rebuild ms | Peak MiB | Directory bytes |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 430 | RAM | 0.187 | 0.4 | 3.6 | 21.8 | — |
| 430 | Disk | 0.313 | 59.5 | 81.5 | 23.4 | 489067 |
| 10000 | RAM | 1.469 | 0.9 | 78.3 | 41.4 | — |
| 10000 | Disk | 2.623 | 58.5 | 532.1 | 57.5 | 8253829 |
| 100000 | RAM | 13.849 | 1.0 | 845.0 | 224.9 | — |
| 100000 | Disk | 25.107 | 71.9 | 11919.2 | 202.9 | 74366223 |

## Filtered HNSW

The synthetic graph held 430 vectors with 32 coordinates. Forty queries used the same seeded generator (74101). Each cell gives Recall@10 against exhaustive cosine, followed by mean microseconds per query in a batch of 40. Exact fallback was disabled to reveal missing candidates. Every returned ID passed the filter.

| Eligible fraction | Budget 10 | Budget 40 | Budget 100 |
| ---: | ---: | ---: | ---: |
| 100% | 1.000 / 265 | 1.000 / 236 | 1.000 / 238 |
| 50% | 0.460 / 301 | 1.000 / 774 | 1.000 / 767 |
| 10% | 0.100 / 230 | 0.370 / 970 | 0.9125 / 2212 |

Small candidate budgets can produce incomplete answers under a selective filter. Keep Exact available when completeness matters. A full window alone does not establish that the graph found the exact nearest neighbors.

The measurements characterize this workload only. They do not measure semantic relevance, native-only call cost, worst-case disk behavior, or concurrent throughput. The private handoff corpus uses a different token distribution and query setup. Reproduce from the Realm root with the installed wheel and `python -B tools/search_profile.py --root DBreezeRust/.artifacts`.

## Known-item retrieval

The agent selected 30 target sections by heading and wrote one query per section before measuring the candidate systems. The test used the fixed unmodified local corpus, a title weight of four, body weight of one and no parameter tuning. Single-field retrieval used the complete token sequence. Field retrieval split out matching heading tokens. The hybrid combined field retrieval with exact cosine over the supplied hashed features and equal RRF weights.

| Method | Target in first five | Recall@5 | MRR@10 | nDCG@10 |
| --- | ---: | ---: | ---: | ---: |
| BM25 | 24/30 | 0.8000 | 0.5998 | 0.6721 |
| BM25F | 28/30 | 0.9333 | 0.7606 | 0.8032 |
| BM25F + Exact + RRF | 24/30 | 0.8000 | 0.5375 | 0.6241 |

These are single-target judgments derived from headings. This design favors title matches and can miss other useful answers. The test has no independent human relevance labels. No inference about neural embeddings or general search quality follows from these numbers. The local input and judgments remain outside version control.

## Existing key/value path

The existing Rust CRUD benchmark ran against revision 7768777 and the working tree, both compiled in release mode. It uses sequential Int32 keys and values in RAM. Writes include a single commit. Each process runs one warm-up and five recorded iterations. The series alternated the baseline and candidate processes. All sums matched the expected values.

| Rows | Measurements per version | Baseline write ms | Candidate write ms | Baseline select ms | Candidate select ms |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 100000 | 15 | 21.346 | 21.683 | 21.894 | 23.459 |
| 500000 | 25 | 94.208 | 93.755 | 104.757 | 104.138 |

These are medians. The shorter run showed a 7.1% higher median select time. The longer run showed a 0.6% lower median select time. The candidate had a write outlier of 147.091 ms at 500000 rows. The runs do not establish a general performance guarantee.
