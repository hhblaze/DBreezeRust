# DBreeze for CPython

DBreeze stores ordered keys, values and search indexes in your process. The wheel includes the Rust engine. Use it in memory or point it at a database directory. No database server, .NET runtime or Python dependencies are required.

## Install

Use standard CPython 3.10 or later with the GIL enabled. The initial wheels support Windows x64, Linux x64 and ARM64 with glibc 2.17 or newer, and macOS on Intel. There is no native Apple silicon wheel in the initial release. Install a binary wheel for your platform with:

```sh
python -m pip install --only-binary=:all: dbreeze==0.118.0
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

Create and commit once per new index. Repeating creation at startup validates the profile and preserves data. A mismatch fails with `SchemaMismatch`. Ordinary writes go straight to `text_bm25_insert` and replace the entire document. See the [complete startup, insert and custom tokenizer examples](https://github.com/hhblaze/DBreezeRust/blob/python-v0.118.0/PythonCnnector/_docs/DBreeze_Python_skill.md) and [developer guide](https://github.com/hhblaze/DBreezeRust/blob/python-v0.118.0/PythonCnnector/_docs/DBreeze%20Python.%20Human%20Documentation.docx).

## Calling conventions

- Keys and values use `bytes`, UTF-8 `str`, or signed 64-bit `int`. Choose one key encoding per table. Set `value_type` when reading typed values. The default is bytes. Use `row.exists` to distinguish a missing row from a stored `None`. Use `remove_key` for deletion.
- `scan(table, key_type=int, value_type=str, limit=1000)` returns a page of key/value pairs. Continue from the last key with `start=key, inclusive=False`. Use `backward=True` to reverse order. Separate pages may see different commits. Import an immutable source or arrange a pause in application writes.
- Use `text_bm25_insert_batch` and the `_batch` variants of `text_bm25_search`, `text_vector_search` and `text_hybrid_rrf_search` to amortize dispatch. Each native transaction is owned by a worker thread. Search arguments and results cross the binding as UTF-8 JSON. Contiguous 1-D native float or double buffers are copied. Calls return materialized results.
- Metadata types are `Keyword`, `Boolean`, `Int64`. Combine `eq`, `one_of`, `exists` and `ranges` in `filter`. Range options are `min`, `max`, `exclude_min` and `exclude_max`. The terms `text_window` and `vector_window` set the candidate windows, `text_weight` and `vector_weight` weight the channels, `c` sets the RRF offset. Use `dbreeze.fuse_rrf` for ranked lists.
- Exact cosine is the default. To prepare HNSW, reserve the index and a fresh empty graph table in the same transaction. Call `tx.text_bm25_rebuild(index, graph_table)` and commit. Then pass `hnsw=True`. Check `approximate`, `partial` and `reason` on each response. Changed vectors are scored exactly until the next graph rebuild. Keep previous graph tables until all readers of the old revision have finished.
- Use `text_bm25_stats` for statistics, `text_bm25_verify` to recompute postings and `text_bm25_compact` in a fresh transaction to mark reusable pages. The return value counts pages marked. Ordinary writes also recycle eligible pages. Compaction does not shrink the underlying file. Commit maintenance writes explicitly. On failure check `DBreezeError.code` and `operation`, then roll back or leave the transaction.

## Developer build

From this directory, in a build venv with maturin installed, run `maturin build --release --locked -i python`. Test the wheel in a separate clean environment with `python -B tests/test_dbreeze.py -v`. The Python distribution takes its version from the connector Cargo manifest, which pins the matching DBreeze engine.
