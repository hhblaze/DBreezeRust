"""Cross-check CLR graph options, arrays, query order and deletion state."""
from collections import Counter, defaultdict
from hashlib import sha256
from itertools import zip_longest
from pathlib import Path
import os
import json
import shutil
import struct
import subprocess
import sys
import uuid


def check_bounds(boundary, after, media="mdr", added=False):
    from itertools import product
    cases = list(product(media, range(-1, 4), (0, -1, 1, 100000), (-1, 0, 1, 4, 8, 9, 10)))
    if len(after) != len(cases) or (not added and len(boundary) != len(cases)):
        sys.exit(f"Review vector settings coverage {len(boundary)}, {len(after)}")
    rejected = 0
    for i, (m, mode, size, width) in enumerate(cases):
        tag = f"{m} {mode} {size} {width}"
        quant = mode != 0 and width > 0
        valid = size > 0 and (not quant or 1 <= mode <= 2 and width <= 7 + mode)
        rejected += not valid
        if not added:
            status = "ok" if valid else "ArgumentOutOfRangeException"
            expected = f"boundary {tag} 0 {status} 4040000000000000C080000000000000 {2 if valid else 0}"
            if boundary[i] != expected.encode():
                sys.exit(f"Review vector insertion {boundary[i]!r}, expected {expected}")
        points, prefixes = [], []
        if valid:
            # The probe opens the reader without a codec. Quantized rows
            # retain their address but require a configured decoder.
            points.append("1/null" if quant else "1/3F19999A00000000BF4CCCCD00000000")
            prefixes.extend([2, 4, 5 + mode if quant else 5])
        if added:
            points.append("2/000000003F8000000000000000000000")
            prefixes.extend([2, 4, 5])
        if points:
            prefixes.append(3)
        head, raw = after[i].decode("ascii").rsplit(" ", 1)
        expected = f"after {tag} {len(points)} [{','.join(points)}]"
        keys = [int(x[:2], 16) for x in raw[1:-1].split(",") if x]
        if head != expected or keys != sorted(prefixes):
            sys.exit(f"Review settings after commit {after[i]!r}, expected {expected} {prefixes}")
    if rejected != 96 * len(media):
        sys.exit(f"Review invalid HNSW parameter count {rejected}")


def bounds_cases(oracle, executable, *prefix, blocks=None):
    net = ["dotnet", str(oracle)]
    rust = [*prefix, str(executable)]

    def check(label, expected, actual):
        for i, (a, b) in enumerate(zip_longest(expected, actual)):
            if a != b:
                sys.exit(f"Review vector settings {label} {i}, expected {a!r}, observed {b!r}")

    if blocks is None:
        lines = subprocess.check_output([*net, "vector-bounds"], timeout=180).splitlines()
        check("m/d/r", lines, subprocess.check_output([*rust, "bounds"], timeout=180).splitlines())
        boundary, after = lines[::2], lines[1::2]
    else:
        boundary, after = blocks["boundary"], blocks["after"]
    check_bounds(boundary, after)
    print("PASS 420 HNSW settings, 132 accepted, 288 rejected before writes, Commit and 420 fresh reads")

    folder = Path(".artifacts") / "vector-bounds" / uuid.uuid4().hex
    folder.mkdir(parents=True)
    engines = {"N": [*net, "vector-persist"], "R": rust}
    disk = [row for pair in zip(boundary, after) for row in pair if row.split()[1] == b"d"]
    control = None
    for route in ("NNR", "RNR", "NRN", "RRN"):
        def run(engine, step):
            cmd = [*engines[engine], "bounds-" + step, (folder / route).as_posix()]
            return subprocess.check_output(cmd, timeout=180).splitlines()

        check(route + " write", disk, run(route[0], "write"))
        check(route + " reopen", disk[1::2], run(route[1], "read"))
        rows = run(route[1], "add")
        if control is None:
            check_bounds([], rows, "d", added=True)
            control = rows
        check(route + " add", control, rows)
        check(route + " final", control, run(route[2], "read"))
    print("PASS HNSW parameters A-D, 140 tables per route, new insertion after rejection, raw rows and IDs")
    return {"bounds-add": control}


