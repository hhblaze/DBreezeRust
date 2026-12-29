"""DBreezeRust. Write operations are committed only by an explicit commit()."""

import json
from collections.abc import Iterable
from threading import get_ident, local
from typing import NamedTuple
from weakref import ref

from . import _native
from ._native import CancellationToken

__all__ = [
    "CancellationToken",
    "DBreezeError",
    "Engine",
    "Row",
    "Transaction",
    "fuse_rrf",
    "tokenize",
]


class DBreezeError(Exception):
    def __init__(self, code, operation, detail=""):
        self.code = code
        self.operation = operation
        super().__init__(f"{operation}: {code}" + (f" ({detail})" if detail else ""))


def _invoke(fn, *args, operation=None):
    try:
        return fn(*args)
    except (ValueError, RuntimeError, OSError, TypeError, OverflowError) as exc:
        if isinstance(exc, RuntimeError) and len(exc.args) == 2 and exc.args[0] == "IndexingFailed":
            raise DBreezeError("IndexingFailed", operation or fn.__name__, exc.args[1]) from exc
        known = {
            "Busy",
            "InvalidParameter",
            "SchemaMismatch",
            "WrongThread",
            "Closed",
            "IndexNotReady",
            "IncompatibleFormat",
            "ExactUnavailable",
            "CorruptIndex",
            "ActiveTransaction",
            "WorkerFailed",
        }
        code = (
            str(exc)
            if str(exc) in known
            else ("IO" if isinstance(exc, OSError) else "InvalidParameter")
        )
        raise DBreezeError(
            code, operation or fn.__name__, "" if code == str(exc) else str(exc)
        ) from exc


def _vector_buffer(value):
    with memoryview(value) as view:
        if view.ndim != 1 or view.format not in ("f", "d") or not view.c_contiguous:
            raise ValueError("expected contiguous one-dimensional f32/f64 coordinates")
        # Snapshot before releasing the GIL, including for writable views.
        return view.tolist()


def _json(data):
    return json.dumps(
        data, ensure_ascii=False, allow_nan=False, separators=(",", ":"), default=_vector_buffer
    )


def tokenize(text):
    """Return Unicode1 terms in order, preserving repeated occurrences."""
    return _invoke(_native.analyze, text, operation="tokenize")


def fuse_rrf(lists, *, allowed=None, c=60, limit=10):
    channels = [{"weight": 1.0, "window": 50} | item for item in lists]
    data = {
        "lists": channels,
        "allowed": None if allowed is None else list(allowed),
        "c": c,
        "limit": limit,
    }
    payload = _invoke(_json, data, operation="fuse_rrf")
    return json.loads(_invoke(_native.rrf, payload, operation="fuse_rrf"))


class Row(NamedTuple):
    exists: bool
    value: bytes | str | int | None


def _codec(kind):
    return kind is bytes or kind is str or kind is int


def _encode(data):
    if type(data) is bytes:
        return data
    if type(data) is str:
        return data.encode("utf-8")
    if type(data) is int and -(1 << 63) <= data < (1 << 63):
        return (data + (1 << 63)).to_bytes(8, "big")
    raise DBreezeError("InvalidParameter", "encode", "expected bytes, str or Int64")


def _decode(data, kind):
    if data is None:
        return None
    raw = bytes(data)
    if kind is bytes:
        return raw
    if kind is str:
        return raw.decode("utf-8")
    if kind is int and len(raw) == 8:
        return int.from_bytes(raw, "big") - (1 << 63)
    raise DBreezeError("InvalidParameter", "decode", "expected bytes, str or Int64")


class Engine:
    """One engine per directory. Pass None for an in-memory database."""

    def __init__(self, path=None, *, bm25_sort_buffer_size=None):
        self._native = _invoke(_native.Engine, path, bm25_sort_buffer_size)
        self._local = local()

    @classmethod
    def open(cls, path=None, *, bm25_sort_buffer_size=None):
        return cls(path, bm25_sort_buffer_size=bm25_sort_buffer_size)

    def _require_no_transaction(self, operation):
        active = getattr(self._local, "active", None)
        if active is not None and active() is not None:
            raise DBreezeError("ActiveTransaction", operation)

    def pending_index_tasks(self) -> int:
        """Count WABI and BM25 queue records across this engine, not document IDs."""
        return _invoke(self._native.pending_index_tasks)

    def wait_for_text_indexing(self) -> bool:
        """Wait for engine-wide indexing to finish. Return True or raise IndexingFailed.

        Close the calling thread's transaction first, including after commit.
        Continuous writes may keep this call waiting indefinitely.
        """
        self._require_no_transaction("wait_for_text_indexing")
        return _invoke(self._native.wait_for_text_indexing)

    def resume_text_indexing(self) -> None:
        """Schedule retained work after a failure. Wait separately to check its outcome."""
        self._require_no_transaction("resume_text_indexing")
        _invoke(self._native.resume_text_indexing)

    def transaction(self):
        self._require_no_transaction("transaction")
        tx = Transaction(self, _invoke(self._native.begin))
        self._local.active = ref(tx)
        return tx

    def close(self):
        _invoke(self._native.close)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


