---
type: report
title: DBreezeRust RandomKeySorter within one transaction
description: Disk queue size, pending value ownership and duplicate reduction compared with direct insertion.
sources:
  - id: sorter
    resource: "../../src/transactions.rs"
  - id: values
    resource: "../../src/data_types.rs"
  - id: writer
    resource: "../../src/liana_trie.rs"
  - id: stream
    resource: "../../src/storage/stream.rs"
  - id: benchmark
    resource: "../../../_docs/findings/random-key-sorter-2026-12-29/report.md"
  - id: driver
    resource: "../../../tools/rks/probe.rs"
---

# DBreezeRust RandomKeySorter within one transaction

29 December 2026. The [new measurements](../../../_docs/findings/random-key-sorter-2026-12-29/report.md) use the Rust working tree, the released .NET 1.149.2026.1227 net8.0 library and the classic fixture. The [1.147 measurements](rks-memory-1.147.md) predate disk streaming. Distinguish the existing queue from the experimental caller-side algorithms.

## What affects time and memory

- Ordinary Rust `insert_random_key_sorter` converts both key and value immediately. A byte slice and a Vec both produce owned bytes. The CLR replay variant uses shared StorageBuffer semantics and was not timed.
- Each table uses an ordered map of binary keys. Replacing a pending entry drops its previous value. `flush(Some(table))` reserves the table, applies removals then inserts and drops that queue after success. Commit handles the remaining queues. A normal read sees the flushed draft, not unflushed operations. See [object lookup and queue semantics](objects.md).
- With unique keys the queue can simultaneously own the entire batch of payloads. Limiting the input count reduces this cost but does not impose a total process memory limit. With repeated keys, unnecessary partial flushes can turn many overwritten pending values into actual tree writes. Patches to records already streamed to disk can require private page replacements. The process I/O counters include these transfers and do not measure physical device writes.
- A low-risk investigation would replace unnecessary queued key clones at Flush with borrowed slices when the destination can consume them immediately. The memory-table path must still own any key it retains. The general sorter must preserve pending lookups, deferred write reservations, removal ordering, error behavior, selective flushes and rollback, including assigned sorter and object-index cases. No automatic flush was enabled.

For already buffered unique inputs, compare sorting a bounded list of keys and source positions with direct insertion. For many repeated changes, consider a map of distinct keys with reusable payload storage and sorting at flush. Measure variable-length replacement churn and retained capacities before adopting the prototypes in the engine.