def interrupted_files(case, oracle, executable, *prefix):
    root = Path(".artifacts") / ("vector-" + case) / uuid.uuid4().hex
    root.mkdir(parents=True)
    net = ["dotnet", str(oracle), "vector-persist"]
    rust = [*prefix, str(executable)]

    def run(engine, step, name):
        return subprocess.check_output(
            [*engine, case + "-" + step, (root / name).as_posix()], timeout=600).splitlines()

    def check(label, expected, actual):
        for i, (a, b) in enumerate(zip_longest(expected, actual)):
            if a != b:
                # Each record contains every node, address and coordinate row.
                a, b = a or b"", b or b""
                k = next(j for j, (x, y) in enumerate(zip_longest(a, b)) if x != y)
                sys.exit(f"Review HNSW {label} {root} case {i} byte {k}, "
                         f"expected {a[k:k+80]!r}, observed {b[k:k+80]!r}")

    writes = run(net, "write", "net")
    check("rust", writes, run(rust, "write", "rust"))
    reads = run(net, "read", "net")
    check(".NET -> Rust", reads, run(rust, "read", "net"))
    check("Rust -> .NET", reads, run(net, "read", "rust"))
    check("Rust -> Rust", reads, run(rust, "read", "rust"))

    if case in ("batches", "failed", "chain"):
        return writes, reads
    if case == "marks":
        addresses = run(net, "address", "net-address")
        check("address", addresses, run(rust, "address", "rust-address"))
        empty = run(net, "empty", "net-empty")
        check("empty", empty, run(rust, "empty", "rust-empty"))
        return writes, reads, addresses, empty

    shutil.copytree(root / "net", root / "nr")
    shutil.copytree(root / "rust", root / "rn")
    removes = run(net, "remove", "net")
    removed = run(net, "removed", "net")
    for name, writer in (("rust", rust), ("nr", rust), ("rn", net)):
        check(name + " remove", removes, run(writer, "remove", name))
        check(name + " .NET read", removed, run(net, "removed", name))
        check(name + " Rust read", removed, run(rust, "removed", name))
    check("net Rust read", removed, run(rust, "removed", "net"))
    return writes, reads, removes, removed


def interrupted_batches(oracle, executable, *prefix):
    writes, reads = interrupted_files("failed", oracle, executable, *prefix)
    cases = {f"fail{k}{s}{v}{e}" for k in "fd" for s in range(3) for v in range(6) for e in range(3)}
    if len(writes) != len(cases) or len(reads) != len(cases):
        sys.exit("Missing interrupted vector observations")
    for reference, observed in zip(writes, reads):
        tag, name, error, count, finish, arrays = reference.decode("ascii").split()
        cases.remove(name)
        seed, variant, end = map(int, name[-3:])
        # Validation stops at the first error. In variant 2 the short point
        # precedes the null point. In variant 5 it defines the dimension.
        expected = "ArgumentNullException" if variant in (1, 4, 5) else "ArgumentException"
        if (tag != "failed-write" or error != expected or int(count) != seed or finish != "ok"
                or arrays.count("/") != (3 if variant < 3 else 2)):
            sys.exit(f"Review interrupted graph counts {reference!r}")
        label, table, total, raw, points, hits = observed.decode("ascii").split()
        keys = set(range(1, seed+1))
        if (label != "failed-read" or table != name or int(total) != seed
                or vector_ids(points) != sorted(keys) or sorted(hit_ids(hits)) != sorted(keys)):
            sys.exit(f"Review reopened graph {name} {observed!r}")
        check_local_graph(name, raw, keys)
    print("PASS 108 invalid lists, Commit, Rollback and Commit after Rollback, both readers")
    return {"failed-write": writes, "failed-read": reads}


def vector_ids(points):
    return [int(pair.split("/")[0]) for pair in points[1:-1].split(",") if pair]


def hit_ids(hits):
    return [int(k) for k in hits[1:-1].split(",") if k]


def check_local_graph(name, raw, keys, buckets=1):
    pairs = [p.split("/") for p in raw[1:-1].split(",") if p]
    records = dict(pairs)
    prefixes = Counter(int(k[:2], 16) for k in records)
    count = len(keys)
    expected = Counter({2: count, 3: buckets if count else 0, 4: count, 5: count})
    addresses = {int(k[2:], 16) - (1 << 63): v for k, v in pairs if k.startswith("04")}
    if (len(records) != len(pairs) or prefixes != +expected or set(addresses) != keys
            or len(set(addresses.values())) != count
            or any("02" + address not in records or f"05{(1 << 63) + i:016X}" not in records
                   for i, address in addresses.items())):
        sys.exit(f"Review local graph {name} {prefixes}, expect {expected} and one address per ID")


