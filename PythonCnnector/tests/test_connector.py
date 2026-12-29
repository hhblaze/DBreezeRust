"""Public API acceptance tests for DBreeze Python vNext.

Run with a standard GIL-enabled CPython and an installed wheel:
    python -B -m unittest -v test_connector
Compatibility tests also run on 0.118.0. No external files or services.
Deterministic worker failures and mid-operation barriers belong in native tests.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path
import tempfile
import unittest

import dbreeze
from dbreeze import Engine, DBreezeError, Row


class ApiCase(unittest.TestCase):
    def setUp(self):
        self.db = Engine.open()
        self.addCleanup(self.db.close)

    @contextmanager
    def error(self, code, operation=None):
        with self.assertRaises(DBreezeError) as caught:
            yield
        self.assertEqual(caught.exception.code, code)
        if operation:
            self.assertEqual(caught.exception.operation, operation)

    def put(self, table, pairs):
        with self.db.transaction() as tx:
            for k, v in pairs:
                tx.insert(table, k, v)
            tx.commit()

    def create_index(self):
        with self.db.transaction() as tx:
            tx.text_bm25_create("idx", {"dimension": 2, "space": "unit"})
            tx.text_bm25_insert_batch("idx", [
                {"id": 1, "text": {"body": "apple"}, "vector": [1.0, 0.0], "space": "unit"},
                {"id": 2, "text": {"body": "pear"}, "vector": [0.0, 1.0], "space": "unit"}
            ])
            tx.commit()


class Compatibility(ApiCase):
    def test_select_and_existing_scan(self):
        self.put("kv", [(3, None), (5, b""), (7, b"seven")])
        with self.db.transaction() as tx:
            self.assertEqual(tx.select("kv", 3), Row(True, None))
            self.assertEqual(tx.select("kv", 4), Row(False, None))
            self.assertEqual(tx.scan("kv", key_type=int, backward=True, start=7, inclusive=False),
                             [(5, b""), (3, None)])
            self.assertEqual(tx.scan("kv", limit=0), [])

    def test_three_search_channels(self):
        self.create_index()
        with self.db.transaction() as tx:
            q = dict(text="apple", space="unit", vector=[1.0, 0.0], limit=1)
            for name in SEARCH:
                self.assertEqual(getattr(tx, name)("idx", **q)["items"][0]["id"], 1)
                self.assertEqual(getattr(tx, name + "_batch")("idx", [q, q])[1]["items"][0]["id"], 1)


SEARCH = ("text_bm25_search", "text_vector_search", "text_hybrid_rrf_search")


class Indexing(ApiCase):
    def test_idle_wait_and_resume(self):
        self.assertEqual(self.db.pending_index_tasks(), 0)
        self.db.wait_for_text_indexing()
        self.assertIsNone(self.db.resume_text_indexing())
        self.assertIsNone(self.db.resume_text_indexing())
        self.db.wait_for_text_indexing()
        self.assertEqual(self.db.pending_index_tasks(), 0)

    def test_wait_covers_both_indexes(self):
        names = ("first", "second")
        with self.db.transaction() as tx:
            tx.synchronize_tables(*names)
            for name in names:
                tx.text_bm25_create(name, {})
            tx.commit()
        with self.db.transaction() as tx:
            tx.synchronize_tables(*names)
            for i, name in enumerate(names, 1):
                tx.text_bm25_insert(name, {"id": i, "text": {"body": name}},
                                    deferred_indexing=True)
            tx.commit()
        self.db.wait_for_text_indexing()
        self.assertEqual(self.db.pending_index_tasks(), 0)
        with self.db.transaction() as tx:
            for i, name in enumerate(names, 1):
                self.assertEqual(tx.text_bm25_pending(name), 0)
                hits = tx.text_bm25_search(name, text=name)["items"]
                self.assertEqual([hit["id"] for hit in hits], [i])

    def test_commit_does_not_close_transaction(self):
        with self.db.transaction() as tx:
            tx.text_bm25_create("idx", {})
            tx.commit()
            for op in ("wait_for_text_indexing", "resume_text_indexing"):
                with self.subTest(op=op), self.error("ActiveTransaction", op):
                    getattr(self.db, op)()
        self.db.wait_for_text_indexing()

    def test_deferred_disk_reopen(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "db"
            with Engine.open(path) as db:
                with db.transaction() as tx:
                    tx.text_bm25_create("idx", {})
                    tx.commit()
                with db.transaction() as tx:
                    tx.text_bm25_insert_batch("idx", [
                        {"id": i, "text": {"body": f"token{i}"}}
                        for i in range(24)
                    ], deferred_indexing=True)
                    tx.commit()
                # A fast worker may already be done. Never require a transient count.
                db.wait_for_text_indexing()
                self.assertEqual(db.pending_index_tasks(), 0)
            with Engine.open(path) as db:
                with db.transaction() as tx:
                    self.assertEqual(tx.text_bm25_pending("idx"), 0)
                    self.assertEqual(tx.text_bm25_verify_summary("idx")["count"], 24)
                    self.assertEqual(tx.text_bm25_search("idx", text="token2")["items"][0]["id"], 2)

    def test_closed_engine(self):
        db = Engine.open()
        db.close()
        for op in ("pending_index_tasks", "wait_for_text_indexing", "resume_text_indexing"):
            with self.subTest(op=op), self.error("Closed", op):
                getattr(db, op)()


class Cancellation(ApiCase):
    def test_cancel_from_another_thread(self):
        self.create_index()
        token = dbreeze.CancellationToken()
        self.assertFalse(token.is_cancelled)
        with self.db.transaction() as tx, ThreadPoolExecutor(max_workers=1) as pool:
            self.assertIsNone(pool.submit(token.cancel).result(timeout=5))
            self.assertIsNone(token.cancel())
            self.assertTrue(token.is_cancelled)
            q = dict(text="apple", vector=[1.0, 0.0], space="unit", limit=1)
            for name in SEARCH:
                with self.subTest(op=name), self.error("Cancelled", name):
                    getattr(tx, name)("idx", cancel_token=token, **q)
                with self.subTest(op=name + "_batch"), self.error("Cancelled", name + "_batch"):
                    getattr(tx, name + "_batch")("idx", [q, q], cancel_token=token)
                self.assertEqual(getattr(tx, name)("idx", cancel_token=dbreeze.CancellationToken(),
                                                   **q)["items"][0]["id"], 1)

    def test_transaction_still_thread_bound(self):
        self.create_index()
        with self.db.transaction() as tx, ThreadPoolExecutor(max_workers=1) as pool:
            with self.error("WrongThread"):
                pool.submit(tx.text_bm25_search, "idx", text="apple").result(timeout=5)
            self.assertEqual(tx.text_bm25_search("idx", text="pear")["items"][0]["id"], 2)


class MultiRead(ApiCase):
    def test_rows_in_request_order(self):
        self.put("kv", [(3, None), (5, b""), (7, b"seven")])
        keys = [7, 4, 3, 7, 5]
        with self.db.transaction() as tx:
            rows = tx.select_many("kv", (k for k in keys))
            self.assertEqual(rows, [Row(True,b"seven"),Row(False,None),Row(True,None),
                                    Row(True,b"seven"),Row(True,b"")])
            self.assertTrue(all(isinstance(row, Row) for row in rows))
            self.assertEqual(tx.select_many("kv", []), [])

    def test_types_and_uncommitted_writes(self):
        keys = [-(1 << 63), 0, (1 << 63)-1]
        self.put("ints", zip(keys, reversed(keys)))
        self.put("names", [("café", "кофе"), ("空", "")])
        self.put("binary", [(b"\x00\xff", b"v")])
        with self.db.transaction() as tx:
            for table, wanted, kind in [
                ("ints", keys, int), ("names", ["空", "café", "x"], str), ("binary",[b"\x00\xff"],bytes)
            ]:
                self.assertEqual(tx.select_many(table, wanted, value_type=kind),
                                 [tx.select(table,k,value_type=kind) for k in wanted])
            tx.insert("ints", 4, 50)
            self.assertEqual(tx.select_many("ints", [4], value_type=int), [Row(True,50)])
            tx.rollback()
        with self.db.transaction() as tx:
            self.assertEqual(tx.select_many("ints", [4], value_type=int), [Row(False, None)])

    def test_invalid_keys(self):
        with self.db.transaction() as tx:
            for keys in ["abc", b"abc", [1,True], [None], [1<<63], [1,"1"]]:
                with self.subTest(keys=keys), self.error("InvalidParameter", "select_many"):
                    tx.select_many("kv", keys)


class Ranges(ApiCase):
    def test_all_boundaries(self):
        self.put("n", [(i, i) for i in range(-2, 4)])
        with self.db.transaction() as tx:
            for backward in [False, True]:
                seq = list(range(-2,4))[::(-1 if backward else 1)]
                for a in [None,-3,-1,0,2,4]:
                    for b in [None,-3,-1,0,2,4]:
                        for lo in [False,True]:
                            for hi in [False,True]:
                                sign = -1 if backward else 1
                                want = [(x,x) for x in seq
                                        if (a is None or sign*(x-a)>0 or (lo and x==a))
                                        and (b is None or sign*(x-b)<0 or (hi and x==b))]
                                got = tx.scan("n",key_type=int,value_type=int,backward=backward,
                                              start=a,stop=b,inclusive=lo,stop_inclusive=hi)
                                self.assertEqual(got,want,(backward,a,b,lo,hi))
            self.assertEqual(tx.scan("n",key_type=int,value_type=int,start=0,stop=2),[(0,0),(1,1)])

    def test_prefix_and_pages(self):
        names = ["a","ab","ab1","ab2","ab3","ac","альфа","ёж"]
        self.put("s", [(k,k) for k in names])
        with self.db.transaction() as tx:
            def scan(**opts):
                return [k for k,v in tx.scan("s",key_type=str,value_type=str,**opts)]
            self.assertEqual(scan(prefix=""),[])
            self.assertEqual(scan(prefix="ё"),["ёж"])
            self.assertEqual(scan(prefix="ab",start="a",stop="z"),["ab","ab1","ab2","ab3"])
            self.assertEqual(scan(prefix="ab",start="ac"),[])
            self.assertEqual(scan(prefix="ab",backward=True,start="zz",stop="a"),["ab3","ab2","ab1","ab"])
            self.assertEqual(scan(prefix="ab",backward=True,start="ab2",stop="ab"),["ab2","ab1"])
            for rev in [False,True]:
                expected = ["ab","ab1","ab2","ab3"][::(-1 if rev else 1)]
                first = scan(prefix="ab",backward=rev,limit=2)
                self.assertEqual(first,expected[:2])
                second = scan(prefix="ab",backward=rev,start=first[-1],inclusive=False,limit=2)
                self.assertEqual(first+second,expected)

    def test_binary_prefix(self):
        keys = [b"a\x00", b"a\xff", b"a\xff\x00", b"b", b"\xff", b"\xff\x00", b"\xff\xff"]
        self.put("bin", [(k,None) for k in keys])
        with self.db.transaction() as tx:
            for p in (b"a\x00", b"a\xff", b"\xff", b"\xff\xff", b"no"):
                for rev in (False,True):
                    want = [(k,None) for k in keys if k.startswith(p)][::(-1 if rev else 1)]
                    self.assertEqual(tx.scan("bin",prefix=p,backward=rev),want)
            self.assertEqual(tx.scan("bin",prefix=b""),[])
            self.assertEqual(tx.scan("bin",prefix=b"a",limit=0),[])
            for params in ({"prefix":42},{"prefix":"abc","start":b"abc"},{"prefix":b"a","stop":1}):
                with self.subTest(params=params), self.error("InvalidParameter","scan"):
                    tx.scan("bin",**params)


if __name__ == "__main__":
    unittest.main(verbosity=2)
