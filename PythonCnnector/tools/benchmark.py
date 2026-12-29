"""Run in fresh processes using the two installed wheels. No optional runtime dependencies."""

import argparse
import csv
import hashlib
import json
import math
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path
from statistics import median
from time import perf_counter_ns

SIZES = (0, 1, 10, 100, 1000, 10000)
FIELDS = [
    "version",
    "storage",
    "case",
    "operation",
    "size",
    "value_bytes",
    "miss_percent",
    "repetitions",
    "p50_us",
    "p95_us",
    "keys_per_s",
    "peak_MiB",
    "digest",
]


def peak_rss():
    if sys.platform == "win32":
        import ctypes as c

        class Memory(c.Structure):
            _fields_ = [
                ("cb", c.c_uint32),
                ("faults", c.c_uint32),
                ("peak", c.c_size_t),
                ("other", c.c_size_t * 7),
            ]

        counters = Memory()
        counters.cb = c.sizeof(counters)
        if not c.windll.psapi.GetProcessMemoryInfo(c.c_void_p(-1), c.byref(counters), counters.cb):
            raise c.WinError()
        return counters.peak / (1 << 20)
    import resource

    return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / (
        1024 if sys.platform.startswith("linux") else 2**20
    )


def measure(case, method, count, fn, *, times=21, size="", miss="", expected=None):
    value = fn()
    if expected is not None and value != expected:
        raise AssertionError((case, method, count))
    digest = hashlib.sha256(repr(value).encode()).hexdigest()[:16]
    del value
    samples = []
    for _ in range(times):
        started = perf_counter_ns()
        value = fn()
        samples.append(perf_counter_ns() - started)
        del value
    t = median(samples)
    print(
        json.dumps(
            [
                VERSION,
                STORAGE,
                case,
                method,
                count,
                size,
                miss,
                times,
                round(t / 1000, 3),
                round(sorted(samples)[math.ceil(times * 0.95) - 1] / 1000, 3),
                round(count * 1e9 / t) if count else 0,
                round(peak_rss(), 2),
                digest,
            ]
        ),
        flush=True,
    )


