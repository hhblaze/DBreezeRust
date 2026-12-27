"""Directional iteration, committed roots and tree overloads."""
from collections import Counter
import hashlib
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix):
    expected = {"flags":136,"helper":2320,"toggle":136}
    for op,n in {"edge":136,"all":136,"skip":680,"after":3776,"start":1592,
                 "prefix":864,"closest":864,"range":18264}.items():
        for route in "012":
            for direction in "fb":
                expected[op+route+direction]=n
    net = subprocess.check_output(["dotnet", str(oracle), "iteration-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=240).splitlines()
    counts = Counter()
    hashes = {}
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review iteration sample {i}, .NET {a!r}, Rust {b!r}")
        op,tag,_=a.split(None,2)
        group=op.decode("ascii")
        if group not in ("flags","helper","toggle"):
            group+=tag[-2:].decode("ascii")
        if not counts[group]:
            hashes[group]=hashlib.sha256()
        counts[group]+=1
        hashes[group].update(a+b"\n")
    if expected != counts:
        sys.exit(f"Review iteration observations {counts}")
    print(f"Verified {sum(counts.values())} iteration samples across {len(counts)} blocks")
    return {name: (str(n), hashes[name].hexdigest()) for name,n in counts.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
