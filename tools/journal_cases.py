"""Compare standalone journal snapshots, duplicate names, retries and disposal."""
from collections import defaultdict
from hashlib import sha256
from itertools import zip_longest
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
from uuid import uuid4


def linked_journals(oracle, executable):
    """Run separately with permission to create hard links on Windows."""
    root = Path(".artifacts/journal-recovery") / uuid4().hex
    root.mkdir(parents=True)
    net = ["dotnet", str(oracle)]
    template = root / "empty"
    subprocess.run(net + ["journal", "create", str(template)], check=True, timeout=60)
    marked = shutil.copytree(template, root / "marked")
    if subprocess.run(net + ["journal", "marked", str(marked)], timeout=60).returncode != 86:
        sys.exit("Missing durable journal decision")
    clean = shutil.copytree(template, root / "clean")
    subprocess.run(net + ["journal", "old", str(clean)], check=True, timeout=60)
    files = ["_DBreezeTranJrnl" + suffix for suffix in ("", ".rol", ".rhp")]
    for engine, reader, peer in [("net", net + ["journal-recheck"], [str(executable), "--recheck"]),
                                 ("rust", [str(executable), "--recheck"], net + ["journal-recheck"])]:
        folder = root / engine
        aliases = []
        expected = []
        for seed in (clean, template, marked):
            for mask in range(1, 8):
                name = f"{seed.name}-{mask}"
                db = shutil.copytree(seed, folder / name)
                expected.append(f"{name} " + ("7,7" if seed == marked else "3,3"))
                for bit, file in enumerate(files):
                    if mask & (1 << bit):
                        alias = root / f"{engine}-{name}-{file}"
                        os.link(db / file, alias)
                        aliases.append((alias, db / file, (seed / file).read_bytes()))
        for command in (reader, peer):
            rows = subprocess.check_output(command + [str(folder)], timeout=180).decode().splitlines()
            if rows != sorted(expected):
                sys.exit(f"Review linked journal recovery {folder}: {rows}")
            for alias, current, data in aliases:
                if alias.samefile(current) or alias.read_bytes() != data:
                    sys.exit(f"Journal alias not preserved independently: {alias}")
        print(f"PASS {engine} {len(expected)} journal recoveries, {len(aliases)} independent aliases and peer reads")