def batch_boundaries(oracle, executable, *prefix):
    writes, reads = interrupted_files("batches", oracle, executable, *prefix)

    cases = {f"batch{kind}{i:02}" for kind in "fd" for i in range(12)}
    if len(writes) != len(cases) or len(reads) != len(cases):
        sys.exit("Missing HNSW batch observations")
    for before, after in zip(writes, reads):
        tag, name, error, live, deleted, finish, arrays = before.decode("ascii").split()
        cases.remove(name)
        i, kind = int(name[-2:]), name[5]
        valid = i == 11
        null = i in (1, 3, 7, 9)
        count = 1004 if valid else 0
        expected = "ok" if valid else "ArgumentNullException" if null else "ArgumentException"
        if (tag != "batches-write" or error != expected or int(live) != count or deleted != "0"
                or arrays.count("/") != 1004 or finish != "ok"):
            sys.exit(f"Review HNSW batch before commit {before[:100]!r}")
        tail = struct.pack(">" + kind * 3, 8457, -16241, -25316).hex().upper()
        if not arrays.endswith(f",{7 if i in (8, 9) else 1003}/{tail}]"):
            sys.exit(f"Review input after HNSW insertion {name} {arrays[-70:]}")
        tag, table, remaining, removed, raw, points, hits = after.decode("ascii").split()
        keys = set(range(count))
        found = hit_ids(hits)
        if (tag != "batches-read" or table != name or int(remaining) != count or removed != "0"
                or vector_ids(points) != sorted(keys) or len(found) != min(10, count)
                or len(set(found)) != len(found) or not set(found) <= keys):
            sys.exit(f"Review reopened HNSW batch {name} {remaining} {removed} {hits}")
        check_local_graph(name, raw, keys)
    print("PASS 24 HNSW batches of 1,004 points, 22 rejected intact and two valid controls")
    return {"batches-write": writes, "batches-read": reads}


def removal_chains(oracle, executable, *prefix):
    writes, reads = interrupted_files("chain", oracle, executable, *prefix)
    cases = {f"chain{k}{target}{op}{undo}" for k in "fd" for target in (1, 2)
             for op in range(7) for undo in range(3)}
    if len(writes) != len(cases) or len(reads) != len(cases):
        sys.exit("Missing HNSW removal chains")
    blocked = "InvalidOperationException"
    bad = "InvalidDataException"
    for write, read in zip(writes, reads):
        name = write.split()[1].decode("ascii")
        cases.remove(name)
        target, op, undo = map(int, name[-3:])
        # Rollback before the second call permits a new edit. Rollback
        # after it only clears the failure. A new failure poisons Commit.
        follow = blocked if undo != 1 else bad if op >= 5 else "ok"
        failed = undo == 0 or undo == 1 and op >= 5
        visible = {1, 2, 3, 4}
        deleted = set()
        if follow == "ok":
            if op < 2:
                deleted.add(target if op == 0 else 3)
            elif op == 2:
                visible.add(5)
            else:
                deleted.add(target if op == 3 else 3)
                visible -= deleted
        live, marks = (blocked, blocked) if failed else (str(len(visible)), str(len(deleted)))
        second = "-1" if op < 3 else marks
        finish = blocked if failed else "ok"
        expected = f"chain-write {name} {bad} {follow} {live} {marks} {second} {finish}"
        head, raw = read.decode("ascii").rsplit(" ", 1)
        ids = ",".join(map(str, sorted(visible)))
        if write.decode() != expected or head != f"chain-read {name} {len(visible)} {len(deleted)} [{ids}]":
            sys.exit(f"Review removal chain {write!r}, expected {expected}, reopened {head}")
        check_flags(name, raw, deleted, len(visible) + len(deleted))
    print("PASS 84 removal chains, precision change, rollback before or after retry, both readers")
    return {"chain-write": writes, "chain-read": reads}


