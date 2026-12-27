"""Compare object metadata, addresses, errors and index keys through commit."""
from collections import defaultdict
from hashlib import sha256
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "object-members"], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=480).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review object sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"default": 16, "fields": 16, "index": 54, "input": 96, "alias": 36,
                  "lookup": 60, "zero": 12, "create": 288, "before": 288, "change": 288,
                  "flushed": 288, "final": 288, "removed": 288}:
        sys.exit(f"Review object observations {counts}")
    print(f"Verified {len(net)} object samples across {len(blocks)} blocks")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
