"""Validate CLR WABI writes, ID mappings, searchables and migration."""
from collections import Counter, defaultdict
from hashlib import sha256
from itertools import zip_longest
from pathlib import Path
from uuid import uuid4
import subprocess
import sys


def cycles():
    # Keep known losses separate. A missing list on the second commit,
    # or a missing subsequent write after rollback, cannot count as a match.
    for enc in (0, 1):
        red = f"[01=726564] [01] {enc} 1 1"
        empty = "[] [] 0 0 0"
        for op in range(6):
            tag = f"cycle {enc} {op} ok {red if op < 4 else empty} "
            if op < 2:
                clr, native = f"[01=] [01] {enc} 1 1", red
            elif op < 4:
                clr = f"[02=626C7565|01=|02=626C7565] [02,01] {enc} 2 2"
                native = clr.replace("01=|", "01=726564|")
            else:
                clr, native = empty, f"[02=626C7565|02=626C7565] [02] {enc} 1 1"
            yield (tag + clr).encode(), (tag + native).encode()


def indicators(oracle, executable, *prefix):
    net = ["dotnet", str(oracle), "text-indicators"]
    rust = [*prefix, str(executable), "indicators"]

    def run(command, *args):
        return subprocess.check_output([*command, *args], timeout=360).splitlines()

    def compare_rows(label, expected, actual):
        for i, (a, b) in enumerate(zip_longest(expected, actual)):
            if a != b:
                sys.exit(f"Review WABI indicator {label} {i}, expected {a!r}, got {b!r}")

    records = run(net)
    compare_rows("memory", records, run(rust))
    blocks = defaultdict(list)
    phases = defaultdict(list)
    for line in records:
        name, flag, use, later, op, phase, words, hits, stored, ids, tokens, raw, links = line.split()
        marker = 1 if int(flag) == 0 and int(use) else int(flag)
        if int(stored) != marker or ids != b"1" or tokens != b"1":
            sys.exit(f"Review WABI indicator fields {line!r}")
        if use == later == b"0":
            phases[phase.decode()].append(line)
        blocks[name.decode()].append(line)
    if {k: len(v) for k, v in phases.items()} != dict(create=24, extend=24, verify=24):
        sys.exit("Review WABI reference phases")
    # Use the same files in successive processes. Also reopen without
    # a transform to check exception timing and negative signed markers.
    folder = Path(".artifacts") / ("text-indicators-" + uuid4().hex)
    for route in ("NRN", "RNR", "RRN", "NNR"):
        path = (folder / route).as_posix()
        for engine, phase in zip(route, ("create", "extend", "verify")):
            result = run(net if engine == "N" else rust, phase, path)
            compare_rows(f"{route} {phase}", phases[phase], result)
        missing = run(net if route[-1] == "N" else rust, "missing", path)
        if route == "NRN":
            if len(missing) != 24:
                sys.exit("Review missing WABI provider count")
            for line in missing:
                fields = line.split()
                if int(fields[1]) > 0:
                    if fields[5:7] != [b"Exception", b"[Exception]"] or fields[-1] != b"Exception":
                        sys.exit(f"Review missing WABI provider {line!r}")
                elif fields[-1] != b"ok" or b"Exception" in line:
                    sys.exit(f"Review plaintext WABI read {line!r}")
            blocks["indicator-missing"] = missing
        compare_rows(f"{route} missing", blocks["indicator-missing"], missing)
        print(f"PASS {route} WABI indicators, 24 tables, 96 results including absent provider")
    return blocks


def repair(current, executable, *prefix):
    commands = {"N": ["dotnet", str(current), "text-repair"],
                "R": [*prefix, str(executable), "repair"]}
    folder = Path(".artifacts") / "wabi-repair" / uuid4().hex
    for cipher in "01":
        for route in ("NRN", "RNR", "NNR", "RRN"):
            path = (folder / (cipher + "-" + route)).as_posix()
            for engine, action in zip(route, ("write", "read", "read")):
                cmd = [*commands[engine], action, cipher, path]
                result = subprocess.check_output(cmd, timeout=90).splitlines()
                expected = b"pending=1 marker=1" if action == "write" else b"pending=0 hits=2,1"
                if result != [expected]:
                    sys.exit(f"WABI repair {cipher} {route} {action} {result!r}")
    print("PASS 8 WABI failed workers, block repairs and cross-engine reopens")