def check_flags(name, raw, deleted, size):
    records = dict(pair.split("/") for pair in raw[1:-1].split(","))
    nodes = [v for k, v in records.items() if k.startswith("02")]
    # All fixtures have one level, small positive IDs and two empty maps.
    marked = [int(v[-8:-6], 16)//2 for v in nodes if v.endswith("010000")]
    bucket = f"0000{size*2:02X}{len(deleted)*2:02X}"
    if (len(nodes) != size or records.get("0380000000") != bucket or sorted(marked) != sorted(deleted)):
        sys.exit(f"Review node flags {name} {marked} {bucket} {raw[:160]}")


def mark_cases(oracle, executable, *prefix):
    trace, reads, addresses, empty = interrupted_files("marks", oracle, executable, *prefix)
    writes = [r for r in trace if r.startswith(b"marks-write ")]
    commits = [r for r in trace if r.startswith(b"marks-commit ")]
    cases = {f"marks{k}{warm}{batch}{step:02}" for k in "fd" for warm in range(2)
             for batch in range(3) for step in range(12)}
    if [len(x) for x in (trace, writes, reads, commits, addresses)] != [420, 288, 144, 132, 96]:
        sys.exit("Missing interrupted removal cases")

    blocked = "InvalidOperationException"
    expected_commits = []
    for i, read in enumerate(reads):
        name = read.split()[1].decode("ascii")
        cases.remove(name)
        step = int(name[-2:])
        rollback = step in (5, 6, 7, 8, 9, 11)
        deleted = {4} if step == 6 else set()
        follow = blocked if step in (1, 2, 3, 4, 7, 8, 10) else "4,3,2,1" if step == 9 else "ok"
        if step != 11:
            expected_commits.append(f"marks-commit {name} {'ok' if rollback else blocked}".encode())
        for phase, line in zip(("first", "next", "fresh"), (writes[2*i], writes[2*i+1], read)):
            label = "marks-read" if phase == "fresh" else "marks-write"
            failed = phase == "first" or phase == "next" and not rollback
            result = {"first": "InvalidDataException", "next": follow,
                      "fresh": "3,2,1" if deleted else "4,3,2,1"}[phase]
            if failed:
                state = f"{blocked} {blocked} [{blocked}] [{blocked}]"
            else:
                state = "3 1 [1,2,3] [3,2,1,2]" if deleted else "4 0 [1,2,3,4] [4,3,2,1,2]"
            head, raw = line.decode("ascii").rsplit(" ", 1)
            if head != f"{label} {name} {phase} [{result}] {state}":
                sys.exit(f"Review removal state {head}")
            check_local_graph(name, raw, {1, 2, 3, 4})
            check_flags(name, raw, set() if failed else deleted, 4)
    if commits != expected_commits:
        sys.exit("Review interrupted HNSW commit outcomes")
    damaged = {f"addr{k}{test:02}{step}" for k in "fd" for test in range(16) for step in range(3)}
    for line in addresses:
        tag, name, error, count, ids, second, finish, deleted, visible, raw = line.decode("ascii").split()
        damaged.remove(name)
        test, step = int(name[5:7]), int(name[-1])
        valid = test == 9
        saved = valid and step != 2
        if (tag != "marks-address" or error != ("ok" if valid else "InvalidDataException")
                or count != ("3" if valid else blocked) or ids != ("[]" if valid else f"[{blocked}]")
                or second != ("none" if step != 1 else "ok" if valid else blocked)
                or finish != ("none" if step == 2 else "ok" if valid else blocked)
                or deleted != ("3" if saved else "0") or visible != ("[]" if saved else "[1,2,3]")
                or not raw.endswith(",00000606]" if saved else ",00000600]")):
            sys.exit(f"Review removal address {line!r}")
    expected_empty = set()
    for m in "mdr":
        for k in "fd":
            for seed in range(3):
                exists, total = int(seed > 0), int(seed == 2)
                for test in range(4):
                    deleted = int(total and test == 2)
                    for commit in range(2):
                        saved = deleted * commit
                        expected_empty.add((
                            f"marks-empty {m} empty{k}{seed}{test}{commit} {exists} {exists} "
                            f"{total-deleted} {deleted} {exists} {total-saved} {saved}").encode("ascii"))
    if len(empty) != 144 or set(empty) != expected_empty:
        sys.exit(f"Review removal on empty tables {set(empty) ^ expected_empty}")
    if cases or damaged:
        sys.exit(f"Missing removal cases {cases} {damaged}")
    print("PASS 144 interrupted removals, 132 commits, 96 address cases, 144 table existence cases")
    return {"marks-write": writes, "marks-read": reads, "marks-commit": commits,
            "marks-address": addresses, "marks-empty": empty,
            **removal_chains(oracle, executable, *prefix)}


def retry_cases(oracle, executable, *prefix):
    writes, reads, removes, removed = interrupted_files("retry", oracle, executable, *prefix)
    cases = {f"retry{k}{seed}{good}{nil}{retry}{undo}" for k in "fd" for seed in (0, 1, 3)
             for good in range(3) for nil in range(2) for retry in range(3) for undo in range(2)
             if seed + good + nil}
    if any(len(part) != len(cases) for part in (writes, reads)):
        sys.exit("Missing HNSW retries")
    follow = {}
    for before, after in zip(writes, reads):
        tag, name, error, count, second, live, finish, arrays, again = before.decode("ascii").split()
        cases.remove(name)
        seed, good, nil, retry, undo = map(int, name[-5:])
        expected = "ArgumentNullException" if nil else "ArgumentException"
        keys = set(range(1, seed+1)) | ({7}, {7, 8, 9}, {6, 8, 9})[retry]
        if (tag != "retry-write" or error != expected or int(count) != seed or second != "ok"
                or int(live) != len(keys) or finish != "ok" or arrays.count("/") != good+1
                or again.count("/") != len(keys)-seed):
            sys.exit(f"Review retry status {before!r}")
        label, table, total, raw, points, by_id, hits = after.decode("ascii").split()
        check_local_graph(name, raw, keys)
        if (label != "retry-read" or table != name or int(total) != len(keys)
                or points != by_id or vector_ids(points) != sorted(keys) or sorted(hit_ids(hits)) != sorted(keys)):
            sys.exit(f"Review persisted retry {after!r}")
        if seed and not nil and retry != 2:
            point = next(x for x in points[1:-1].split(",") if x.startswith("7/"))
            follow[name] = (keys, undo, f"[{point}]")
    if cases or (len(follow), len(removes), len(removed)) != (48, 48, 48):
        sys.exit(f"Review retry coverage {cases} {len(follow)}")
    for before, after in zip(removes, removed):
        label, name, total, deleted, raw, points, some, both = after.decode("ascii").split()
        keys, undo, point = follow.pop(name)
        visible = keys - {7} if undo else keys
        check_local_graph(name, raw, keys)
        if (before != f"retry-remove {name} {len(visible)} {undo}".encode() or label != "retry-removed"
                or int(total) != len(visible) or int(deleted) != undo or both != point
                or some != ("[]" if undo else point) or vector_ids(points) != sorted(visible)):
            sys.exit(f"Review deletion after retry {after!r}")
    print("PASS 204 retries without aliases, 48 follow-up removals, both writers and readers")
    return {"retry-write": writes, "retry-read": reads, "retry-remove": removes, "retry-removed": removed}


def width_cases(oracle, executable, *prefix):
    folder = Path(".artifacts") / "vector-widths" / uuid.uuid4().hex
    folder.mkdir(parents=True)
    engines = {"N": ["dotnet", str(oracle), "vector-persist"], "R": [*prefix, str(executable)]}

    def run(engine, step, db):
        return subprocess.check_output(
            [*engines[engine], "width-" + step, db.as_posix()], timeout=180).splitlines()

    def check(label, expected, actual):
        for i, (a, b) in enumerate(zip_longest(expected, actual)):
            if a != b:
                sys.exit(f"Review HNSW widths {label} {folder} {i}, .NET {a!r}, observed {b!r}")

    attempts = run("N", "try", folder)
    check("attempts", attempts, run("R", "try", folder))
    lengths = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65]
    missing = {(k, a, b) for k in "fd" for a in lengths for b in lengths}
    outcomes = Counter()
    for row in attempts:
        group, kind, a, b, status, arrays = row.decode("ascii").split()
        a, b = int(a), int(b)
        missing.remove((kind, a, b))
        expected = "ok" if a == b and a > 0 else "ArgumentException"
        def point(i, n):
            coords = ((i*19 + j*11) % 47 - 23 for j in range(n))
            return f"{i}/" + struct.pack(">" + kind * n, *coords).hex().upper()
        original = ",".join(point(i, n) for i, n in enumerate((a, b, a if a == b else 65), 1))
        if group != "width-try" or status != expected or arrays != f"[{original}]":
            sys.exit(f"Review HNSW dimensions or input mutation {kind} {a} {b} {status}")
        outcomes[status] += 1
    if missing or outcomes != {"ok": 30, "ArgumentException": 482}:
        sys.exit(f"Review HNSW widths {missing} {outcomes}")
    print("PASS 512 HNSW insertions, 30 accepted, 482 rejected, input arrays unchanged")

    src, native = folder / "net", folder / "rust"
    seed = run("N", "seed", src)
    check("seed", seed, run("R", "seed", native))
    before = run("N", "read", src)
    check("first Rust read", before, run("R", "read", src))
    check("first .NET read", before, run("N", "read", native))
    for route in ("NNN", "NRN", "RNR", "RRN", "NNR"):
        db = folder / route
        shutil.copytree(src if route[0] == "N" else native, db)
        edit = run(route[1], "add", db)
        current = run(route[2], "after", db)
        if route == "NNN":
            added, after = edit, current
        else:
            check(route + " extension", added, edit)
            check(route + " graph and hits", after, current)
    if [len(x) for x in (seed, before, added, after)] != [56, 448, 56, 448]:
        sys.exit(f"Missing mixed-width HNSW file observations in {folder}")
    if any(row.split()[4] != b"ArgumentException" for row in added):
        sys.exit("Review insertion with a dimension different from the existing graph")
    for data, count in ((before, 3), (after, 5)):
        controls = defaultdict(dict)
        for line in data:
            _, _, table, operation, value = line.split()
            controls[table][operation] = value
        if len(controls) != 56:
            sys.exit(f"Review dimension coverage {len(controls)}")
        for table, r in controls.items():
            ids = list(range(1, count+1))
            if (any(r[k] != b"[ArgumentException]" for k in (b"short", b"long", b"long-fresh"))
                    or not r[b"exact"] == r[b"repeat"] == r[b"fresh"]
                    or vector_ids(r[b"all"].decode()) != ids
                    or sorted(vector_ids(r[b"exact"].decode())) != ids):
                sys.exit(f"Review dimensions, retry or retained IDs for {table}")
    print("PASS 56 graphs, wrong dimension, retry, identical fresh searches, raw rows and IDs, A-D")
    return {"width-try": attempts, "width-file": seed + before + added + after}


