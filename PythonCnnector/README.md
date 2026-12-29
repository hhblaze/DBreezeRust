# DBreeze for CPython

DBreeze stores ordered keys, values and search indexes in your process. The wheel includes the Rust engine. Use it in memory or point it at a database directory. No database server, .NET runtime or Python dependencies are required.

## Python 0.118.1 with DBreezeRust 0.118.0

Use `tx.select_many` to read several keys in one call. Combine `prefix`, `start` and `stop` to page through a range in either direction. A `CancellationToken` can stop one search or a group of searches. After a deferred write, close the transaction and call `db.wait_for_text_indexing()` to wait for the engine to finish.

## Install

Use standard CPython 3.10 or later with the GIL enabled. The release targets Windows x64, Linux x64 and ARM64 with glibc 2.17 or newer, and macOS on Intel. Apple silicon is outside this wheel matrix. After publication, install a binary wheel for your platform with:

```sh
python -m pip install --only-binary=:all: dbreeze==0.118.1
```

The same `cp310-abi3` wheel works across supported CPython versions on a given operating system and CPU architecture. Free-threaded Python and PyPy are outside this release's test matrix. Building from source needs Rust 1.89 or later and a native linker.

## Store and read a value

```python
from dbreeze import Engine

with Engine.open() as db:
    with db.transaction() as tx:
        tx.insert("cities", 7, "München")
        tx.commit()
    with db.transaction() as tx:
        row = tx.select("cities", 7, value_type=str)
        assert row.exists and row.value == "München"
```

Use `Engine.open("my-db")` for persistent storage. Close the database before opening it from another process or from DBreeze Rust or .NET. Match the stored key and value encodings. Use a matching engine with Unicode1 support for ranked indexes.

## One transaction for a source row and a search document

Use one long-lived engine per directory. Omit the path to use memory. Open and close a transaction on the same thread. Exiting its context discards uncommitted changes. A transaction cannot cross an `await` or be shared between workers.

```python
from dbreeze import Engine

schema = {
    "fields": [{"name": "title", "weight": 4.0}, {"name": "body"}],
    "metadata": {"state": "Keyword"},
    "dimension": 2, "space": "demo"
}
article = {
    "id": 42, "text": {"title": "Pump GF", "body": "Manual for C-02"},
    "meta": {"state": "approved"}, "vector": [3.0, 4.0], "space": "demo"
}
with Engine.open("demo-db") as db:
    # Startup. A matching profile validates the existing index.
    with db.transaction() as setup:
        setup.text_bm25_create("ArticlesBM25", schema)
        setup.commit()

    # Each ordinary update. Keep both writes atomic.
    with db.transaction() as tx:
        tx.synchronize_tables("Articles", "ArticlesBM25")
        tx.insert("Articles", 42, "Manual for C-02")
        tx.text_bm25_insert("ArticlesBM25", article)
        tx.commit()
    with db.transaction() as tx:
        result = tx.text_hybrid_rrf_search(
            "ArticlesBM25", text="GF", vector=[1.0, 0.0], space="demo",
            filter={"eq": {"state": "approved"}}, explain=True, limit=5)
        for hit in result["items"]:
            print(hit["id"], hit["score"], hit["explanation"])
        assert tx.select("Articles", 42, value_type=str).value == "Manual for C-02"
        assert tx.text_bm25_verify("ArticlesBM25")["count"] == 1
```

The default `Unicode1` analyzer is built in. It preserves letters, decimal digits and attached combining marks from the Unicode 17.0 repertoire. It matches `MÜNCHEN` with `münchen` and `Straße` with `STRASSE`. It keeps `café` distinct from `cafe`. Use `dbreeze.tokenize(text)` to check boundaries. For custom segmentation choose `"analyzer": "PretokenizedV1"` at creation and pass the output of the same application function in document `fields` and query `tokens`. No tokenizer plug-in is required.