def recover(oracle, executable, *prefix):
    source = Path(".artifacts/journal-recovery") / uuid4().hex
    source.mkdir(parents=True)

    def stage(seed, action, code=0):
        run = subprocess.run(["dotnet", str(oracle), "journal", action, str(source / seed)], timeout=60)
        if run.returncode != code:
            sys.exit(f"Review journal setup {seed} {action} exit {run.returncode}")

    # Use the owning engine. Capture results before the peer reads any files.
    ordered = {"start": 2, "end": 2, "legacy": 2, "after": 3, "item": 1,
               "repeat": 3, "reverse": 1, "utf8": 2, "null": 2}
    modes = ["all", "partial", "legacy", "xml", "both", "invalid", "empty", "prepared"]
    seeds = modes + ["order-" + key for key in ordered]
    for seed in seeds:
        stage(seed, "create")
        if seed != "empty":
            action = {"all": "marked", "partial": "partial"}.get(seed, "prepared")
            stage(seed, action, 86)
            if action == "prepared" and seed != "prepared":
                stage(seed, "seed-" + seed)
        folder = source / seed
        header = (folder / "_DBreezeTranJrnl").read_bytes()
        flags = [int.from_bytes(p.read_bytes(), "big") > 2**63 for p in sorted(folder.glob("[0-9]*.rhp"))]
        count = ordered[seed[6:]] if seed.startswith("order-") else {"both": 2, "empty": 0, "prepared": 0}.get(seed, 1)
        if (int.from_bytes(header[7:15], "big") != count
                or flags != {"partial": [False, True], "empty": [False, False]}.get(seed, [True, True])):
            sys.exit(f"Unexpected pre-recovery journal {folder} {flags}")

    copies = ["missing-first", "missing-last", "missing-both", "no-data", "no-helper", "short",
              "undo-small", "undo-limit", "undo-large", "undo-zero", "undo-bare", "zero-data", "no-undo"]
    for case in copies:
        db = shutil.copytree(source / "all", source / ("order-" + case))
        if case in ("missing-first", "missing-both"):
            for path in db.glob("10000001*"):
                path.unlink()
        if case in ("missing-last", "missing-both"):
            for path in db.glob("10000002*"):
                path.unlink()
        if case == "no-data":
            (db / "10000002").unlink()
        if case == "zero-data":
            (db / "10000002").write_bytes(b"")
        if case == "no-undo":
            (db / "10000002.rol").unlink()
        marker = db / "10000002.rhp"
        if case in ("no-helper", "undo-bare"):
            marker.unlink()
        if case == "short":
            marker.write_bytes(marker.read_bytes()[:3])
        if case == "undo-zero":
            marker.write_bytes((2**63).to_bytes(8, "big"))
        if case.startswith("undo-"):
            with (db / "10000002.rol").open("r+b") as undo:
                undo.truncate({"undo-small": 131071, "undo-limit": 131072}.get(case, 131073))
    for engine in ("net", "rust"):
        for prefix_name in ("d-", "r-"):
            for seed in seeds + ["order-" + case for case in copies]:
                shutil.copytree(source / seed, source / engine / (prefix_name + seed))

    routes = [f"route route-{route}-{seed} InvalidOperationException True 0 3,3"
              for route in ("01", "10", "11")
              for seed in ("all", "order-reverse", "partial", "order-end", "empty")]
    results = {"recover": [], "order": [], "route": [s.encode() for s in routes]}
    names = sorted(p.name for p in (source / "net").iterdir())
    rejected = {"invalid", "order-after", "order-end", "order-item", "order-legacy",
                "order-no-data", "order-null", "order-start", "order-utf8", "order-zero-data"}

    def snapshot(db):
        return {p.name: p.read_bytes() for p in db.iterdir()}

    def resolve(name):
        mode = name[2:]
        expected = snapshot(source / mode)
        if mode in rejected or name.startswith("r-order-missing-"):
            return expected, None
        expected["_DBreezeTranJrnl"] = bytes(64)
        for suffix in (".rol", ".rhp"):
            expected["_DBreezeTranJrnl" + suffix] = b""
        values = {"legacy": "3,7", "xml": "7,3", "empty": "3,3", "prepared": "3,3",
                  "order-missing-first": "missing,7", "order-missing-last": "7,missing",
                  "order-missing-both": "missing,missing"}.get(mode, "7,7")
        for table, value in zip(("10000001", "10000002"), values.split(",")):
            if value != "7":
                continue
            helper = table + ".rhp"
            undo = table + ".rol"
            expected.setdefault(undo, b"")
            if expected.setdefault(helper, b""):
                expected[helper] = (2**63).to_bytes(8, "big")
                if len(expected[undo]) >= 131072:
                    expected[undo] = b""
        return expected, values

    net = ["dotnet", str(oracle)]
    rust = [*prefix, str(executable)]
    # Capture both results before either peer opens a table. A normal open
    # can roll back helpers left prepared in the legacy and XML cases.
    for engine, command, error in [
            ("net", net + ["journal-recover"], "DBreezeException"),
            ("rust", rust + ["--recover"], "InvalidDataException")]:
        lines = subprocess.check_output(command + [source.as_posix()], timeout=360).decode().splitlines()
        if lines[len(names):] != routes:
            sys.exit(f"Review journal routing {engine} {source}: {lines[len(names):]}")
        checks = []
        for name, line in zip(names, lines):
            expected, values = resolve(name)
            folder = source / engine / name
            status = "ok" if values else error
            if line != f"{name} {status}":
                sys.exit(f"Review journal {folder}: {line} expected {status}")
            actual = snapshot(folder)
            if actual != expected:
                differences = [(k, len(actual.get(k, b"")), len(expected.get(k, b"")))
                               for k in sorted(actual.keys() | expected.keys()) if actual.get(k) != expected.get(k)]
                sys.exit(f"Review journal bytes {folder}: {differences}")
            if values:
                shutil.copytree(folder, source / ("verified-" + engine) / name)
                checks.append(f"{name} {values}")
            if engine == "net":
                group = "order" if name[2:].startswith("order-") else "recover"
                sizes = [len(expected.get("10000002" + suffix, b"")) for suffix in (".rhp", ".rol")]
                results[group].append(f"{group} {line} {values or '-'} {sizes[0]} {sizes[1]}".encode())
        peer = rust + ["--recheck"] if engine == "net" else net + ["journal-recheck"]
        reads = subprocess.check_output(peer + [(source / ("verified-" + engine)).as_posix()],
                                        timeout=180).decode().splitlines()
        if reads != checks:
            sys.exit(f"Review peer reads of {engine} recovery {source}: {reads}")
        print(f"PASS {engine} {len(names)} recovery file sets, {len(checks)} peer reads, "
              f"{len(names)-len(checks)} unchanged refusals, {len(routes)} protected redirects")
    return results