def validate_finite(rows, expected_failures):
    failures = 0
    for row in rows:
        header, result, original, saved = row.decode("ascii").rsplit(" ", 3)
        table = header.split()[1] if header.startswith("ieee-edges ") else header.split()[2]
        size = 16 if table.startswith(("ied-", "edgesd")) else 8
        mask = 0x7ff0000000000000 if size == 16 else 0x7f800000
        retry = []
        for point in original[1:-1].split(","):
            key, bits = point.split("/")
            if not bits or len(bits) % size:
                sys.exit(f"Review vector length {header}")
            components = [bits[i:i+size] for i in range(0, len(bits), size)]
            retry.append(key + "/" + "".join("0"*size if int(x, 16) & mask == mask else x
                                             for x in components))
        expected = "[" + ",".join(retry) + "]"
        failures += expected != original
        if result != ("ok" if expected == original else "ArgumentException") or saved != expected:
            sys.exit(f"Review non-finite batch {header} {result}")
    if failures != expected_failures:
        sys.exit(f"Review non-finite rejections {failures} vs {expected_failures}")


def special_cases(oracle, executable, *prefix):
    # Shared relative paths work both in Windows and through WSL.
    folder = Path(".artifacts") / "vector-special" / uuid.uuid4().hex
    folder.mkdir(parents=True)
    net = ["dotnet", str(oracle), "vector-persist"]
    rust = [*prefix, str(executable)]

    def invoke(engine, action, db):
        return subprocess.check_output([*engine, action, db.as_posix()], timeout=600).splitlines()

    def check(label, expected, actual):
        for i, (a, b) in enumerate(zip_longest(expected, actual)):
            if a != b:
                sys.exit(f"Review stored point {label} {folder} {i}, .NET {a!r}, observed {b!r}")

    src = folder / "net"
    native = folder / "rust"
    seed = invoke(net, "special-seed", src)
    check("normalized", seed, invoke(rust, "special-seed", native))
    raw = invoke(net, "special-raw", src)
    check("initial graph", raw, invoke(rust, "special-raw", native))
    before = invoke(net, "special-before", src)
    check("before", before, invoke(rust, "special-before", src))
    check("rust-seed", before, invoke(net, "special-before", native))
    check("rust-seed-rust-read", before, invoke(rust, "special-before", native))

    # Each second writer starts from an unmodified, closed database.
    for route in ("NNN", "NRN", "RNR", "RRN", "NNR"):
        db = folder / route
        shutil.copytree(src if route[0] == "N" else native, db)
        writer = net if route[1] == "N" else rust
        reader = net if route[2] == "N" else rust
        edit = invoke(writer, "special-extend", db)
        rows = invoke(reader, "special-added", db)
        hits = invoke(reader, "special-extended", db)
        if route == "NNN":
            expected_edit, expected_rows, expected_hits = edit, rows, hits
        else:
            check(route + " normalized", expected_edit, edit)
            check(route + " graph", expected_rows, rows)
            check(route + " search", expected_hits, hits)

    dst = folder / "rust-delete"
    shutil.copytree(src, dst)
    invoke(net, "special-delete", src)
    invoke(rust, "special-delete", dst)
    after = invoke(net, "special-after", src)
    check("net-delete", after, invoke(rust, "special-after", src))
    check("rust-delete-net-read", after, invoke(net, "special-after", dst))
    check("rust-delete-rust-read", after, invoke(rust, "special-after", dst))

    edges = invoke(net, "edges", folder / "net-edges")
    check("edges", edges, invoke(rust, "edges", folder / "rust-edges"))
    if any(len(part) != 70 for part in (seed, raw, expected_edit, expected_rows)):
        sys.exit(f"Missing array or graph comparisons in {folder}")
    if any(len(part) != 560 for part in (before, after, expected_hits)):
        sys.exit(f"Missing stored point comparisons in {folder}")
    validate_finite(seed + expected_edit, 42)
    validate_finite([r for r in edges if r.split()[2].startswith(b"input")], 28)
    print("PASS 70 IEEE graphs, retry after rejection, extension A-D, deletion and neighbor selection")
    qnet, qrust = folder / "quant-net", folder / "quant-rust"
    qseed = invoke(net, "quant-seed", qnet)
    check("quantized input", qseed, invoke(rust, "quant-seed", qrust))
    initial = invoke(net, "quant-before", qnet)
    check("quantized .NET seed", initial, invoke(rust, "quant-before", qnet))
    check("quantized Rust seed", initial, invoke(net, "quant-before", qrust))
    for route in ("NNN", "NRN", "RNR", "RRN", "NNR"):
        db = folder / ("quant-" + route)
        shutil.copytree(qnet if route[0] == "N" else qrust, db)
        edit = invoke(net if route[1] == "N" else rust, "quant-add", db)
        current = invoke(net if route[2] == "N" else rust, "quant-after", db)
        if route == "NNN":
            qedit, final = edit, current
        else:
            check(route + " quantized normalized", qedit, edit)
            check(route + " quantized graph", final, current)
    if [len(x) for x in (qseed, initial, qedit, final)] != [48, 1152, 48, 1440]:
        sys.exit(f"Missing TurboQuant observations in {folder}")
    validate_finite(qseed + qedit, 48)
    print("PASS 48 IEEE TurboQuant graphs, widths 1-8, MSE and InnerProduct, A-D")
    return {"ieee-quant": qseed + initial + qedit + final,
            "stored-special": before + after, "ieee-insert": seed + raw + expected_edit + expected_rows,
            "ieee-extend": expected_hits, "ieee-edges": edges}


