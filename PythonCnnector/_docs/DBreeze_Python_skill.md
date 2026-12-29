# DBreeze for Python applications

Use this guide when writing Python code that opens a DBreeze database, reads or writes ordered keys, or uses ranked text and hybrid search. The `dbreeze` wheel contains the Rust engine. Use standard CPython 3.10 or later with the GIL enabled. The cp310-abi3 wheel is specific to the operating system and CPU architecture. Python 0.118.1 embeds DBreezeRust 0.118.0. The release matrix targets wheels for Windows x64, Linux with glibc 2.17 or newer on x64 and ARM64, and macOS on Intel. Apple silicon is outside this matrix. No .NET runtime or database service is required.

## Open, write and read

After publication, install from PyPI with `python -m pip install --only-binary=:all: dbreeze==0.118.1`. Verify with `python -m pip show dbreeze`. For an offline install use `python -m pip install --no-index path/to/the.whl`. Import `Engine` from `dbreeze`. Use a single long-lived engine per path. `Engine.open()` gives an in-memory database. Close the engine before handing a disk database to a different process or runtime.

```python
from dbreeze import Engine

with Engine.open("catalog") as db:
    with db.transaction() as tx:
        tx.synchronize_tables("titles", "authors")
        tx.insert("titles", 17, "Pump assembly")
        tx.insert("authors", 17, "Mira")
        tx.commit()
    with db.transaction() as tx:
        row = tx.select("titles", 17, value_type=str)
        assert row.exists and row.value == "Pump assembly"
```

- Explicitly commit writes. Context exit discards outstanding edits. Call `rollback()` after a failed write if you retain the transaction. Choose table names before writing. Reserve all write tables together once with `synchronize_tables(*names)`.
- Each thread owns its transaction. Do not nest transactions on one thread or share a transaction between workers. Keep the entire transaction inside a synchronous function when using an async application. Never suspend it across `await`.
- Use `bytes`, UTF-8 `str`, or signed 64-bit `int` consistently for keys and values. The default read type is bytes. A stored `None` has `exists=True`. A missing row has `exists=False`. Use `remove_key(table, key)` for deletion.
- Read pages with `scan(table, key_type=int, value_type=str, limit=1000)`. Continue with `start=page[-1][0], inclusive=False`. For descending traversal add `backward=True` to every call. Fresh transactions can see intervening writes.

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

## Choose a search profile

Use a separate search table for each profile. Keep existing WABI indexes intact. Install the dbreeze wheel that matches your Python interpreter. Python calls the same Rust tokenizer through the bundled native extension.

### Create or validate an index at startup

`text_bm25_create` establishes the definition. `text_bm25_insert` replaces one document. Each dedicated search table stores its own profile. One successful creation and commit is enough for the lifetime of that index. The engine can open before you decide to use search. Create during initialization, deployment or lazy setup before the first insert. Ordinary inserts and queries use the stored definition.

```python
from dbreeze import Engine

with Engine.open("notes-db") as db:
    index = "notes-bm25"
    with db.transaction() as setup:
        setup.text_bm25_create(index, {})
        setup.commit()
```

The default definition `{}` uses one field named `body` and the built-in analyzer. The explicit equivalent is `{"analyzer": "Unicode1"}`.

### Write and search in ordinary transactions

Run the following program after the setup program, in the same working directory. Opening the engine again demonstrates persistence. In a long-running application, keep the engine open and reuse it.

```python
from dbreeze import Engine

with Engine.open("notes-db") as db:
    index = "notes-bm25"
    with db.transaction() as tx:
        tx.text_bm25_insert(index, {
            "id": 7, "text": {"body": "Café in München"}
        })
        tx.commit()
    with db.transaction() as read:
        result = read.text_bm25_search(index, text="MÜNCHEN")
        assert result["items"][0]["id"] == 7
```

- Calling Create again with the same definition validates the existing index. It keeps documents, pending work and the index revision. Calling it once per application startup is convenient on disk, but optional. Avoid calling it in the write loop because validation still reserves the table for writing.
- A disk index survives closing and reopening the engine. A new in-memory engine starts empty. Create the index again after discarding its table or starting a new in-memory database.
- A first insert into an uninitialized index fails with IndexNotReady. Creating and inserting in one transaction is also valid when initial data and the profile must commit together. Rolling that transaction back leaves the index uninitialized.
- A different field order, weight, analyzer or vector profile raises SchemaMismatch. Roll back the failed write. Use a fresh name and import from the original application rows to change a profile. Do not mix WABI, ordinary rows and ranked documents in one table.

### How Unicode1 creates searchable terms

BM25 ranks documents by the terms they contain. A tokenizer turns a field or query into an ordered sequence of terms. For “pump seal pump”, the term pump occurs twice. Those repetitions affect term frequency and document length. The query uses the same analysis so that a word entered at search time can match an indexed term.