Create and commit once per new index. Repeating creation at startup validates the profile and preserves data. A mismatch fails with `SchemaMismatch`. Ordinary writes go straight to `text_bm25_insert` and replace the entire document. See the [complete startup, insert and custom tokenizer examples](https://github.com/hhblaze/DBreezeRust/blob/python-v0.118.1/PythonCnnector/_docs/DBreeze_Python_skill.md) and [developer guide](https://github.com/hhblaze/DBreezeRust/blob/python-v0.118.1/PythonCnnector/_docs/DBreeze%20Python.%20Human%20Documentation.docx).

## Read several keys in one call

`tx.select_many(table, keys, *, value_type=bytes)` returns a list of `Row` objects. One nonempty batch makes one native request in the current transaction. Key order and duplicates are preserved. A missing key, a stored null and empty bytes remain distinct.

```python
from dbreeze import Engine, Row

with Engine.open() as db:
    with db.transaction() as tx:
        tx.insert("values", 3, None)
        tx.insert("values", 5, b"")
        tx.insert("values", 7, b"seven")
        keys = (key for key in [7, 4, 3, 7, 5])
        rows = tx.select_many("values", keys)
        assert rows == [
            Row(True, b"seven"), Row(False, None),
            Row(True, None), Row(True, b"seven"), Row(True, b""),
        ]
        tx.commit()
```

Use a finite iterable of one key type, including a generator. Wrap a single string or bytes key in a list. A bare string, bare bytes, mixed key types, bool, None and integers outside Int64 raise `InvalidParameter`. Choose `bytes`, `str` or `int` as the value type. A read or decoding error ends the call without a partial result. Positions in diagnostics start at zero. Generator exceptions propagate. Both input keys and output rows occupy memory. Start with 100–1,000 small keys per call and reduce that size for large values. A batch sees the same transaction state as repeated calls to `select`.

## Read a bounded prefix in either direction

```python
from dbreeze import Engine

with Engine.open() as db:
    with db.transaction() as tx:
        for i in range(5):
            tx.insert("catalog", f"book/{i}", i)
        tx.insert("catalog", "pen/1", 6)
        tx.commit()
    with db.transaction() as tx:
        opts = dict(prefix="book/", stop="book/4", limit=2,
                    key_type=str, value_type=int)
        first = tx.scan("catalog", **opts)
        second = tx.scan("catalog", start=first[-1][0],
                         inclusive=False, **opts)
        assert [v for k, v in first + second] == [0, 1, 2, 3]
        tail = tx.scan("catalog", prefix="book/", backward=True,
                       start="book/4", stop="book/2",
                       stop_inclusive=True, value_type=int)
        assert [v for k, v in tail] == [4, 3, 2]
```

The traversal includes `start` and excludes `stop` by default. Change these ends independently with `inclusive` and `stop_inclusive`. In reverse order, start is the upper bound. An empty intersection returns an empty list. Use `limit=0` for no results. The default limit is 1,000.

`prefix=None` imposes no restriction. An empty prefix (`""` or `b""`) matches nothing. An empty start or stop is a real key. Prefixes use bytes or strings. Supply a single type for all explicit bounds. Key decoding uses `key_type` independently. Strings compare by their UTF-8 bytes, without case folding. Keep direction, prefix and stop unchanged when continuing from the last key with `inclusive=False`. Use a matching key codec when feeding a decoded key into the next page. Pages can observe different commits.

## Wait for deferred changes

```python
from dbreeze import Engine, DBreezeError

with Engine.open() as db:
    with db.transaction() as tx:
        tx.text_bm25_create("notes", {})
        tx.commit()
    with db.transaction() as tx:
        item = {"id": 7, "text": {"body": "brass seal"}}
        tx.text_bm25_insert("notes", item, deferred_indexing=True)
        tx.commit()

    # The writer has left its context.
    try:
        db.wait_for_text_indexing()
    except DBreezeError as exc:
        print(exc.operation, exc.code, str(exc))
        raise
    assert db.pending_index_tasks() == 0
    with db.transaction() as tx:
        result = tx.text_bm25_search("notes", text="brass")
        assert result["items"][0]["id"] == 7
```

- `db.wait_for_text_indexing()` releases the GIL and waits until no indexing work is requested or running. It returns `True` on success. It has no timeout or cancellation parameter. New writers can keep it waiting indefinitely. Close the writer first. Even after commit, an open transaction on the calling thread makes wait and resume raise `ActiveTransaction`.
- `db.pending_index_tasks()` counts WABI and BM25 queue records across the engine. A record can cover multiple IDs. The count can change immediately. Use `tx.text_bm25_pending(table)` for the pending IDs in one index. A zero count alone cannot establish that the last pass succeeded.
- On `IndexingFailed`, inspect the cause, correct it, then call `db.resume_text_indexing()` outside a transaction. It returns `None` after requesting work or finding an empty queue. Follow it with another wait. A repeated request does not start a second worker. Avoid an unconditional retry loop.
- Closing the engine while a transaction is open raises `ActiveTransaction`. A simultaneous engine operation such as a wait can raise `Busy` on close. Let it finish before retrying close. A closed engine raises `Closed`. A failed session worker raises `WorkerFailed`.

## Cancel a search from another thread

```python
from concurrent.futures import ThreadPoolExecutor
from dbreeze import CancellationToken, DBreezeError, Engine

def search(db, token):
    with db.transaction() as tx:
        try:
            return tx.text_bm25_search(
                "notes", text="seal", cancel_token=token
            )
        except DBreezeError as exc:
            if exc.code != "Cancelled":
                raise
            # This transaction is still usable by its owner.
            assert tx.text_bm25_stats("notes")["count"] == 1
            return None

with Engine.open() as db:
    with db.transaction() as tx:
        tx.text_bm25_create("notes", {})
        tx.text_bm25_insert("notes", {"id": 7, "text": {"body": "seal"}})
        tx.commit()
    with ThreadPoolExecutor(max_workers=1) as pool:
        token = CancellationToken()
        future = pool.submit(search, db, token)
        token.cancel()  # A user stopped the search.
        answer = future.result()
        assert answer is None or answer["items"][0]["id"] == 7
```

Pass `cancel_token=` to `text_bm25_search`, `text_vector_search`, `text_hybrid_rrf_search` or their three batch variants. For example, `tx.text_bm25_search_batch("notes", [{"text": "seal"}], cancel_token=token)`. Supply one token outside the query dictionaries. The default is `None`. A wrong token type or a token inside a batch item raises `InvalidParameter`.

Share a token across independent searches to cancel them together. `cancel()` is thread-safe, returns `None` and can be repeated. The read-only flag `is_cancelled` never resets. Create a fresh token for another search. Only the transaction owner may use the transaction.

Cancellation takes effect at a checkpoint. An HNSW traversal, a postings block, a hit explanation or fusion can delay the response. A racing call may return a complete result or raise `DBreezeError` with code `Cancelled` and the public method name. No partial batch is returned. The vector flag `partial` keeps its normal meaning. The caller still chooses whether to commit or roll back. Cancellation does not affect writes, indexing or standalone `fuse_rrf`.

## Calling conventions

- Keys and values use `bytes`, UTF-8 `str`, or signed 64-bit `int`. Choose one key encoding per table. Set `value_type` when reading typed values. The default is bytes. Use `row.exists` to distinguish a missing row from a stored `None`. Use `remove_key` for deletion.
- `scan(table, key_type=int, value_type=str, limit=1000)` returns a page of key/value pairs. Continue from the last key with `start=key, inclusive=False`. Use `backward=True` to reverse order. Separate pages may see different commits. Import an immutable source or arrange a pause in application writes.
- Use `text_bm25_insert_batch` and the `_batch` variants of `text_bm25_search`, `text_vector_search` and `text_hybrid_rrf_search` to amortize dispatch. Each native transaction is owned by a worker thread. Search arguments and results cross the binding as UTF-8 JSON. Contiguous 1-D native float or double buffers are copied. Calls return materialized results.
- Metadata types are `Keyword`, `Boolean`, `Int64`. Combine `eq`, `one_of`, `exists` and `ranges` in `filter`. Range options are `min`, `max`, `exclude_min` and `exclude_max`. The terms `text_window` and `vector_window` set the candidate windows, `text_weight` and `vector_weight` weight the channels, `c` sets the RRF offset. Use `dbreeze.fuse_rrf` for ranked lists.
- Exact cosine is the default. To prepare HNSW, reserve the index and a fresh empty graph table in the same transaction. Call `tx.text_bm25_rebuild(index, graph_table)` and commit. Then pass `hnsw=True`. Check `approximate`, `partial` and `reason` on each response. Changed vectors are scored exactly until the next graph rebuild. Keep previous graph tables until all readers of the old revision have finished.
- Use `text_bm25_stats` for statistics, `text_bm25_verify` to recompute postings and `text_bm25_compact` in a fresh transaction to mark reusable pages. The return value counts pages marked. Ordinary writes also recycle eligible pages. Compaction does not shrink the underlying file. Commit maintenance writes explicitly. On failure check `DBreezeError.code` and `operation`, then roll back or leave the transaction.

## Developer build

From this directory, in a build venv with maturin installed, run `maturin build --release --locked -i python`. Test the wheel in a separate clean environment with `python -I -B -m unittest discover -s tests -v`. The Python distribution takes its version from the connector Cargo manifest, which pins the matching DBreeze engine.

Check documentation examples with `python -I -B tools/check_examples.py`. See [changes](CHANGELOG.md) and [the validation guide](tools/README.md) for reproducible checks and benchmark commands.