def check_entry_nodes(rows):
    # A cold graph needs every entry node. A warm graph still has to
    # resolve each deletion target in the table before applying changes.
    seen = set()
    failed_removals = cold_errors = 0
    for row in rows:
        _, medium, kind, slot, warm, mask, *data = row.decode("ascii").split()
        slot, warm, mask = int(slot), int(warm), int(mask)
        key = (medium, kind, slot, warm, mask)
        if (key in seen or medium not in ("m", "d", "r") or kind not in ("f", "d")
                or slot not in range(2) or warm not in range(2) or mask not in range(64)):
            sys.exit(f"Review entry coverage {key}")
        seen.add(key)
        missing = {i for i in range(6) if mask & (1 << i)}
        entries = {slot, 2+slot, 4+slot}
        error = "InvalidDataException"
        marked = set()
        if not warm and missing & entries:
            expected = [error, error, error, "0", "0,0,0"]
            cold_errors += 1
        elif missing & {0, 3, 4}:
            expected = ["6/0", error, "InvalidOperationException", "0", "0,0,0"]
            failed_removals += 1
        else:
            marked = {0, 3, 4}
            expected = ["6/0", "ok", "3/3", "0", "2,2,2"]
        expected.append("/" + ",".join(f"{20+i}-{int(i in marked)}" for i in range(6)
                                      if i not in missing))
        if data != expected:
            sys.exit(f"Review entry observation {row!r}, expected {expected}")
    if (len(seen), cold_errors, failed_removals) != (1536, 672, 732):
        sys.exit(f"Review entry node counts {len(seen)} {cold_errors} {failed_removals}")
    print("PASS 1536 HNSW entry checks, 672 failed opens, 732 incomplete updates, no node resurrection")