Unicode1 is built in and selected by default. It requires no language pack, dictionary, plug-in or operating-system locale setting. Both engines use the same Unicode 17.0 character and case tables. The Python connector calls the Rust implementation. Supply the document key "text" and query argument text=. Use `dbreeze.tokenize` to inspect the exact output.

```python
from dbreeze import tokenize
print(" / ".join(tokenize("MÜNCHEN Straße Café C‑02")))
```

A letter or a decimal digit starts a term. Combining marks stay with their base. A single dot, underscore or supported hyphen between groups stays inside a term. Other punctuation separates terms. There is no minimum word length beyond one base character.

The analyzer uses canonical normalization (NFC), full locale-independent Unicode case folding and NFC again. It maps U+2010, U+2011, U+2013 and U+2212 to the ASCII hyphen. Canonically equivalent spellings match. Accents remain significant. In particular café and cafe are distinct, as are ё and е.

| Input | Tokens in order |
|---|---|
| `MÜNCHEN Straße STRASSE` | `münchen, strasse, strasse` |
| `français CAFÉ cafe` | `français, café, cafe` |
| `Ёлка елка Київ` | `ёлка, елка, київ` |
| `C‑02 v1.2 a_b A--3` | `c-02, v1.2, a_b, a, 3` |
| `Σςσ ١٢٣ हिन्दी` | `σσσ, ١٢٣, हिन्दी` |
| `東京 北京大学` | `東京, 北京大学` |

Unicode1 recognizes characters across scripts. It does not infer a language, remove stop words, stem inflections or split compounds. Pump and pumps remain different terms. A continuous run such as 北京大学 stays one term. A query for 北京 alone does not match it. Use application tokens when word boundaries depend on a dictionary or a model.

### Supply a custom tokenizer

Choose PretokenizedV1 to own the rules. Implement a function in the application and call it for both documents and queries. The application supplies arrays of complete, nonempty tokens. DBreeze preserves case, punctuation, order and repeated occurrences in documents. It does not call your function or store its code. Select `{"analyzer": "PretokenizedV1"}` when creating the table. Use the document key "fields" and query argument tokens=. Omit the raw text inputs in this mode.

The example splits on ASCII spaces, keeps C++ intact and splits one known Chinese compound using a small dictionary rule. Its document has four tokens, including C++ twice. The query requires both C++ and 北京. Lowercase c++ would be a different token.

```python
from dbreeze import Engine


def terms(text):
    out = []
    for word in text.split(" "):
        if word == "北京大学":
            out.extend(["北京", "大学"])
        elif word:
            out.append(word)
    return out


with Engine.open("notes-db") as db:
    index = "courses-v1"
    with db.transaction() as setup:
        setup.text_bm25_create(index, {"analyzer": "PretokenizedV1"})
        setup.commit()

    with db.transaction() as tx:
        tx.text_bm25_insert(index, {
            "id": 9, "fields": {"body": terms("C++ 北京大学 C++")}
        })
        tx.commit()

    with db.transaction() as read:
        hits = read.text_bm25_search(
            index, tokens=terms("C++ 北京"), all=True
        )
        assert hits["items"][0]["id"] == 9
```

Use the same tokenizer and version in every writing or querying client. DBreeze can validate the stored mode, but cannot detect changes in an external dictionary. Version the table name and rebuild from source when your rules change. A maintenance rebuild only has the indexed tokens.

### Weight fields and combine text with vectors

Use `weight` and `b` per field for BM25F. The defaults are 1 and 0.75. The saturation parameter `k1` defaults to 1.2. The default IDF profile is `Positive`. Use stable nonnegative integer IDs up to 2**63 - 1. With `all=True`, every distinct query term must match.

For a reproducible example, run this script in a new directory. The titles table contains the lookup projection only. Keep the complete source elsewhere if you need to change the profile.

