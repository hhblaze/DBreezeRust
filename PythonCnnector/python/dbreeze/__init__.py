"""DBreezeRust. Write operations are committed only by an explicit commit()."""

import json
from threading import get_ident, local
from typing import NamedTuple
from weakref import ref

from . import _native

__all__ = ["DBreezeError", "Engine", "Row", "Transaction", "fuse_rrf", "tokenize"]


class DBreezeError(Exception):
    def __init__(self, code, operation, detail=""):
        self.code = code
        self.operation = operation
        super().__init__(f"{operation}: {code}" + (f" ({detail})" if detail else ""))


def _invoke(fn, *args, operation=None):
    try:
        return fn(*args)
    except (ValueError, RuntimeError, OSError, TypeError, OverflowError) as exc:
        known = {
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

    def transaction(self):
        active = getattr(self._local, "active", None)
        if active is not None and active() is not None:
            raise DBreezeError("ActiveTransaction", "transaction")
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
            _invoke(self._session.close)
            self._session = None
            self._engine._local.active = None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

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

    def scan(
        self,
        table,
        *,
        key_type=bytes,
        value_type=bytes,
        backward=False,
        limit=1000,
        start=None,
        inclusive=True,
    ):
        """Read a bounded page. Continue with start=last_key and inclusive=False."""
        values = self._call(
            "scan", table, backward, limit, None if start is None else _encode(start), inclusive
        )
        return [(_decode(key, key_type), _decode(value, value_type)) for key, value in values]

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

    def text_bm25_search(self, table, **query):
        return self.text_bm25_search_batch(table, [query])[0]

    def text_bm25_search_batch(self, table, queries):
        return self._search("text", table, list(queries))

    def text_vector_search(self, table, **query):
        return self.text_vector_search_batch(table, [query])[0]

    def text_vector_search_batch(self, table, queries):
        return self._search("vector", table, list(queries))

    def text_hybrid_rrf_search(self, table, **query):
        return self.text_hybrid_rrf_search_batch(table, [query])[0]

    def text_hybrid_rrf_search_batch(self, table, queries):
        return self._search("hybrid", table, list(queries))