def check_removal_batches(rows):
    # Derive the expected changes independently from the six-node fixture.
    # A missing target makes Commit fail until the caller rolls back.
    seen = set()
    for row in rows:
        _, medium, kind, layout, case, append, commit, stage, *data = row.decode("ascii").split()
        layout, case = int(layout), int(case)
        key = (medium, kind, layout, case, append, commit, stage)
        if (key in seen or medium not in ("m", "d", "r") or kind not in ("f", "d")
                or layout not in range(4) or case not in range(5) or append not in ("0", "1")
                or commit not in ("0", "1") or stage not in ("first", "again", "commit", "reopen")
                or (case == 4 and stage == "again")
                or (stage == "commit" and (case != 4 or commit != "1"))):
            sys.exit(f"Review removal coverage {key}")
        seen.add(key)
        removed = ({10, 11, 12, 13, 14, 15}, {11, 12, 13}, set(), {10, 14}, set())[case]
        if stage == "reopen":
            if commit == "0":
                removed = set()
            expected = [str(6 - len(removed)), str(len(removed)), "0"]
        elif case == 4:
            expected = ["InvalidOperationException" if stage == "commit" else "InvalidDataException", "0"]
        else:
            expected = ["ok", "0"]
        values, moved = data[-1].split("/")
        raw = [bytes.fromhex(v) for v in values.split(",")]
        metas = [bytes([2*b, 0, 6, 2*sum(10+3*b+i in removed for i in range(3))]) for b in range(2)]
        touched = sorted(i - 10 for i in removed)
        keys = [f"028000000{i // 3}8000000{i % 3}" for i in touched]
        keys.extend(f"038000000{b}" for b in sorted({i // 3 for i in touched}))
        addresses = [bytes([128, 0, 0, i // 3, 128, 0, 0, i % 3]) for i in range(6)]
        if case == 4:
            addresses.append(bytes.fromhex("8000000180000006"))
        if (data[:-1] != expected or raw[6:8] != metas or raw[8:] != addresses
                or moved != (",".join(keys) if append == "1" else "")):
            sys.exit(f"Review removal state {row!r}")
        for i, node in enumerate(raw[:6]):
            deleted = i + 10 in removed
            suffix = (b"\0\0", b"", b"\1", bytes([0, 4, 0, 0, 1, 0 if i % 3 else 2]))[layout]
            if deleted and layout in (1, 2):
                suffix = b"\0\0"
            if node != bytes([0, 2, 0, 0, 0, (i % 3)*2, 20+2*i, deleted]) + suffix:
                sys.exit(f"Review removal node {i} {row!r}")
    if len(seen) != 1392:
        sys.exit(f"Review removal coverage {len(seen)}")
    print("PASS 1392 removal states including 48 rejected commits after invalid node addresses")


def compare(oracle, executable, *prefix):
    identity = subprocess.check_output(["dotnet", str(oracle), "reference"], timeout=30).split()
    if identity[::2] != [b"1.149.2026.1227", b"release"]:
        sys.exit(f"Review vector reference {identity}")
    print("Vector reference", *[s.decode("ascii") for s in identity])
    net = subprocess.check_output(["dotnet", str(oracle), "vector-members"], timeout=480).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=600).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review vector sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    blocks.update(bounds_cases(oracle, executable, *prefix, blocks=blocks))
    blocks.update(special_cases(oracle, executable, *prefix))
    blocks.update(width_cases(oracle, executable, *prefix))
    blocks.update(interrupted_batches(oracle, executable, *prefix))
    blocks.update(batch_boundaries(oracle, executable, *prefix))
    blocks.update(retry_cases(oracle, executable, *prefix))
    blocks.update(mark_cases(oracle, executable, *prefix))
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"defaults": 2, "clone": 490, "params": 840, "bind": 27, "quant": 180,
                  "boundary": 420, "after": 420, "bounds-add": 140, "counts": 189, "all": 378, "ids": 378,
                  "query": 1890, "insert": 54, "entry": 42, "fresh": 42, "life": 768,
                  "meta": 540, "visible": 144, "directory": 192,
                  "read-all": 240, "read-ids": 240, "read-query": 240,
                  "dimensions": 1536, "query-norm": 180, "query-special": 864,
                  "width-try": 512, "width-file": 1008,
                  "failed-write": 108, "failed-read": 108,
                  "batches-write": 24, "batches-read": 24,
                  "retry-write": 204, "retry-read": 204, "retry-remove": 48, "retry-removed": 48,
                  "marks-write": 288, "marks-read": 144, "marks-commit": 132, "marks-address": 96, "marks-empty": 144,
                  "chain-write": 84, "chain-read": 84,
                  "empty-point": 144, "null-point": 60, "null-query": 144, "coordinate-bytes": 216,
                  "stored-special": 1120, "remove-batch": 1392, "entry-check": 1536,
                  "ieee-insert": 280, "ieee-extend": 560, "ieee-edges": 4116, "ieee-quant": 2688,
                  "defer0": 36, "defer1": 36, "defer2": 36, "defer3": 6, "defer4": 6, "defer5": 6}:
        sys.exit(f"Review vector observations {counts}")
    check_removal_batches(blocks["remove-batch"])
    check_entry_nodes(blocks["entry-check"])
    print(f"Verified {sum(counts.values())} vector samples across {len(blocks)} blocks")
    scheduling(oracle, executable, *prefix)
    return fingerprints(blocks)


def scheduling(oracle, executable, *prefix):
    identity = subprocess.check_output(["dotnet", str(oracle), "reference"], timeout=30).split()
    if identity[::2] != [b"1.149.2026.1227", b"release"]:
        sys.exit(f"Review vector scheduling reference {identity}")
    samples = []
    for option in ([], ["dirty"]):
        workers = subprocess.check_output(["dotnet", str(oracle), "vector-schedule", *option],
                                         env={**os.environ, "DOTNET_PROCESSOR_COUNT": "2"},
                                         timeout=120).splitlines()
        if len(workers) != 6 or [line.split()[0] for line in workers[::2]] != [b"m", b"d", b"r"]:
            sys.exit(f"Review vector worker visibility {workers}")
        for line in workers[::2]:
            print(line.decode("ascii"))
        samples.extend(workers[1::2])
    actual = subprocess.check_output([*prefix, str(executable), "schedule"], timeout=180).splitlines()
    expected = [f"schedule {m} {flag} [1, 3] [1, 3] [1, 2, 3, 4]".encode()
                for m in "mdr" for flag in ("false", "true")]
    if sorted(samples) != sorted(expected) or actual != expected:
        sys.exit(f"Review HNSW snapshots: .NET {samples}, Rust {actual}")
    print("PASS 1.149 HNSW two-worker deletion filters and rollback in memory, on disk and remote")


def fingerprints(blocks):
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    args = sys.argv[1:]
    if args[0] == "--bounds":
        bounds_cases(*args[1:])
    elif args[0] == "--schedule":
        scheduling(*args[1:])
    elif args[0] == "--widths":
        width_cases(*args[1:])
        interrupted_batches(*args[1:])
    elif args[0] in ("--report", "--batches", "--retries", "--marks"):
        if args[0] == "--report":
            result = compare(*args[2:])
        else:
            collect = {"--batches": batch_boundaries, "--retries": retry_cases, "--marks": mark_cases}[args[0]]
            result = fingerprints(collect(*args[2:]))
        Path(args[1]).write_text(json.dumps(result, sort_keys=True), encoding="utf-8")
    else:
        compare(*args)