```python
from dbreeze import Engine

index = "manuals-bm25"
schema = {
    "fields": [{"name": "title", "weight": 4.0}, {"name": "body"}],
    "metadata": {"live": "Boolean"},
    "dimension": 2, "space": "demo",
}


def manual(i, title, body, live, vector):
    return {
        "id": i, "text": {"title": title, "body": body},
        "meta": {"live": live}, "vector": vector, "space": "demo",
    }


docs = [
    manual(101, "Pump seal", "Repair kit", True, [0.8, 0.6]),
    manual(102, "Motor care", "Pump guide", True, [1.0, 0.0]),
    manual(103, "Pump parts", "Pump draft", False, [1.0, 0.0]),
]
with Engine.open("manuals-db") as db:
    with db.transaction() as setup:
        setup.text_bm25_create(index, schema)
        setup.commit()

    with db.transaction() as tx:
        tx.synchronize_tables("titles", index)
        for doc in docs:
            tx.insert("titles", doc["id"], doc["text"]["title"])
        tx.text_bm25_insert_batch(index, docs)
        tx.commit()

    q = dict(
        text="pump", vector=[1.0, 0.0], space="demo",
        filter={"eq": {"live": True}},
        text_weight=2.0, explain=True, limit=2,
    )
    with db.transaction() as tx:
        text = tx.text_bm25_search(index, **q)
        vector = tx.text_vector_search(index, **q)
        fused = tx.text_hybrid_rrf_search(index, **q)
        for hit in fused["items"]:
            i = hit["id"]
            title = tx.select("titles", i, value_type=str).value
            print(i, title, round(hit["score"], 6))
        assert text["items"][0]["id"] == 101
        assert vector["items"][0]["id"] == 102
        assert [h["id"] for h in fused["items"]] == [101, 102]

    with db.transaction() as tx:
        tx.synchronize_tables("titles", index)
        edit = manual(102, "Drive care", "Pump guide", True, [1, 0])
        tx.insert("titles", 102, "Drive care")
        tx.text_bm25_insert(index, edit, deferred_indexing=True)
        tx.remove_key("titles", 103)
        tx.text_bm25_remove(index, 103, deferred_indexing=True)
        tx.commit()

    db.wait_for_text_indexing()


    with db.transaction() as tx:
        assert tx.text_bm25_verify_summary(index)["count"] == 2
```

The title match wins text rank one. The exact vector match wins vector rank one. The filter excludes draft 103. RRF gives 101 the higher score because `2/61 + 1/62` exceeds `2/62 + 1/61`. Each channel adds its weight divided by `c + rank`, starting at rank 1. A missing ID contributes zero. Defaults are `c=60`, two weights of 1, `text_window=50`, `vector_window=50` and `limit=10`. For external ranked lists call `fuse_rrf([{"ids": [101, 102]}, {"ids": [102]}])` from `dbreeze`.

## Queries, filtering and vector recall

- The result is a dictionary. Read `items`, `revision`, `candidates`, `approximate`, `partial` and `reason`. With `explain=True` each hit can include an explanation. Hybrid results expose `lexical` and `vector` rankings. Resolve IDs against the application table. Handle a missing row when the index is catching up.
- Declare metadata as `Keyword`, `Boolean` or `Int64`. Apply filters before ranking. Example with declared fields `filter={"one_of": {"state": ["published", "archived"]}, "ranges": {"year": {"min": 2024}}, "exists": ["author"]}`. Range bounds are inclusive unless `exclude_min` or `exclude_max` is set.
- Set one vector dimension and embedding space per index. Supply nonzero finite vectors of that dimension and use the same space in documents and queries. The default compares exact cosine similarity.
- To build a graph, reserve the index and a fresh empty graph table, call `tx.text_bm25_rebuild(index, graph_table="manuals-graph")`, then commit. Request `hnsw=True`. The candidate budget defaults to 1,000. Keep `exact_fallback=True` unless partial results are acceptable.
- For repeated queries use `text_bm25_search_batch`, `text_vector_search_batch` or `text_hybrid_rrf_search_batch` with a list of query dictionaries. Bound batches because Python materializes inputs and results.

## Writes and maintenance

- `text_bm25_insert` and `text_bm25_insert_batch` replace complete documents, including metadata and coordinates. Use `text_bm25_remove` or `text_bm25_remove_batch` for deletion. Application-table writes never update the search index automatically.
- Default indexing is synchronous. Pass `deferred_indexing=True` to a write for background work. Validation and tokenization still happen in the calling transaction. A later synchronous update supersedes pending work for the same ID. Search sees the last indexed document until the new version is applied. Stop writers, close their transactions and call `db.wait_for_text_indexing()` before maintenance.
- To backfill an existing application table, read a bounded page, finish the reader, convert rows to documents, write a batch and advance the checkpoint only after commit. Pause writes or reconcile inserts, changes and deletions before cutover.
- `text_bm25_stats` returns the frequency map. `text_bm25_verify_summary` checks internal consistency without returning that map. `text_bm25_verify` also returns it. Rebuild regenerates derived data from the indexed documents. It cannot infer missing application edits. Commit `text_bm25_compact` after requesting compaction.
- Configure `Engine.open(path, bm25_sort_buffer_size=40 * 1024 * 1024)` for the default 40 MiB per growing sort buffer. Large local sorts may use temporary files. This setting does not bound total process memory.
- Catch `DBreezeError` outside the transaction block and inspect `code` and `operation`. Check the definition, ID, field names, metadata types and vector space first. Preserve a closed backup of the complete database before destructive maintenance.

## Parameter and return value reference

The wheel ships `py.typed` and Python signatures. Parameters after `*` are keyword-only. The Python version is 0.118.1 and the embedded engine is 0.118.0.

