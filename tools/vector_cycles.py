"""Observe rollback and a second commit. Compare both readers on each file."""
from pathlib import Path
import shutil
import subprocess
import sys


def compare(folder, oracle):
    folder = Path(folder).resolve()
    commands = {"net": ["dotnet", oracle, "vector-cycles"],
                "rust": [str(folder / "vector.exe"), "cycles"]}
    readers = ("net", "rust")

    def run(engine, *args):
        lines = subprocess.check_output([*commands[engine], *args], timeout=180).decode().splitlines()
        result = {}
        for line in lines:
            name, phase, state = line.split(" ", 2)
            if (name, phase) in result or "error" in state:
                raise ValueError(line)
            result[name, phase] = state
        return result

    # Each flush must preserve reachability in the next transaction.
    cases = [f"{kind}-{trigger}-{size}" for kind in "fd" for size in (2, 3, 7)
             for trigger in ("batch", "reuse", "restart", "search", "remove")]
    keys = {(n, p) for n in cases for p in ("same", "fresh", "raw")}
    keys.update((n, "trigger") for n in cases if "-search-" in n)
    for engine in commands:
        rows = run(engine, str(folder / ("entry-" + engine)), "entry")
        if set(rows) != keys:
            raise ValueError(("entry coverage", engine, set(rows) ^ keys))
        if engine == "net":
            baseline = rows
        elif rows != baseline:
            diff = [(k, v, rows[k]) for k, v in baseline.items() if v != rows[k]]
            raise ValueError(("entry graph", len(diff), diff[:2]))
        for name in cases:
            _, trigger, size = name.split("-")
            full = list(range(1, int(size) + 1))
            for phase in ("same", "fresh"):
                actual = sorted(map(int, rows[name, phase][1:-1].split(",")))
                if actual != full:
                    raise ValueError(("entry reachability", engine, name, phase, actual))
            if trigger == "search" and rows[name, "trigger"] != "[1]":
                raise ValueError(("entry search", engine, name))
            fields = dict(pair.split("=") for pair in rows[name, "raw"][1:-1].split(","))
            if len(fields) != 3 * int(size) + 1:
                raise ValueError(("entry storage", engine, name, len(fields)))
        print(f"PASS entry cache {engine} {len(rows)} results over {len(cases)} tables")

    # Replace [1,0] with [0,1] under the same ID. Check both versions
    # independently of the CLR comparison, including the second search.
    for engine in commands:
        db = str(folder / ("coords-" + engine))
        observed = run(engine, db, "coords")
        rows = run("net", db, "coords-read")
        if rows != run("rust", db, "coords-read") or len(rows) != 24:
            raise ValueError(("coordinate file readers", engine))
        expected = {}
        for kind in "fd":
            for warm in ("cold", "warm"):
                for state in ("pending", "flush"):
                    name = f"{kind}-{warm}-{state}"
                    old = "x/x/x/x"
                    changes = dict(draft="y/y/y/y", rollback=old, first="[x]", after=old,
                                   second="[x]", commit=old, fresh=old, reopen="[x]")
                    if warm == "warm":
                        changes["seed"] = old
                    if state == "flush":
                        changes["trigger"] = "[y]"
                    expected.update({(name, k): v for k, v in changes.items()})
                    if not rows.get((name, "raw"), "").startswith("[02"):
                        raise ValueError(("missing coordinates table", engine, name))
        if observed != expected or {k: v for k, v in rows.items() if k[1] != "raw"} != {
                k: v for k, v in expected.items() if k[1] in ("fresh", "reopen")}:
            raise ValueError(("coordinate cycles", engine, len(observed), [
                (k, v, observed.get(k)) for k, v in expected.items() if observed.get(k) != v][:4]))
        if engine == "net":
            stored = rows
        elif rows != stored:
            raise ValueError(("coordinate storage", [(k, v, rows.get(k)) for k, v in stored.items()
                                                       if rows.get(k) != v][:2]))
        print(f"PASS coordinate cycles {engine} {len(observed)} results, 8 tables both readers")

    names = [f"{kind}{seed}{draft}{after}" for kind in "fd" for seed in range(3)
             for draft in (1, 2, 3) for after in range(4)]
    affected = {n for n in names if n[1] != "0" and n[2] == "3"}

    def model(name, phase, action=None):
        _, seed, _, after = name
        live = set(range(1, int(seed) + 1))
        stored = live.copy()
        deleted = 0
        edits = [] if phase == "rollback" else [int(after)]
        if action and name in affected:
            edits.append({"replace": 1, "insert": 2, "remove": 3}[action])
        for op in edits:
            if op == 3:
                deleted += 1 in live
                live.discard(1)
            elif op:
                deleted += op in live
                live.add(op)
                stored.add(op)
        state = f"{len(live)}/{deleted}:[{','.join(map(str, sorted(live)))}]"
        return state, live, stored

    def equal(label, expected, actual):
        if actual != expected:
            diff = [(k, expected.get(k), actual.get(k)) for k in expected.keys() | actual.keys()
                    if expected.get(k) != actual.get(k)]
            raise ValueError((label, len(diff), diff[:2]))

    def check_reads(db, baseline, action=None):
        # The same rows must be readable by both engines after every handoff.
        for mode, labels in (("read", ("fresh",)), ("raw", ("raw",)),
                             ("ids", ("ids-live", "scan-live", "ids-all", "scan-all")),
                             ("search", ("live", "all"))):
            expected = {}
            for name in names:
                state, live, stored = model(name, "fresh", action)
                if mode == "read":
                    expected[name, "fresh"] = state
                elif mode == "ids":
                    coords = "3F800000.00000000" if name[0] == "f" else "3FF0000000000000.0000000000000000"
                    for phase in labels:
                        available = live if phase.endswith("live") else stored
                        order = (2, -1, 1, 2, 1) if phase.startswith("ids") else (1, 2)
                        values = ",".join(f"{i}/{coords}" for i in order if i in available)
                        expected[name, phase] = "[" + values + "]"
            for reader in readers:
                actual = run(reader, str(db), mode)
                label = (db.name, reader, mode)
                if mode in ("read", "ids"):
                    equal(label, expected, actual)
                if set(actual) != {(n, p) for n in names for p in labels}:
                    raise ValueError(("missing data", label))
                if mode == "search":
                    for (n, phase), hits in actual.items():
                        _, live, stored = model(n, "fresh", action)
                        ids = live if phase == "live" else stored
                        zero = "0" * (8 if n[0] == "f" else 16)
                        if (not hits.startswith("[") or not hits.endswith("]")
                                or sorted(hits[1:-1].split(",") if hits != "[]" else [])
                                != [f"{i}/{zero}" for i in sorted(ids)]):
                            raise ValueError((label, n, phase, ids, hits))
                equal(label, baseline.setdefault(mode, actual), actual)

    baseline = {}
    expected = {(n, p): model(n, p)[0] for n in names for p in ("rollback", "commit", "fresh")}
    for engine in commands:
        db = folder / ("cycles-" + engine)
        equal((engine, "memory"), expected, run(engine))
        equal((engine, "disk"), expected, run(engine, str(db)))
        check_reads(db, baseline)
        print(f"PASS {engine} 216 rollback states in memory and on disk, 72 raw, 288 ID and 144 search results")

    for action in ("insert", "replace", "remove"):
        baseline = {}
        expected = {(n, action): model(n, "fresh", action)[0] for n in affected}
        for source in readers:
            for writer in readers:
                target = folder / f"follow-{action}-{source}-{writer}"
                shutil.copytree(folder / ("cycles-" + source), target)
                equal(target.name, expected, run(writer, str(target), action))
                check_reads(target, baseline, action)
        print(f"PASS {action} after rollback, {len(expected)} changes per route A-D, both readers")



if __name__ == "__main__":
    compare(*sys.argv[1:])
