"""Compare raw mutations, null arguments and point lookups with DBreeze.Net8."""
from collections import defaultdict
import hashlib
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix, blocks_only=False):
    expected={"get":576, "view":576, "core":576, "part2":212, "part0":210, "part1":210,
              "rename1":142, "rename0":141, "add3":133, "remove1":78, "add0":66,
              "add1":66, "add2":66, "remove0":39, "clear":32, "tiny":168, "insert-block":2340, "select-block":6310, "block-header":16,
              "root-add":112, "root-error":80, "root-rollback":80, "root-remove":80,
              "root-move":80, "root-save":80, "root-part":64, "root-commit":48,
              "root-rename":32, "root-clear":32, "root-edit":16, "root-prepare":16, "root-abort":16}
    args = ["--blocks"] if blocks_only else []
    if blocks_only:
        expected = {k: v for k, v in expected.items() if "block" in k}
    net = subprocess.check_output(["dotnet", str(oracle), "crud-cases", *args], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), *args], timeout=240).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review crud sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review crud observations {counts}")
    print(f"Verified {sum(counts.values())} crud samples across {len(counts)} blocks")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


if __name__ == "__main__":
    only = sys.argv[1:2] == ["--blocks"]
    compare(*sys.argv[2 if only else 1:], blocks_only=only)
