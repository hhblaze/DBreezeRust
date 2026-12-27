"""Check bound text blocks, mutable criteria, ranges and shared word caches."""
from collections import Counter, defaultdict
from hashlib import sha256
from itertools import zip_longest
import subprocess
import sys


def reference(oracle):
    return subprocess.check_output(["dotnet", str(oracle), "query-blocks"], timeout=360).splitlines()


def compare(oracle, executable, *prefix, historical=None):
    net = reference(oracle)
    rust = subprocess.check_output([*prefix, str(executable)], timeout=480).splitlines()
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review text query sample {i}, .NET {a!r}, Rust {b!r}")

    # api-map.tsv records observations from the original DLL. Only return
    # those hashes after checking Rust against 1.144 and the exact 1.143 delta.
    records = net
    if historical is not None:
        records = reference(historical)
        delta = [(a, b) for a, b in zip(records, net) if a != b]
        groups = Counter(a.split()[0] for a, _ in delta)
        digest = sha256(b"\n".join(a + b" -> " + b for a, b in delta)).hexdigest()
        if (len(records) != len(net) or groups != {b"late": 28, b"join": 40}
                or digest != "cb1f7a17efc0bba652053512a93caf87a69d872136b87c548f178d3818ecca9c"):
            sys.exit(f"Review historical text query delta {groups}, {digest}")
        print("Verified 68 changes since 1.143, retaining historical catalog hashes")

    blocks = defaultdict(list)
    for line in records:
        blocks[line.split(None, 1)[0].decode("ascii")].append(line)
    counts = {name: len(records) for name, records in blocks.items()}
    if counts != {"initial": 28, "origin": 28, "late": 28, "repeat": 28,
                  "ascending": 28, "promote": 28, "range": 256, "absent": 2,
                  "ownership": 4, "group": 400, "join": 672}:
        sys.exit(f"Review text query observations {counts}")
    print(f"Verified {len(net)} text query samples across {len(blocks)} blocks")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
