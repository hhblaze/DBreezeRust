"""Run against the wheel, from outside the Python source tree."""

import os
import tempfile
import time
import unittest
from array import array
from concurrent.futures import ThreadPoolExecutor

import dbreeze


class ConnectorTests(unittest.TestCase):
    def test_api_contract(self):
        from pathlib import Path
        with tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as folder:
            with dbreeze.Engine.open(Path(folder), bm25_sort_buffer_size=4096) as engine:
                with engine.transaction() as tx:
                    self.assertFalse(tx.insert("cities", -2**63, 1))
                    self.assertTrue(tx.insert("cities", -2**63, 2))
                    self.assertFalse(tx.remove_key("cities", 0))
                    self.assertFalse(tx.insert("cities", 2**63 - 1, None))
                    tx.commit()
                with engine.transaction() as tx:
                    self.assertEqual(tx.scan("cities", key_type=int, value_type=int),
                                     [(-2**63, 2), (2**63 - 1, None)])
                    self.assertEqual(tx.scan("cities", limit=0), [])
            with self.assertRaisesRegex(dbreeze.DBreezeError, "Closed"):
                engine.transaction()
        with self.assertRaises(dbreeze.DBreezeError) as error:
            dbreeze.tokenize(None)
        self.assertEqual(error.exception.operation, "tokenize")
        with self.assertRaises(dbreeze.DBreezeError) as error:
            dbreeze.fuse_rrf([], c=0)
        self.assertEqual(error.exception.operation, "fuse_rrf")

    def test_ranked_batches_and_maintenance(self):
        with dbreeze.Engine() as db:
            with db.transaction() as tx:
                tx.text_bm25_create("s", {
                    "analyzer": "PretokenizedV1", "dimension": 2, "space": "demo",
                    "fields": [{"name": "title", "weight": 4.0}, {"name": "body"}],
                })
                tx.commit()
            with db.transaction() as tx:
                tx.text_bm25_insert_batch("s", [
                    {"id": 1, "fields": {"title": ["abc"]}, "vector": [0, 1], "space": "demo"},
                    {"id": 2, "fields": {"body": ["abc"]}, "vector": [1, 0], "space": "demo"},
                ])
                tx.commit()
            with db.transaction() as tx:
                query = {"tokens": ["abc"], "vector": [1, 0], "space": "demo",
                         "text_weight": 2.0, "explain": True}
                for method, first in ((tx.text_bm25_search, 1), (tx.text_vector_search, 2),
                                      (tx.text_hybrid_rrf_search, 1)):
                    result = method("s", **query)
                    self.assertEqual(result["items"][0]["id"], first)
                    batch = getattr(tx, method.__name__ + "_batch")
                    self.assertEqual(batch("s", (query for _ in range(2))), [result, result])
                self.assertEqual(tx.text_bm25_stats("s")["count"], 2)
                self.assertEqual(tx.text_bm25_verify("s")["count"], 2)
            with db.transaction() as tx:
                tx.synchronize_tables("s", "graph")
                tx.text_bm25_rebuild("s", graph_table="graph")
                tx.commit()
            with db.transaction() as tx:
                result = tx.text_vector_search("s", vector=[1, 0], space="demo", hnsw=True)
                self.assertEqual(result["items"][0]["id"], 2)
                tx.text_bm25_remove_batch("s", [1, 2])
                tx.commit()
            with db.transaction() as tx:
                self.assertIsInstance(tx.text_bm25_compact("s"), int)
                tx.commit()
                self.assertEqual(tx.text_bm25_verify_summary("s")["count"], 0)
        hits = dbreeze.fuse_rrf([{"ids": [2, 1]}, {"ids": [1]}], allowed=[1])
        self.assertEqual([hit["id"] for hit in hits], [1])

    def test_unicode_and_index_lifetime(self):
        self.assertEqual(
            dbreeze.tokenize("MÜNCHEN Straße STRASSE Café Cafe\u0301 Ёлка Київ 東京 한 𝟡"),
            ["münchen", "strasse", "strasse", "café", "café", "ёлка", "київ", "東京", "한", "𝟡"],
        )
        with dbreeze.Engine() as db:
            with db.transaction() as tx:
                tx.text_bm25_create("de", {})
                tx.commit()
            with db.transaction() as tx:
                tx.text_bm25_insert("de", {"id": 1, "text": {"body": "München Straße"}})
                tx.text_bm25_insert("de", {"id": 2, "text": {"body": "M"}})
                tx.commit()
            with db.transaction() as tx:
                before = tx.text_bm25_verify_summary("de")
                tx.text_bm25_create("de", {"analyzer": "Unicode1"})
                tx.commit()
                self.assertEqual(before, tx.text_bm25_verify_summary("de"))
                for word in ("MU\u0308NCHEN", "STRASSE"):
                    hits = tx.text_bm25_search("de", text=word)["items"]
                    self.assertEqual([x["id"] for x in hits], [1])
            with self.assertRaisesRegex(dbreeze.DBreezeError, "SchemaMismatch"), db.transaction() as tx:
                tx.text_bm25_create("de", {"analyzer": "PretokenizedV1"})

    def test_float_buffer_and_invalid_input(self):
        with dbreeze.Engine() as engine, engine.transaction() as tx:
            tx.text_bm25_create("s", {"dimension": 2, "space": "test", "single_precision": True})
            v = array("f", [3, 4])
            tx.text_bm25_insert("s", {"id": 0, "vector": v, "space": "test"})
            tx.commit()
            v[0] = 0
            hit = tx.text_vector_search("s", vector=memoryview(array("d", [1, 0])), space="test")
            self.assertAlmostEqual(hit["items"][0]["score"], 0.6)
            for wrong in [[float("nan"), 1], [1], [0, 0], memoryview(array("i", [3, 4]))]:
                with self.assertRaisesRegex(dbreeze.DBreezeError, "InvalidParameter"):
                    tx.text_vector_search("s", vector=wrong, space="test")

    def test_sort_buffer(self):
        for size in (0, -1):
            with self.assertRaisesRegex(dbreeze.DBreezeError, "InvalidParameter"):
                dbreeze.Engine(bm25_sort_buffer_size=size)
        with (
            tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as folder,
            dbreeze.Engine.open(folder, bm25_sort_buffer_size=1024) as db,
        ):
            with db.transaction() as tx:
                tx.text_bm25_create("s", {})
                tx.text_bm25_insert_batch("s", [{"id": i, "text": {"body": "word"}} for i in range(32)])
                # Windows deletes on close. Unix unlinks each run immediately after opening it.
                visible = any(f.startswith(".dbreeze-bm25-") for f in os.listdir(folder))
                self.assertEqual(visible, os.name == "nt")
                tx.commit()
            self.assertFalse(any(f.startswith(".dbreeze-bm25-") for f in os.listdir(folder)))
            with db.transaction() as tx:
                result = tx.text_bm25_search("s", text="word", limit=32)
                self.assertCountEqual([item["id"] for item in result["items"]], range(32))
                self.assertEqual(tx.text_bm25_verify("s")["df"], {"word": 32})

    def test_deferred_indexing(self):
        with dbreeze.Engine() as engine:
            def drain(count):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    with engine.transaction() as tx:
                        if not tx.text_bm25_pending("s"):
                            summary = tx.text_bm25_verify_summary("s")
                            self.assertEqual(summary["count"], count)
                            self.assertEqual(summary["terms"], count)
                            return
                    time.sleep(0.01)
                self.fail("BM25 worker timeout")

            with engine.transaction() as tx:
                tx.text_bm25_create("s", {})
                tx.text_bm25_insert("s", {"id": 8, "text": {"body": "word"}}, deferred_indexing=True)
                self.assertEqual(tx.text_bm25_pending("s"), 1)
                tx.commit()
            drain(1)
            with engine.transaction() as tx:
                tx.text_bm25_remove("s", 8, deferred_indexing=True)
                tx.commit()
            drain(0)

    def test_tables(self):
        with tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as folder:
            with dbreeze.Engine.open(folder) as engine:
                with engine.transaction() as tx:
                    for key, value in [(-8, b"old"), (0, None), (1, b""), (2, "пример"), (3, -120)]:
                        tx.insert("t", key, value)
                    tx.commit()
                    self.assertEqual(tx.select("t", 0), (True, None))
                    self.assertEqual(tx.select("t", 1), (True, b""))
                    self.assertEqual(tx.select("t", 2, value_type=str), (True, "пример"))
                    self.assertEqual(tx.select("t", 3, value_type=int), (True, -120))
                    self.assertEqual(tx.select("t", 4), (False, None))
                    page = tx.scan(
                        "t", key_type=int, backward=True, limit=2, start=1, inclusive=False
                    )
                    self.assertEqual(page, [(0, None), (-8, b"old")])
                    self.assertTrue(tx.remove_key("t", -8))
                    tx.rollback()
                    self.assertTrue(tx.select("t", -8).exists)
                    with self.assertRaises(dbreeze.DBreezeError):
                        tx.insert("t", 1 << 64, b"a")
                with self.assertRaisesRegex(dbreeze.DBreezeError, "Closed"):
                    tx.commit()
                with self.assertRaisesRegex(ValueError, "cancel"), engine.transaction() as tx:
                    tx.insert("t", -8, b"wrong")
                    raise ValueError("cancel")
            with dbreeze.Engine.open(folder) as engine, engine.transaction() as tx:
                self.assertEqual(tx.select("t", -8).value, b"old")

    def test_ownership_and_batch(self):
        with dbreeze.Engine.open() as engine, ThreadPoolExecutor(max_workers=4) as pool:
            with engine.transaction() as tx:
                tx.synchronize_tables("source", "index")
                tx.insert("source", 1, "abc")
                tx.text_bm25_create("index", {})
                tx.text_bm25_insert("index", {"id": 1, "text": {"body": "abc GF"}})
                tx.commit()
                with self.assertRaisesRegex(dbreeze.DBreezeError, "WrongThread"):
                    pool.submit(tx.text_bm25_stats, "index").result(5)
                with self.assertRaisesRegex(dbreeze.DBreezeError, "ActiveTransaction"):
                    engine.transaction()
                with self.assertRaisesRegex(dbreeze.DBreezeError, "ActiveTransaction"):
                    engine.close()

            def read(_):
                with engine.transaction() as reader:
                    return [
                        len(r["items"])
                        for r in reader.text_bm25_search_batch(
                            "index", [{"text": "gf"}, {"text": "absent"}]
                        )
                    ]

            self.assertEqual(list(pool.map(read, range(16))), [[1, 0]] * 16)


if __name__ == "__main__":
    unittest.main()
