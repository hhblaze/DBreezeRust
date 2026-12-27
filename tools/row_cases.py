"""Compare live row fields before and after each access with DBreeze.Net8."""
from collections import defaultdict
import hashlib
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix, release=False):
    expected = {"kid":5, "init":24, "links":3552, "alias":1152,
                "point":12000, "fresh":6000, "redirect":4800, "loaded":3600,
                "replace":1440, "epoch":288, "lifetime":15120,"root-fields":210,"root-changes":5040,
                "raw-get":15552, "raw-init":72, "raw-insert":15, "raw-limit":12, "large":3024,
                "typed-registry":1152,"typed":576,"typed-part":16128,"typed-suffix":4032,"typed-convert":576,
                "typed-link":3360,"typed-print":2305,"typed-block":5880,"typed-object":672,"typed-child":336,"slots":144}
    net = subprocess.check_output(["dotnet", str(oracle), "row-cases"], timeout=180).splitlines()
    proc = subprocess.run([*prefix, str(executable)], stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE,timeout=240)
    if proc.returncode:
        sys.exit(f"Row probe failed {proc.stderr[-1600:]!r}")
    # Windows tests may link a debug library. Only Release is matched against
    # the reference. The diagnostics of both builds must leave the row intact.
    if release and proc.stderr:
        sys.exit(f"Review Release row output {proc.stderr[:200]!r}")
    rust = proc.stdout.splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review row sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review row observations {counts}")
    print(f"Verified {sum(counts.values())} row samples across {len(counts)} blocks")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
