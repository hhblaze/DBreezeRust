"""Compare InsertPart overloads, addresses and committed results against DBreeze.Net8."""
from collections import defaultdict
import hashlib
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix):
    expected={f"{table}{api}":720 for table in ("main","child") for api in range(3)}
    expected.update({"commit-main":18,"commit-child":18})
    net = subprocess.check_output(["dotnet", str(oracle), "partial-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=240).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review partial sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review partial observations {counts}")
    print(f"Verified {sum(counts.values())} partial samples across {len(counts)} blocks")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
