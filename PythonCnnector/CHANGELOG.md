# Release notes

## 0.118.1 (unreleased)

This connector embeds DBreezeRust 0.118.0. Existing databases and calls remain compatible. The Rust and .NET engines are unchanged.

- `Engine.wait_for_text_indexing()` waits for engine-wide indexing, releases the GIL and returns `True` on success. A failed pass raises `IndexingFailed`. Finish and close the transaction first. There is no indexing timeout or cancellation parameter.
- `Engine.pending_index_tasks()` reports WABI and BM25 queue records. `Engine.resume_text_indexing()` schedules retained work after a fault. It returns `None`. Check completion separately.
- A new `CancellationToken` can be shared across threads. Pass the optional keyword `cancel_token` to BM25, vector and hybrid RRF searches, including their batch variants. On cancellation the entire call raises `Cancelled`. The caller retains the transaction.
- `Transaction.select_many(table, keys, *, value_type=bytes)` returns one `Row` per key with order, duplicates and nulls preserved. Each nonempty batch uses one native worker request.
- `Transaction.scan` adds keyword-only `stop=None`, `stop_inclusive=False` and `prefix=None`. The interval and prefix are intersected before traversal. An empty prefix matches nothing. The default start remains inclusive.
- Closing an engine with active transactions reports `ActiveTransaction`. A conflicting engine call such as an ongoing wait can produce `Busy`. An interrupted session channel reports `WorkerFailed`.

See the [Python guide](./_docs/DBreeze_Python_skill.md), [examples](./README.md) and [validation instructions](./tools/README.md).

## 0.118.0

First PyPI package, with DBreezeRust 0.118.0, transaction-scoped storage, Unicode1, BM25, vector search and hybrid RRF.
