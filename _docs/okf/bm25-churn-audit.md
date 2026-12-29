---
type: report
title: DBreezeRust BM25 mutation and reader retention audit
description: Repeated writes to a fixed live set, reclamation, reader interference and HNSW delta costs on Windows x64.
sources:
  - id: writes
    resource: "../../src/text_bm25/storage.rs"
  - id: queries
    resource: "../../src/text_bm25/rank.rs"
  - id: draft
    resource: "../../src/transactions.rs"
  - id: reuse
    resource: "../../src/liana_trie.rs"
  - id: nodes
    resource: "../../src/disk_trie.rs"
  - id: cache
    resource: "../../src/cache.rs"
  - id: probes
    resource: "DBreezeRealm tools/bm25_audit and _docs/findings/bm25-audit-2026-12-28"
---

# Archived BM25 mutation and reader retention audit

The results below describe the retired experimental implementation. It was never released. See [current page storage](text-bm25.md). The source paths now contain the new implementation.

**The original prototype required physical reclamation before sustained high-churn use.** Every change of field length invalidates stored length pairs in every occurrence block for that document. Compact removes older keys but leaves the backing storage at its high-water mark. Local observations below refer to the search candidate on 2026-12-28. The pinned release used for legacy behavior predates this API.

## Stable population

In a local Release build, 384 documents shared 19 terms in two fields. One writer added and removed the same extra token on ID 0, with one commit per change. Initial main table length was 274,109 bytes. Three runs per configuration gave the same ending sizes after 512 commits. Timings are medians of the three run medians. A test-only counting allocator affects timings.

| Reader and maintenance | Keys | Main file MiB | Write incl. commit ms | Commit ms | Common query µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| No paused query, no cleanup | 11731 | 29.325 | 17.84 | 16.14 | 229.9 |
| One paused query, four skipped cleanups | 11731 | 45.68 | 17.16 | 15.43 | 237.6 |
| Cleanup every 128 changes | 469 | 29.32 | 18.45 | 16.70 | 100.0 |

An active query kept the old result across commits and removal of all documents. The writer completed before resumption. A completed query in a still-open transaction permitted compaction. One paused query also prevented a second, independent in-memory engine from pruning 20 obsolete keys. After the reader finished, the independent control pruned all 20. The static `READERS` counter in [storage.rs](../../src/text_bm25/storage.rs) covers every engine using that library instance. Zero means either nothing was eligible or the operation was skipped.

### Pinned tree and cache

In the two unpruned runs the key/value byte count was identical, 30,496,024. The main file with the active reader used 17,149,706 more bytes. [Table::readers and Table::prepare](../../src/liana_trie.rs) select reuse only for `Readers::None`. [Tree::persist](../../src/disk_trie.rs) propagates the decision to node persistence. The pinned posting scan holds a tree version while it walks immutable records. Revisit this interaction before changing any general storage policy.

At 128 writes, switching off both read caches left main file lengths unchanged in both the unpinned and pinned runs. Live allocator bytes fell from 10,107,831 to 23,869 without a paused reader and from 12,776,677 to 62,675 with one. At 512 changes the paused case held 8,192 pages and 33,550,844 page bytes. The cache has a bounded contribution. Disabling it does not address the disk growth.

### In-memory storage

After 2,048 changes the measured allocator footprint went from 0.32 MiB to 125.12 MiB. A fresh compact transaction pruned 45,054 keys. Outstanding memory fell to 121.82 MiB. After a full delete, another cleanup and rebuilding the empty index it remained at 121.72 MiB. Periodic cleanup left 121.83 MiB after the same writes. This is retention in live storage, even after the reader has gone. A separate 2,048-change run with one paused query retained 125.17 MiB at the last writer checkpoint.

## Write and query costs

- A no-op replacement had a 15.01 ms median, compared to 0.9 µs for the empty transaction. Deleting a missing ID had a 15.02 ms median. The logical revision and main file length stayed constant. `drop(self.write(table)?)` marks the draft modified through `Draft::edit` before equality or nonexistence is known. A reservation-only path should preserve earlier pending changes and avoid publishing unchanged drafts.
- In the 100-document test (eight commits), separate calls produced 46.27 MiB of growth vs 0.68 MiB in batches. The median full transaction took 87.12 vs 27.31 ms. A batch groups changes by block and collapses repeated IDs. Single calls create intermediate revisions that cannot be observed by other committed readers.
- Repeating a query on 25,000 matches with limit 10 cost 5.20 ms and 6.06 MiB allocated per call. Enabling explanations raised the median to 71.87 ms and allocations to 61.26 MiB per call. [lexical](../../src/text_bm25/rank.rs) constructs JSON before top-k selection. Score first and recompute explanations for winners against the same revision.
- Full verification and rebuilding reconstruct all postings in a map. At 25,000 documents they allocated 207 and 216 MiB in total respectively. Rebuilding the same 10,000-document index three times, compacting after each rebuild, grew the main file from 7,042,431 to 21,072,517 bytes with 11,679 keys throughout.

## Vector overlay

On 640 vectors, changing metadata alone for all 640 IDs moved every ID to the exact delta. Median approximate query time rose from 0.325 to 33.28 ms. Exact took 4.19 ms. The candidate search repeatedly loaded stale entries, then read all replacements. After deleting all documents and compacting, graph lookup still took 24.20 ms. Separate graph retirement is required.

Track vector changes independently from document revisions, short-circuit empty indexes and choose Exact before repeated expansion when the overlay dominates. Preserve filtering against the selected document revision. Re-run the reader and cross-engine recovery cases for any format change.
