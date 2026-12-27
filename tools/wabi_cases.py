"""Compare WABI constructor validation, stream calls and UTF-16 handling."""
from collections import defaultdict
from hashlib import sha256
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "wabi-cases"], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=480).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review WABI sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"blank": 1, "hex": 169, "raw": 104, "random": 2,
                  "encode": 65557, "decode": 130, "octet": 256}:
        sys.exit(f"Review WABI observations {counts}")
    print(f"Verified {len(net)} WABI samples across {len(blocks)} blocks")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
