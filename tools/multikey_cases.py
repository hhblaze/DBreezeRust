"""Cross-check multi-key lookups, prefixes, constructors and atomic loads."""
from collections import defaultdict
from itertools import zip_longest
import subprocess
import sys

import reference_samples


def compare(oracle, executable, *prefix):
    expected = {f"{kind}-{tag}": n for kind in ("plain", "sorted", "concurrent")
                for tag, n in {"arity":16, "rows":4096, "prefix":4096, "part":60, "decode":5, "insert":192, "encode":56, "load":21, "timing":60}.items()}
    expected["plain-clone"] = expected["sorted-clone"] = 40
    expected["plain-clone-walk"] = expected["sorted-clone-walk"] = 40
    expected["dispose"] = 2
    expected["reentry"] = 3
    expected["plain-fields"] = expected["sorted-fields"] = 5
    net = subprocess.check_output(["dotnet", str(oracle), "multikey-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=240).splitlines()
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review multi-key sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review multi-key observations {counts}")
    print(f"Verified {sum(counts.values())} multi-key samples across {len(counts)} blocks")
    return reference_samples.check_groups("tuple", blocks)


if __name__ == "__main__":
    compare(*sys.argv[1:])
