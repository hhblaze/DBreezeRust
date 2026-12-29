"""Private barrier and fault cases. Invoked only by check_native.py."""

import sys
import tempfile
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

sys.path.insert(0, sys.argv.pop(1))
from dbreeze import CancellationToken, DBreezeError, Engine, _native

assert Path(_native.__file__).resolve().is_relative_to(Path(sys.path[0]).resolve())


@contextmanager
def gate(point, first=1, count=1, fail=False):
    _native._arm(point, first, count, fail)
    try:
        yield
    finally:
        _native._release()


def reached(name, count=1):
    assert _native._seen(name, count) >= count, f"never reached {name}"


def queue(db, *, wabi=False, names=("a",)):
    with db.transaction() as tx:
        tx.synchronize_tables(*names, *(["wabi"] if wabi else []))
        for name in names:
            tx.text_bm25_create(name, {})
            tx.text_bm25_insert_batch(
                name,
                [{"id": i, "text": {"body": "brass"}} for i in range(5)],
                deferred_indexing=True,
            )
        if wabi:
            tx._session._wabi()
        tx.commit()


def catalog(db):
    with db.transaction() as tx:
        tx.text_bm25_create("s", {"dimension": 2, "space": "d"})
        tx.text_bm25_insert_batch(
            "s",
            [
                {"id": i, "text": {"body": "red green"}, "space": "d", "vector": [1.0, i / 1024]}
                for i in range(1024)
            ],
        )
        tx.commit()
    with db.transaction() as tx:
        tx.synchronize_tables("s", "g")
        tx.text_bm25_rebuild("s", "g")
        tx.commit()


