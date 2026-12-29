"""Cross-check user-visible semantics without depending on the instrumented build."""

import os
import random
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from itertools import product
from pathlib import Path

import dbreeze
from dbreeze import CancellationToken, DBreezeError, Engine, Row


class ConnectorSafety(unittest.TestCase):
    def test_errors_and_transaction_lifetime(self):
        def broken():
            yield 1
            raise LookupError("caller failure")

        with tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as path:
            with Engine(path) as db:
                with self.assertRaises(TypeError):
                    db.wait_for_text_indexing(timeout=1)
                with self.assertRaises(TypeError):
                    db.wait_for_text_indexing(cancel_token=CancellationToken())
                with db.transaction() as tx:
                    tx.insert("t", 1, b"")
                    tx.insert("t", 2, b"private\xff")
                    with self.assertRaisesRegex(LookupError, "caller failure"):
                        tx.select_many("t", broken())
                    with self.assertRaisesRegex(DBreezeError, "position 1") as err:
                        tx.select_many("t", [1, 2, 1], value_type=str)
                    self.assertNotIn("private", str(err.exception))
                    self.assertEqual(err.exception.operation, "select_many")
                    with self.assertRaisesRegex(DBreezeError, "scan: InvalidParameter"):
                        tx.scan("t", stop=3, value_type=str)
                    tx.commit()
                with self.assertRaisesRegex(DBreezeError, "Closed"):
                    tx.select_many("t", [])
                with self.assertRaisesRegex(DBreezeError, "Closed"):
                    tx.scan("t", prefix="", limit=0)
            db.close()
            with Engine(Path(path)) as reopened, reopened.transaction() as tx:
                self.assertEqual(
                    tx.select_many("t", [2, 3]), [Row(True, b"private\xff"), Row(False, None)]
                )
                self.assertEqual(tx.scan("t", start=2)[0][0], (2**63 + 2).to_bytes(8, "big"))

    def test_input_validation_and_ownership(self):
        with Engine() as db, db.transaction() as tx, ThreadPoolExecutor(1) as pool:
            token = CancellationToken()
            token.cancel()
            seen = []

            def events():
                seen.append(1)
                yield 1

            for method, args, kwargs in [
                (tx.select_many, ("t", events()), {}),
                (tx.scan, ("t",), {"prefix": b"", "limit": 0}),
                (tx.text_bm25_search_batch, ("t", events()), {"cancel_token": token}),
            ]:
                with self.assertRaisesRegex(DBreezeError, "WrongThread"):
                    pool.submit(method, *args, **kwargs).result(10)
            self.assertEqual(seen, [])
            with self.assertRaisesRegex(DBreezeError, "ActiveTransaction"):
                db.transaction()
            with self.assertRaisesRegex(DBreezeError, "ActiveTransaction"):
                db.close()
            with self.assertRaises(AttributeError):
                token.is_cancelled = False
            for method in (tx.text_bm25_search, tx.text_vector_search, tx.text_hybrid_rrf_search):
                with self.assertRaisesRegex(DBreezeError, "InvalidParameter") as err:
                    method("t", cancel_token=object())
                self.assertEqual(err.exception.operation, method.__name__)
                batch = getattr(tx, method.__name__ + "_batch")
                for bad in (None, token, False):
                    with self.assertRaisesRegex(DBreezeError, "InvalidParameter") as err:
                        batch("t", [{"cancel_token": bad}])
                    self.assertEqual(err.exception.operation, batch.__name__)
            with self.assertRaisesRegex(DBreezeError, "InvalidParameter"):
                tx.select_many("t", [], value_type=bool)
            with self.assertRaisesRegex(DBreezeError, "InvalidParameter"):
                tx.scan("t", stop=True)
            self.assertFalse(hasattr(dbreeze._native, "_arm"))

    def test_random_ranges_and_pages(self):
        rng = random.Random(1181)
        sets = {
            int: set(range(-90, 91)) | {-(2**63), 2**63 - 1},
            str: {"", "a", "a\0", "é", "௿", "Київ", "😀", "😀a"}
            | {"".join(rng.choices("ax😀éß\0東я", k=5)) for _ in range(180)},
            bytes: {b"", b"\0", b"\xff", b"\xff\xff", b"\xff\xff\0", b"a\xff", b"a\xff\xff"}
            | {rng.randbytes(rng.randint(1, 7)) for _ in range(180)},
        }
        with tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as directory:
            for disk in (False, True):
                with Engine(directory if disk else None) as db, db.transaction() as tx:
                    tx.synchronize_tables(*(kind.__name__ for kind in sets))
                    for kind, data in sets.items():
                        table = kind.__name__
                        keys = sorted(data)
                        values = {k: (None if i % 7 == 0 else i) for i, k in enumerate(keys)}
                        for key, value in values.items():
                            tx.insert(table, key, value)
                        tx.commit()
                        for n in (0, 1, 10, 100, 1000, 10000):
                            ids = rng.choices(keys, k=n)
                            self.assertEqual(
                                tx.select_many(table, iter(ids), value_type=int),
                                [Row(True, values[k]) for k in ids],
                            )
                        for prefix in (
                            [None] if kind is int else [None, kind(), *keys[:8], *keys[-6:]]
                        ):
                            for rev, include, include_stop in product([False, True], repeat=3):
                                start = rng.choice(keys + [None]) if include else None
                                stop = rng.choice(keys + [None]) if include_stop else None
                                self._compare(
                                    tx,
                                    table,
                                    kind,
                                    values,
                                    start,
                                    stop,
                                    include,
                                    include_stop,
                                    rev,
                                    prefix,
                                )
                                self._compare(
                                    tx,
                                    table,
                                    kind,
                                    values,
                                    rng.choice(keys),
                                    rng.choice(keys),
                                    include,
                                    include_stop,
                                    rev,
                                    prefix,
                                )
                            if prefix is not None:
                                for rev in (True, False):
                                    self._compare(
                                        tx,
                                        table,
                                        kind,
                                        values,
                                        None,
                                        None,
                                        True,
                                        False,
                                        rev,
                                        prefix,
                                    )

    def _compare(self, tx, table, kind, values, start, stop, inc, end_inc, rev, prefix):
        def inside(k):
            if prefix is not None and (not prefix or not k.startswith(prefix)):
                return False
            if start is not None and (
                (k > start if rev else k < start) or (k == start and not inc)
            ):
                return False
            return stop is None or (k > stop if rev else k < stop) or (k == stop and end_inc)

        expected = [(k, values[k]) for k in sorted(values, reverse=rev) if inside(k)]
        opts = {
            "start": start,
            "inclusive": inc,
            "stop": stop,
            "stop_inclusive": end_inc,
            "backward": rev,
            "prefix": prefix,
            "key_type": kind,
            "value_type": int,
        }
        self.assertEqual(tx.scan(table, **opts), expected, opts)
        pages = []
        for _ in range(len(expected) // 7 + 2):
            rows = tx.scan(table, limit=7, **opts)
            if not rows:
                break
            pages.extend(rows)
            opts.update(start=rows[-1][0], inclusive=False)
        self.assertEqual(pages, expected, opts)


if __name__ == "__main__":
    unittest.main()
