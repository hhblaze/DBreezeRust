"""Cross-check CLR dictionary and set updates through all four table paths."""
from collections import defaultdict
from hashlib import sha256
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "collection-cases"], timeout=480).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=660).splitlines()
    groups = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review collection sample {i}, .NET {a!r}, Rust {b!r}")
        groups[a.split(None, 1)[0].decode("ascii")].append(a)
    expected = {f"{kind}{level}" for kind in ("map", "set") for level in range(4)}
    if set(groups) != expected:
        sys.exit(f"Review collection groups {groups.keys()}")
    for name, lines in groups.items():
        labels = [(medium, kind, str(step), stage) for medium in ("m", "d", "r")
                  for kind in ("txt", "utf", "fold", "bin", "new")
                  for step in range(16) for stage in ("draft", "final")]
        for line, label in zip_longest(lines, labels):
            if not line or not label:
                sys.exit(f"Unexpected count in {name}: {len(lines)}")
            fields = line.decode("ascii").split(" ")
            if fields[4] == "!ArgumentNullException":
                fields[4] = "draft"
            if tuple(fields[1:5]) != label:
                sys.exit(f"Review collection sequence {line!r} {label}")
    print(f"Verified {len(net)} collection samples across {len(groups)} blocks")
    return {name: (str(len(lines)), sha256(b"\n".join(lines)).hexdigest())
            for name, lines in groups.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