class NativeCases(unittest.TestCase):
    def test_wait_and_concurrent_close(self):
        with Engine() as db, ThreadPoolExecutor(2) as pool:
            with gate("started"):
                queue(db)
                reached("started")
                waiting = pool.submit(db.wait_for_text_indexing)
                reached("wait")
                for _ in range(3):
                    seen = _native._seen("woken", 0)
                    db._native._pulse()
                    reached("woken", seen + 1)
                    self.assertFalse(waiting.done())
                self.assertFalse(waiting.done())
                self.assertEqual(pool.submit(db.pending_index_tasks).result(5), 1)
                with self.assertRaisesRegex(DBreezeError, "Busy"):
                    db.close()
                self.assertFalse(waiting.done())
            self.assertIs(waiting.result(10), True)
            self.assertEqual(db.pending_index_tasks(), 0)
            for _ in range(50):
                self.assertTrue(db.wait_for_text_indexing())
            self.assertEqual(_native._seen("started", 0), 1)

    def test_failure_retention_and_repeat_resume(self):
        with Engine() as db, ThreadPoolExecutor(1) as pool:
            with gate("drain", fail=True):
                queue(db)
                reached("drain")
            for _ in range(2):
                with self.assertRaisesRegex(DBreezeError, "IndexingFailed.*test indexing failure"):
                    db.wait_for_text_indexing()
            self.assertEqual(db.pending_index_tasks(), 1)
            with gate("drain"):
                db.resume_text_indexing()
                reached("drain")
                db.resume_text_indexing()
                retry = pool.submit(db.wait_for_text_indexing)
                reached("wait")
                self.assertFalse(retry.done())
            self.assertTrue(retry.result(10))
            self.assertEqual(db.pending_index_tasks(), 0)
            self.assertEqual(_native._seen("drain", 0), 1)
            with db.transaction() as tx:
                self.assertEqual(tx.text_bm25_verify("a")["df"], {"brass": 5})

    def test_persistent_failure_on_disk(self):
        with tempfile.TemporaryDirectory(dir=".") as path:
            with Engine(path) as db, ThreadPoolExecutor(1) as pool:
                for attempt in range(2):
                    with gate("drain", fail=True):
                        if attempt == 0:
                            queue(db)
                        else:
                            db.resume_text_indexing()
                        reached("drain")
                        waiter = pool.submit(db.wait_for_text_indexing)
                        reached("wait")
                        self.assertFalse(waiter.done())
                    with self.assertRaisesRegex(
                        DBreezeError, "IndexingFailed.*test indexing failure"
                    ):
                        waiter.result(10)
                    self.assertEqual(db.pending_index_tasks(), 1)
                    with db.transaction() as tx:
                        self.assertEqual(tx.text_bm25_pending("a"), 5)
                        self.assertFalse(tx.text_bm25_search("a", text="brass")["items"])
                with gate("drain"):
                    db.resume_text_indexing()
                    reached("drain")
                    db.resume_text_indexing()
                db.wait_for_text_indexing()
                self.assertEqual(_native._seen("drain", 0), 1)
                self.assertEqual(db.pending_index_tasks(), 0)
                with db.transaction() as tx:
                    self.assertEqual(tx.text_bm25_stats("a")["df"], {"brass": 5})
            with Engine(path) as db:
                db.wait_for_text_indexing()
                with db.transaction() as tx:
                    self.assertEqual(tx.text_bm25_verify("a")["df"], {"brass": 5})
                    hits = tx.text_bm25_search("a", text="brass")["items"]
                    self.assertCountEqual([row["id"] for row in hits], range(5))

    def test_queue_records_and_ids(self):
        for wabi, names in [(True, ()), (False, ("a", "b")), (True, ("a", "b"))]:
            with self.subTest(wabi=wabi, names=names), Engine() as db:
                with gate("started"):
                    queue(db, wabi=wabi, names=names)
                    reached("started")
                    self.assertEqual(db.pending_index_tasks(), len(names) + int(wabi))
                    with db.transaction() as tx:
                        for name in names:
                            self.assertEqual(tx.text_bm25_pending(name), 5)
                db.wait_for_text_indexing()
                self.assertEqual(db.pending_index_tasks(), 0)
                with db.transaction() as tx:
                    for name in names:
                        self.assertEqual(tx.text_bm25_verify(name)["df"], {"brass": 5})

    def test_dispatch_counts(self):
        with Engine() as db, db.transaction() as tx:
            for i in range(1000):
                tx.insert("t", f"k{i:04}", i)
            tx.commit()
            with gate("none"):
                self.assertEqual(tx.select_many("t", []), [])
                self.assertEqual(_native._seen("job", 0), 0)
                self.assertEqual(len(tx.select_many("t", ["k0000"] * 10000)), 10000)
                self.assertEqual(_native._seen("job", 0), 1)
            with gate("none"):
                for options in ({"start": "k0900"}, {"backward": True}, {"prefix": "k05"}):
                    self.assertEqual(len(tx.scan("t", limit=3, **options)), 3)
                self.assertEqual(tx.scan("t", start="z", stop="a"), [])
                self.assertEqual(_native._seen("scan_row", 0), 9)

    def test_failed_worker(self):
        with Engine() as db:
            tx = db.transaction()
            with self.assertRaisesRegex(RuntimeError, "WorkerFailed"):
                tx._session._fail_worker()
            with self.assertRaisesRegex(DBreezeError, "WorkerFailed"):
                tx.select("s", 1)
            with self.assertRaisesRegex(DBreezeError, "WorkerFailed"):
                tx.close()
            with db.transaction() as tx:
                self.assertFalse(tx.select("s", 1).exists)

    def test_checkpoint_latency(self):
        # The request is already in its target stage when the other thread cancels it.
        q = {"text": "red", "vector": [1, 0], "space": "d", "explain": True}
        with Engine() as db, ThreadPoolExecutor(1) as pool:
            catalog(db)

            def reader(method, token, options):
                with db.transaction() as tx:
                    try:
                        getattr(tx, method)("s", **q, **options, cancel_token=token)
                    except DBreezeError as exc:
                        end = time.perf_counter_ns()
                        self.assertEqual(exc.code, "Cancelled")
                        return end
                    self.fail("expected cancellation")

            for point, method, options in [
                ("block", "text_bm25_search", {}),
                ("exact", "text_vector_search", {}),
                ("hnsw", "text_vector_search", {"hnsw": True}),
                ("hybrid", "text_hybrid_rrf_search", {}),
                ("explain", "text_bm25_search", {}),
                ("fusion", "text_hybrid_rrf_search", {}),
            ]:
                samples = []
                for _ in range(21):
                    token = CancellationToken()
                    with gate(point):
                        future = pool.submit(reader, method, token, options)
                        reached(point)
                        start = time.perf_counter_ns()
                        token.cancel()
                    samples.append(future.result(10) - start)
                _native._max_ns()
                with db.transaction() as tx:
                    for _ in range(21):
                        getattr(tx, method)("s", **q, **options, cancel_token=CancellationToken())
                gap = _native._max_ns()
                self.assertGreater(gap, 0)
                samples.sort()
                print("latency_ns", point, samples[10], samples[19], samples[-1], gap)

    def test_running_search(self):
        q = {"text": "red", "vector": [1, 0], "space": "d", "explain": True}
        with Engine() as db, ThreadPoolExecutor(3) as pool:
            catalog(db)

            def reader(method, token, options, commit):
                with db.transaction() as tx:
                    if commit is not None:
                        tx.insert("rows", int(commit), "survives")
                    with self.assertRaises(DBreezeError) as err:
                        if method.endswith("_batch"):
                            getattr(tx, method)("s", [q, q, q], cancel_token=token)
                        else:
                            getattr(tx, method)("s", **q, **options, cancel_token=token)
                    end = time.perf_counter_ns()
                    self.assertEqual(
                        (err.exception.code, err.exception.operation), ("Cancelled", method)
                    )
                    if commit is not None:
                        self.assertEqual(
                            tx.select("rows", int(commit), value_type=str).value, "survives"
                        )
                        (tx.commit if commit else tx.rollback)()
                    self.assertTrue(
                        tx.text_bm25_search("s", text="red", cancel_token=CancellationToken())[
                            "items"
                        ]
                    )
                    return end

            for point, method, options, commit in [
                ("bm25", "text_bm25_search", {}, True),
                ("exact", "text_vector_search", {}, False),
                ("hnsw", "text_vector_search", {"hnsw": True}, None),
                ("hybrid", "text_hybrid_rrf_search", {}, None),
                ("explain", "text_bm25_search", {}, None),
                ("fusion", "text_hybrid_rrf_search", {}, None),
                ("bm25", "text_bm25_search_batch", {}, None),
            ]:
                with self.subTest(point=point, method=method):
                    token = CancellationToken()
                    with gate(point, first=2 if method.endswith("_batch") else 1):
                        future = pool.submit(reader, method, token, options, commit)
                        reached(point, 2 if method.endswith("_batch") else 1)
                        with self.assertRaisesRegex(DBreezeError, "ActiveTransaction"):
                            db.close()
                        start = time.perf_counter_ns()
                        token.cancel()
                        self.assertTrue(token.is_cancelled)
                    print(point, method, "cancel to exception ns", future.result(15) - start)
            with db.transaction() as tx:
                self.assertTrue(tx.select("rows", 1).exists)
                self.assertFalse(tx.select("rows", 0).exists)
            token = CancellationToken()
            with gate("bm25", count=2):
                futures = [
                    pool.submit(reader, "text_bm25_search", token, {}, None) for _ in range(2)
                ]
                reached("bm25", 2)
                with db.transaction() as tx:
                    self.assertTrue(tx.text_bm25_search("s", text="red")["items"])
                token.cancel()
            for f in futures:
                f.result(15)


if __name__ == "__main__":
    unittest.main(verbosity=2)