def key_reads(db, method, size, miss):
    from dbreeze import Row

    data = [(i, bytes([i % 255]) * size if i % 19 else None) for i in range(1000)]
    with db.transaction() as tx:
        for key, value in data:
            tx.insert("t", key, value)
        tx.commit()
    with db.transaction() as tx:
        for n in SIZES:
            if n < 10 and miss:
                continue
            keys = [
                (i + 1) % 1000 + (1000 if (i + 1) * miss // 100 != i * miss // 100 else 0)
                for i in range(n)
            ]
            random.Random(1181).shuffle(keys)
            want = [Row(k < 1000, data[k][1] if k < 1000 else None) for k in keys]
            if method == "select":

                def lookup(keys=keys):
                    return [tx.select("t", k) for k in keys]
            else:

                def lookup(keys=keys):
                    return tx.select_many("t", keys)

            measure(
                "kv", method, n, lookup, size=size, miss=(miss if n >= 10 else 0), expected=want
            )
            del want


def scan(db):
    n = 50000

    def key(i):
        return f"k{i:05}"

    with db.transaction() as tx:
        for i in range(n):
            tx.insert("t", key(i), i)
        tx.commit()
    with db.transaction() as tx:

        def read(**kwargs):
            return tx.scan("t", key_type=str, value_type=int, limit=16, **kwargs)

        for rev in (False, True):
            for where, lower in (("begin", 0), ("middle", n // 2), ("end", n - 16)):
                ids = list(range(lower, lower + 16))[:: -1 if rev else 1]
                measure(
                    "scan",
                    where + ("_desc" if rev else "_asc"),
                    16,
                    lambda ids=ids, rev=rev: read(start=key(ids[0]), backward=rev),
                    times=101,
                    expected=[(key(i), i) for i in ids],
                )
            if VERSION != "0.118.0":
                prefix = "k250"
                page = read(prefix=prefix, backward=rev)
                ids = list(range(25000, 25100))[:: -1 if rev else 1][16:32]
                measure(
                    "scan",
                    "prefix_next" + ("_desc" if rev else "_asc"),
                    16,
                    lambda page=page, prefix=prefix, rev=rev: read(
                        start=page[-1][0], inclusive=False, prefix=prefix, backward=rev
                    ),
                    times=101,
                    expected=[(key(i), i) for i in ids],
                )
        if VERSION != "0.118.0":
            measure(
                "scan",
                "empty",
                0,
                lambda: read(start="k300", prefix="k250"),
                times=101,
                expected=[],
            )


def search_pairs(case, method, query, expected):
    from functools import partial

    import dbreeze

    calls = [partial(method, "s", **query)]
    if VERSION != "0.118.0":
        calls.append(partial(method, "s", **query, cancel_token=dbreeze.CancellationToken()))
    samples = [[] for _ in calls]
    repetitions = 500
    for i in range(repetitions + 20):
        order = range(len(calls))
        for j in order if i % 2 == 0 else reversed(order):
            start = perf_counter_ns()
            result = calls[j]()
            duration = perf_counter_ns() - start
            if result != expected:
                raise ValueError(f"Result mismatch for {case}")
            if i >= 20:
                samples[j].append(duration)
    digest = hashlib.sha256(repr(expected).encode()).hexdigest()[:16]
    for name, times in zip(("plain", "token"), samples, strict=False):
        p50 = median(times)
        p95 = sorted(times)[math.ceil(repetitions * 0.95) - 1]
        print(
            json.dumps(
                [
                    VERSION,
                    STORAGE,
                    case,
                    name,
                    1,
                    "",
                    "",
                    repetitions,
                    round(p50 / 1000, 3),
                    round(p95 / 1000, 3),
                    round(1e9 / p50),
                    round(peak_rss(), 2),
                    digest,
                ]
            ),
            flush=True,
        )


def search(db, paired=False):
    import dbreeze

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
    with db.transaction() as tx:
        for case, method, opts in (
            ("BM25", tx.text_bm25_search, {}),
            ("Exact", tx.text_vector_search, {}),
            ("HNSW", tx.text_vector_search, {"hnsw": True}),
            ("RRF", tx.text_hybrid_rrf_search, {}),
        ):
            q = dict(text="red", vector=[1, 0], space="d", explain=True, **opts)
            ref = method("s", **q)
            assert ref["items"] and (case != "HNSW" or ref["approximate"])
            if paired:
                search_pairs(case, method, q, ref)
                continue
            measure(
                case,
                "plain",
                1,
                lambda method=method, q=q: method("s", **q),
                times=51,
                expected=ref,
            )
            if VERSION != "0.118.0":
                token = dbreeze.CancellationToken()
                measure(
                    case,
                    "token",
                    1,
                    lambda method=method, q=q, token=token: method("s", **q, cancel_token=token),
                    times=51,
                    expected=ref,
                )


def worker(args):
    from importlib.metadata import version

    from dbreeze import Engine

    global STORAGE, VERSION
    STORAGE, case, *extra = args
    VERSION = version("dbreeze")
    with (
        tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as tmp,
        Engine(tmp if STORAGE == "disk" else None) as db,
    ):
        if case == "kv":
            key_reads(db, extra[0], int(extra[1]), int(extra[2]))
        elif case == "scan":
            scan(db)
        else:
            search(db, paired=case == "paired")


def run():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("baseline", type=Path)
    p.add_argument("candidate", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument(
        "--paired", action="store_true", help="Measure alternating token and plain queries only"
    )
    args = p.parse_args()
    checks = {}
    with args.output.open("w", newline="", encoding="utf-8") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(FIELDS)

        def trial(exe, *case):
            print(exe, *case, flush=True)
            out = subprocess.check_output(
                [exe, "-I", "-B", __file__, "--worker", *map(str, case)], text=True, timeout=360
            )
            for line in out.splitlines():
                row = json.loads(line)
                assert row[0] == ("0.118.0" if exe == args.baseline else "0.118.1")
                key = (row[2], row[3] if row[2] == "scan" else "", *row[4:7])
                if checks.setdefault(key, row[-1]) != row[-1]:
                    raise ValueError(f"Different results: {key}")
                writer.writerow(row)
            file.flush()

        for storage in ("memory", "disk"):
            if args.paired:
                for exe in (args.baseline, args.candidate):
                    trial(exe, storage, "paired")
                continue
            for size, miss in ((32, 0), (32, 20), (256, 0), (256, 20)):
                for exe, method in (
                    (args.baseline, "select"),
                    (args.candidate, "select"),
                    (args.candidate, "select_many"),
                ):
                    trial(exe, storage, "kv", method, size, miss)
            for op in ("scan", "search"):
                for exe in (args.baseline, args.candidate):
                    trial(exe, storage, op)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--worker"]:
        worker(sys.argv[2:])
    else:
        run()