def history_blocks(net, rust, executable, *prefix):
    from text_cycles import CURRENT
    # 1.144 repairs malformed UTF-16 before deduplication and ordinal sorting.
    # Check every layout row against it, retaining the frozen 1.143 API hashes.
    layout = subprocess.check_output(["dotnet", str(CURRENT), "text-layout"], timeout=360).splitlines()
    changes = Counter()
    rows = iter(layout)
    known = list(cycles())
    if list(zip(net[:len(known)], rust[:len(known)])) != known:
        sys.exit("Review repeated CLR WABI commits, rollback and subsequent writes")
    blocks = defaultdict(list)
    # The current DLL rejects damaged headers before the layout dump.
    # Broken deferred rows require explicit repair before the worker can finish.
    frames = subprocess.check_output(["dotnet", str(CURRENT), "text-frames"], timeout=360).splitlines()
    if Counter(row.split(b" ", 1)[0] for row in frames) != {b"metadata": 512, b"framing": 152}:
        sys.exit("Review 1.149 WABI frame coverage")
    offset = len(known)
    historical = net[offset:offset + 512 + 222]
    for row in historical:
        blocks[row.split(None, 1)[0].decode("ascii")].append(row)
    for i, (a, b) in enumerate(zip_longest(frames, rust[offset:offset + len(frames)])):
        if a != b:
            sys.exit(f"Review WABI frame {i}, .NET 1.149 {a!r}, Rust {b!r}")
    print("PASS 512 metadata and 152 frame results with 1.149")
    repair(CURRENT, executable, *prefix)
    for i, (a, b) in enumerate(zip_longest(net[offset + len(historical):], rust[offset + len(frames):])):
        if a is None or b is None:
            sys.exit(f"Missing text write {i}")
        group = a.split(None, 1)[0].decode("ascii")
        expected = a
        if group.startswith("wire-") or group in ("refs", "bitmap"):
            expected = next(rows, None)
            if expected != a:
                changes[group] += 1
        if expected != b:
            sys.exit(f"Review text write {i}, .NET {expected!r}, Rust {b!r}")
        blocks[group].append(a)
    if len(layout) != 752 or next(rows, None) is not None or changes != {
            "wire-insert": 16, "wire-append": 32, "wire-remove": 12,
            "wire-clear": 8, "refs": 16, "bitmap": 16}:
        sys.exit(f"Review WABI 1.143 to 1.149 layout changes {changes}")
    print("PASS 752 WABI 1.149 layout records including 100 changes from 1.143")
    return blocks


def compare(oracle, executable, *prefix, cycle_files=False, history=False):
    from text_cycles import check_reference, compare as compare_cycles

    check_reference(oracle, history)
    net = subprocess.check_output(["dotnet", str(oracle), "text-writes"], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=900).splitlines()
    if history:
        blocks = history_blocks(net, rust, executable, *prefix)
    else:
        # Validate both the immediate read and the fresh transaction for each repeat.
        expected = [ordinary for _, ordinary in cycles()]
        if net[:len(expected)] != expected:
            sys.exit("Review 1.149 WABI repeated commits and rollback")
        blocks = defaultdict(list)
        for i, (a, b) in enumerate(zip_longest(net, rust)):
            if a != b:
                sys.exit(f"Review text write {i}, .NET {a!r}, Rust {b!r}")
            if i >= len(expected):
                blocks[a.split(None, 1)[0].decode("ascii")].append(a)
        print(f"PASS {len(net)} WABI writes including 12 repeat cases, 664 frame and metadata rows and 752 layout rows")
        repair(oracle, executable, *prefix)
    blocks.update(indicators(oracle, executable, *prefix))
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"settings": 10, "limit": 26, "migrate": 80, "empty": 72, "fresh": 4,
                  "read": 4, "undo": 8, "insert": 240, "append": 240, "remove": 240,
                  "clear": 240, "flag": 240, "wire-insert": 128, "wire-append": 192,
                  "wire-remove": 64, "wire-clear": 64, "refs": 152, "bitmap": 152,
                  "framing": 222 if history else 152, "metadata": 512, "indicator-insert": 120,
                  "indicator-read": 96, "indicator-append": 24, "indicator-remove": 24,
                  "indicator-clear": 24, "indicator-missing": 24}:
        sys.exit(f"Review text write observations {counts}")
    blocks.update(compare_cycles(oracle, executable, *prefix, disk=cycle_files, history=history))
    print(f"Verified {sum(map(len, blocks.values()))} text write samples across {len(blocks)} blocks")
    if history:
        print("KNOWN FAILURE .NET 1.143 repeated commit loses WABI terms, rollback can lose subsequent writes")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    args = sys.argv[1:]
    history = args[:1] == ["--history"]
    if history:
        args.pop(0)
    compare(*args, cycle_files=True, history=history)
