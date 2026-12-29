# DBreeze for Python

DBreeze is an embedded database for ordered key-value tables, ranked text search and vector search. The Python wheel includes the Rust engine. You can use it in memory or save data to a directory. No server, .NET runtime or extra Python packages are needed.

## Python 0.118.1 with DBreezeRust 0.118.0

Use `tx.select_many` to read several keys in one call. Combine `prefix`, `start` and `stop` to page through a range in either direction. A `CancellationToken` can stop one search or a group of searches. After a deferred write, close the transaction and call `db.wait_for_text_indexing()` to wait for the engine to finish.

## Install

Use standard CPython 3.10 or later with the GIL enabled. The release targets Windows x64, Linux x64 and ARM64 with glibc 2.17 or newer, and macOS on Intel. Apple silicon is outside this wheel matrix. After publication, install a binary wheel with the following command.

```sh
python -m pip install --only-binary=:all: dbreeze==0.118.1
```

One wheel per platform covers multiple CPython versions through the stable ABI. Building from source requires Rust 1.89 or later and a native linker.

## Write a row and search it

```python
from dbreeze import Engine

with Engine.open() as db:
    # Create once at startup. A matching repeat validates the profile.
    with db.transaction() as tx:
        tx.text_bm25_create("notes-bm25", {})
        tx.commit()

    # Publish a row and its index entry together.
    with db.transaction() as tx:
        tx.synchronize_tables("notes", "notes-bm25")
        title = "Brass pump seal"
        tx.insert("notes", 7, title)
        tx.text_bm25_insert("notes-bm25", {"id": 7, "text": {"body": title}})
        tx.commit()

    with db.transaction() as tx:
        hits = tx.text_bm25_search("notes-bm25", text="pump")["items"]
        row = tx.select("notes", hits[0]["id"], value_type=str)
        assert row.exists and row.value == "Brass pump seal"
```

Use `Engine.open("my-db")` for persistent storage. Keep one engine per directory and close it before opening the same files from another process or runtime. A transaction belongs to its creating thread. Leaving the block discards uncommitted changes.

## Read a bounded range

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

## Search options

- Use BM25F to assign more weight to titles than to body text.
- The built-in Unicode1 tokenizer handles multiple scripts. Choose PretokenizedV1 for application-defined tokens.
- Supply your own vectors for cosine similarity or HNSW. Combine text and vector results with reciprocal rank fusion.
- Index updates are synchronous by default. Choose deferred indexing per write when queries can tolerate a delay.

See the [Python guide and examples](https://github.com/hhblaze/DBreezeRust/tree/python-v0.118.1/PythonCnnector) for key encodings, batch operations, filters, indexing and hybrid search.