### Engine and tables

| Call | Behavior |
| --- | --- |
| `Engine(path=None, *, bm25_sort_buffer_size=None)` or `Engine.open(...)` | A string or path-like object selects a directory. Omit the path for memory. The optional buffer is a positive byte count per growing BM25 sort buffer. `None` uses 41,943,040 bytes (40 MiB). |
| `db.transaction()` | Return a thread-bound transaction. Use it as a context manager. Close active transactions before `db.close()`. |
| `tx.synchronize_tables(*names)` | Reserve the write set before writing. Pass table names as separate arguments. |
| `tx.insert(table, key, value)` | Return `False` for a new key and `True` for an update. Use `None` for a stored null. |
| `tx.select(table, key, *, value_type=bytes)` | Return a `Row(exists, value)`. Check `exists` before using `value`. |
| `tx.remove_key(table, key)` | Return `True` if a key was removed. |
| `tx.scan(table, *, key_type=bytes, value_type=bytes, backward=False, limit=1000, start=None, inclusive=True, stop=None, stop_inclusive=False, prefix=None)` | Return a list of decoded pairs. Set the key and value codecs explicitly. Pass the last key with `inclusive=False` on the next page. |
| `tx.commit()`, `tx.rollback()`, `tx.close()` | Return `None`. Commit makes changes durable for a disk database. Rollback discards pending writes. Closing ends the transaction. |

### Index definitions and writes

- `text_bm25_create(table, schema)` accepts a dictionary. Defaults are one `body` field, `weight=1.0`, `b=0.75`, `k1=1.2`, `idf="Positive"`, `analyzer="Unicode1"` and empty metadata. Supply 1–256 distinct field names, positive weights, `0 <= b <= 1` and nonnegative `k1`. The alternative IDF mode is `"Fts5Compat"`.
- Declare metadata types in `schema["metadata"]` and pass values in `document["meta"]`. Vectors are disabled with `dimension=0` and an empty `space`. For vectors set both a positive dimension and a nonempty space name. `single_precision=False` keeps double precision.
- Use `text_bm25_insert(table, document, *, deferred_indexing=False)` or `text_bm25_insert_batch(table, documents, *, deferred_indexing=False)`. Always provide an explicit nonnegative signed 64-bit `id`. Use a `text` mapping for Unicode1 or a `fields` mapping of token lists for PretokenizedV1. Optional keys include `meta`, `vector`, `space` and a string `source_version`.
- Use `text_bm25_remove(table, doc_id, *, deferred_indexing=False)` or `text_bm25_remove_batch(table, ids, *, deferred_indexing=False)`. Create, insert, remove and rebuild return `None`. Always commit the write transaction.

### Queries and inspection

- `text_bm25_search(table, **query)`, `text_vector_search(table, **query)` and `text_hybrid_rrf_search(table, **query)` return a dictionary. Their `_batch(table, queries)` variants return one dictionary per input in order. Pass query keys directly to single searches. Use dictionaries in batches.
- Use `text` or `tokens` for lexical input. `all=False` matches any term. Set `all=True` to require every term. Set `limit=10` and `explain=False` by default. Supply `vector` and `space` for vector search. `hnsw=False`, `candidate_budget=1000` and `exact_fallback=True` are the vector defaults.
- Hybrid search defaults to `text_window=50`, `vector_window=50`, `text_weight=1.0`, `vector_weight=1.0` and `c=60`. For external rankings `fuse_rrf(lists, *, allowed=None, c=60, limit=10)` returns a list of hits directly. Each channel supplies `ids` and optionally `window` and `weight`.
- `text_bm25_pending(table)` returns the number of pending IDs. `text_bm25_stats(table)` and `text_bm25_verify(table)` return `revision`, `count`, `lengths` and `df`. `text_bm25_verify_summary(table)` replaces the frequency map with a distinct term count named `terms`.
- `text_bm25_rebuild(table, graph_table=None)` rebuilds derived records. A graph needs its own fresh table. `text_bm25_compact(table)` returns the number of pages marked for reuse. Commit either operation in a separate write transaction after draining pending work.

### Check a small synchronous batch

```python
from dbreeze import Engine

with Engine.open(bm25_sort_buffer_size=40 * 1024 * 1024) as db:
    with db.transaction() as tx:
        tx.text_bm25_create("parts", {})
        tx.commit()
    with db.transaction() as tx:
        docs = [{"id": 8, "text": {"body": "brass seal"}}]
        tx.text_bm25_insert_batch("parts", docs, deferred_indexing=False)
        tx.commit()
    with db.transaction() as tx:
        assert tx.text_bm25_pending("parts") == 0
        assert tx.text_bm25_verify_summary("parts")["terms"] == 2
        assert tx.text_bm25_stats("parts")["df"]["seal"] == 1
```
