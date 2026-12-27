"""Compare nested table handles, slots, key errors and rollback scope."""
from collections import defaultdict
from hashlib import sha256
from itertools import zip_longest
import subprocess
import sys


def check_result(row):
    """Check data and slot ownership independently of a pairwise comparison."""
    parts = row.decode("ascii").split()
    group = parts[0]
    expected = None
    if group in ("slot", "depth") and int(parts[4]) >= 4:
        expected = ["10:0"] * (6 if group == "slot" else 4)
    elif group == "add" and int(parts[2]) >= 2:
        expected = ["ArgumentOutOfRangeException"] * 3 + ["1/1/2"]
    elif group in ("fail", "stored", "scope", "result"):
        op, child = map(int, parts[2:4])
        if group in ("scope", "result"):
            expected = (["DBreezeException"] if group == "scope" else []) + [
                "5", "3" if op == 1 else "2", "112", "222" if op else "0",
                "333" if op < 2 else "0", "556"]
        else:
            expected = (["DBreezeException" if op < 2 else "10:0"] if group == "fail" else []) + [
                "5", "3" if op >= 2 and child else "2"]
    elif group == "lease":
        # Read handles cannot inhibit overwrites. An explicit writer flag
        # applies to the first write only, even when the handle is kept.
        expected = ["1" if parts[3] == "0" else "0", "12" if int(parts[5]) % 2 else "13", "1"]
    if expected is not None and parts[-len(expected):] != expected:
        sys.exit(f"Review nested state {row!r}, expected {expected}")


def compare(oracle, executable, *prefix, history=False):
    net = subprocess.check_output(["dotnet", str(oracle), "nested-members"], timeout=360).splitlines()
    args = ["--history"] if history else []
    rust = subprocess.check_output([*prefix, str(executable), *args], timeout=480).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review nested sample {i}, .NET {a!r}, Rust {b!r}")
        if not history:
            check_result(a)
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"absent": 24, "open": 6, "slot": 96, "invalid": 72, "add": 12,
                  "depth": 96, "writekey": 48, "fail": 24, "stored": 24,
                  "scope": 24, "result": 24, "lease": 360}:
        sys.exit(f"Review nested observations {counts}")
    print(f"Verified {len(net)} nested samples across {len(blocks)} blocks")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    historical = sys.argv[1:2] == ["--history"]
    compare(*sys.argv[2 if historical else 1:], history=historical)