class Transaction:
    """A synchronous, thread-bound session. Use a with block and explicit commit."""

    def __init__(self, engine, session):
        self._engine = engine
        self._session = session
        self._owner = get_ident()

    def close(self):
        if get_ident() != self._owner:
            raise DBreezeError("WrongThread", "close")
        if self._session is not None:
            try:
                _invoke(self._session.close)
            finally:
                self._session = None
                self._engine._local.active = None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def _check(self, name):
        if get_ident() != self._owner:
            raise DBreezeError("WrongThread", name)
        if self._session is None:
            raise DBreezeError("Closed", name)

    def _call(self, name, *args, operation=None):
        if self._session is None:
            raise DBreezeError("Closed", name)
        return _invoke(getattr(self._session, name), *args, operation=operation)

    def synchronize_tables(self, *names):
        self._call("synchronize_tables", names)

    def commit(self):
        self._call("commit")

    def rollback(self):
        self._call("rollback")

    def insert(self, table, key, value):
        return self._call("insert", table, _encode(key), None if value is None else _encode(value))

    def select(self, table, key, *, value_type=bytes):
        exists, value = self._call("select", table, _encode(key))
        return Row(exists, _decode(value, value_type))

    def remove_key(self, table, key):
        return self._call("remove_key", table, _encode(key))

    def select_many(
        self,
        table: str,
        keys: Iterable[bytes | str | int],
        *,
        value_type: type = bytes,
    ) -> list[Row]:
        """Read a finite, single-type key batch in order with one native job.

        Duplicates and missing rows keep their positions. The batch is materialized
        in memory. An invalid key or undecodable value reports a zero-based position.
        """
        op = "select_many"
        self._check(op)
        if isinstance(keys, (bytes, str)) or not _codec(value_type):
            raise DBreezeError("InvalidParameter", op)
        try:
            iterator = iter(keys)
        except TypeError as exc:
            raise DBreezeError("InvalidParameter", op, "expected an iterable of keys") from exc
        encoded = []
        kind = None
        for i, key in enumerate(iterator):
            if kind is None:
                kind = type(key)
            if type(key) is not kind:
                raise DBreezeError("InvalidParameter", op, f"mixed key types at position {i}")
            try:
                encoded.append(_encode(key))
            except (DBreezeError, UnicodeError) as exc:
                raise DBreezeError("InvalidParameter", op, f"invalid key at position {i}") from exc
        if not encoded:
            return []
        rows = self._call(op, table, encoded)
        result = []
        for i, (exists, value) in enumerate(rows):
            try:
                result.append(Row(exists, _decode(value, value_type)))
            except (DBreezeError, UnicodeError) as exc:
                raise DBreezeError(
                    "InvalidParameter", op, f"cannot decode value at position {i}"
                ) from exc
        return result

    def scan(
        self,
        table: str,
        *,
        key_type: type = bytes,
        value_type: type = bytes,
        backward: bool = False,
        limit: int = 1000,
        start: bytes | str | int | None = None,
        inclusive: bool = True,
        stop: bytes | str | int | None = None,
        stop_inclusive: bool = False,
        prefix: bytes | str | None = None,
    ) -> list[tuple[bytes | str | int, bytes | str | int | None]]:
        """Read a page in traversal order from start (included) to stop (excluded).

        A str or bytes prefix intersects the range. An empty prefix matches nothing.
        For the next page, set start to the last key and inclusive=False.
        """
        self._check("scan")
        if prefix is not None and type(prefix) not in (bytes, str):
            raise DBreezeError("InvalidParameter", "scan", "expected a bytes or str prefix")
        bounds = [type(k) for k in (start, stop, prefix) if k is not None]
        if any(kind is not bounds[0] for kind in bounds):
            raise DBreezeError("InvalidParameter", "scan", "bounds must have the same type")
        try:
            limits = (
                None if start is None else (_encode(start), inclusive),
                None if stop is None else (_encode(stop), stop_inclusive),
                None if prefix is None else _encode(prefix),
            )
        except (DBreezeError, UnicodeError) as exc:
            raise DBreezeError("InvalidParameter", "scan", "invalid bound") from exc
        values = self._call("scan", table, backward, limit, limits)
        try:
            return [(_decode(key, key_type), _decode(value, value_type)) for key, value in values]
        except (DBreezeError, UnicodeError) as exc:
            if stop is None and prefix is None:
                raise
            raise DBreezeError("InvalidParameter", "scan", "cannot decode page") from exc

    def _search(self, op, table, data=None):
        payload = _invoke(_json, data, operation=op)
        return json.loads(self._call("dispatch", op, table, payload, operation=op))

    def text_bm25_create(self, table, schema):
        """Create once and commit. A matching repeat validates the stored profile.

        The empty schema selects Unicode1. For application analysis choose
        PretokenizedV1 and use fields on writes and tokens on queries.
        """
        self._search("create", table, schema)

    def text_bm25_insert(self, table, document, *, deferred_indexing=False):
        self.text_bm25_insert_batch(table, [document], deferred_indexing=deferred_indexing)

    def text_bm25_insert_batch(self, table, documents, *, deferred_indexing=False):
        self._search("put_deferred" if deferred_indexing else "put", table, list(documents))

    def text_bm25_remove(self, table, doc_id, *, deferred_indexing=False):
        self.text_bm25_remove_batch(table, [doc_id], deferred_indexing=deferred_indexing)

    def text_bm25_remove_batch(self, table, ids, *, deferred_indexing=False):
        self._search("delete_deferred" if deferred_indexing else "delete", table, list(ids))

    def text_bm25_pending(self, table):
        return self._search("pending", table)

    def text_bm25_verify_summary(self, table):
        return self._search("summary", table)

    def text_bm25_stats(self, table):
        return self._search("stats", table)

    def text_bm25_verify(self, table):
        return self._search("verify", table)

    def text_bm25_rebuild(self, table, graph_table=None):
        self._search("rebuild", table, graph_table)

    def text_bm25_compact(self, table):
        return self._search("compact", table)

    def _rank(self, op, table, queries, token, operation):
        self._check(operation)
        if token is not None:
            if not isinstance(token, CancellationToken):
                raise DBreezeError("InvalidParameter", operation, "expected CancellationToken")
            if token.is_cancelled:
                raise DBreezeError("Cancelled", operation)
        batch = list(queries)
        for query in batch:
            if isinstance(query, dict) and "cancel_token" in query:
                raise DBreezeError(
                    "InvalidParameter", operation, "pass cancel_token outside the batch"
                )
        # Preserve the short operation names of legacy request and engine errors.
        payload = _invoke(_json, batch, operation=op)
        result = self._call("search", op, table, payload, token, operation=op)
        if result is None:
            raise DBreezeError("Cancelled", operation)
        return json.loads(result)

    def text_bm25_search(
        self, table: str, *, cancel_token: CancellationToken | None = None, **query
    ) -> dict:
        """Rank documents by BM25 or BM25F. An optional token requests cooperative cancellation."""
        return self._rank("text", table, [query], cancel_token, "text_bm25_search")[0]

    def text_bm25_search_batch(
        self, table: str, queries: Iterable[dict], *, cancel_token: CancellationToken | None = None
    ) -> list[dict]:
        """Run queries in order. Cancellation raises Cancelled without partial results."""
        return self._rank("text", table, queries, cancel_token, "text_bm25_search_batch")

    def text_vector_search(
        self, table: str, *, cancel_token: CancellationToken | None = None, **query
    ) -> dict:
        """Rank documents by vector similarity. An optional token requests cooperative cancellation."""
        return self._rank("vector", table, [query], cancel_token, "text_vector_search")[0]

    def text_vector_search_batch(
        self, table: str, queries: Iterable[dict], *, cancel_token: CancellationToken | None = None
    ) -> list[dict]:
        """Run queries in order. Cancellation raises Cancelled without partial results."""
        return self._rank("vector", table, queries, cancel_token, "text_vector_search_batch")

    def text_hybrid_rrf_search(
        self, table: str, *, cancel_token: CancellationToken | None = None, **query
    ) -> dict:
        """Combine text and vector rankings by reciprocal rank fusion. An optional token requests cooperative cancellation."""
        return self._rank("hybrid", table, [query], cancel_token, "text_hybrid_rrf_search")[0]

    def text_hybrid_rrf_search_batch(
        self, table: str, queries: Iterable[dict], *, cancel_token: CancellationToken | None = None
    ) -> list[dict]:
        """Run queries in order. Cancellation raises Cancelled without partial results."""
        return self._rank("hybrid", table, queries, cancel_token, "text_hybrid_rrf_search_batch")