def compact(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "journal-compact"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--compact"], timeout=180).splitlines()
    expected = [f"compact False {queued} DBreezeException True".encode() for queued in (False, True)]
    expected += [f"compact True {queued} root root root root {2+queued}".encode() for queued in (False, True)]
    if net != expected or rust != expected:
        sys.exit(f"Review standalone journal size .NET {net!r}, Rust {rust!r}")
    print("PASS disk owner lock and remote application callbacks without physical decisions")
    return net


def reset_failures(oracle, executable, *prefix):
    """Neither shared ownership nor a rejected rebind may send a packet."""
    events = ["1", "9.0.8", "7.0.64", "3", "1", "4.0.64.0", "7.0.64", "7.0.64", "2"]
    groups = {"reset-error": [], "reset-redirect": []}
    for pos in range(-1, len(events)):
        cmd = "0" if pos < 0 else events[pos].partition(".")[0]
        skip = sum(event.partition(".")[0] == cmd for event in events[:pos])
        for fault in ([0] if pos < 0 else [1, 2, 3]):
            for group, result in (("reset-error", "ok"), ("reset-redirect", "InvalidOperationException")):
                groups[group].append(f"{group} {cmd} {skip} {fault}  True - {result}".encode())
    traces = groups["reset-error"] + groups["reset-redirect"]
    for cmd in (["dotnet", str(oracle), "journal-reset-failures"], [*prefix, str(executable), "--reset-failures"]):
        actual = subprocess.check_output(cmd, timeout=180).splitlines()
        for a,b in zip_longest(actual, traces):
            if a != b:
                sys.exit(f"Review {cmd[-1]} journal reset {a!r}, expected {b!r}")
    for name, lines in groups.items():
        digest = sha256(b"\n".join(lines)).hexdigest()
        print(f"PASS {len(lines)} remote journal traces and reopens for {name}, SHA-256 {digest}")
    return groups


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "journal-cases"], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=480).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review journal sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"shared": 28, "redirect": 12, "live-failure": 12, "remote-reset": 36, "remote-reopen": 36,
                  "open": 5, "group": 32, "numbers": 1, "name": 11,
                  "bad-target": 1, "late": 1, "retry": 2, "closed": 3}:
        sys.exit(f"Review journal observations {counts}")
    expected = [f"live-failure {n} {failure} ok 0  True ok ok".encode()
                for n in (0, 3, 9) for failure in range(1, 5)]
    if blocks["live-failure"] != expected:
        sys.exit("Review journal constructor errors and subsequent commits")
    redirects = [f"redirect {start} {deep} {missing} InvalidOperationException 0 True {2+missing} {3+missing}".encode()
                 for start in range(3) for deep in range(2) for missing in range(2)]
    if blocks["redirect"] != redirects:
        sys.exit("Review journal binding and owner commits")
    if (blocks["late"] != [b"late InvalidOperationException InvalidOperationException 6"]
            or blocks["retry"] != [b"retry IOException 11 True", b"retry ok 12 True"]
            or blocks["closed"] != [b"closed ok 6 545", b"closed ObjectDisposedException", b"closed ok 6"]):
        sys.exit("Review journal registration, resumption and disposal")
    for i, (state, values) in enumerate(zip(blocks["remote-reset"], blocks["remote-reopen"])):
        folder, seed, tables, action = (0, 3, 9)[i//12], (i//6)%2, (i//3)%2+1, i%3
        tag = f"{folder} {seed} {tables} {action}"
        opened = ("skipped 0", "ok 0", "ok 1")[action]
        a, b = 2, 13 * seed if tables == 1 else 3
        if (state != f"remote-reset {tag} {opened} ok True -".encode() or
                values != f"remote-reopen {tag} {bool(a)} {a} {bool(b)} {b}".encode()):
            sys.exit(f"Review standalone remote recovery {tag} {state!r} {values!r}")
    blocks["compact"] = compact(oracle, executable, *prefix)
    blocks.update(recover(oracle, executable, *prefix))
    blocks.update(reset_failures(oracle, executable, *prefix))
    print(f"Verified {sum(map(len,blocks.values()))} journal samples across {len(blocks)} blocks")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    if sys.argv[1:2] == ["--links"]:
        linked_journals(*sys.argv[2:])
    elif sys.argv[1:2] == ["--report"]:
        result = compare(*sys.argv[3:])
        Path(sys.argv[2]).write_text(json.dumps(result, sort_keys=True), encoding="utf-8")
    elif sys.argv[1:2] == ["--compact"]:
        compact(*sys.argv[2:])
    elif sys.argv[1:2] == ["--recover"]:
        recover(*sys.argv[2:])
    elif sys.argv[1:2] == ["--reset-failures"]:
        reset_failures(*sys.argv[2:])
    else:
        compare(*sys.argv[1:])
