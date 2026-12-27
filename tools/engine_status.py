"""Compare engine and configuration observations, including cached exceptions."""
from collections import defaultdict
import hashlib
from itertools import zip_longest
import subprocess
import sys


def compare(oracle, executable, *prefix):
    expected = {"cycles": 1920, "mode-binding": 50, "write-guard": 192, "mixed-route": 18, "location-binding": 60, "remote-binding": 12, "text-binding": 422, "dense-binding": 84, "owner": 1040, "binding": 84, "notify": 16, "default": 2, "settings": 9, "dense": 65538, "backup": 3,
                "interval": 65540, "path": 29, "failure": 3, "status": 26,
                "open": 5, "read": 10, "fields": 65538, "folder": 24, "changed": 2, "init": 29, "placement": 12,
                "session": 156, "reserve": 312, "peer": 120, "remote-idle": 6, "remote-fixed": 4,
                "route": 3, "released": 1, "shadow": 3, "channel-name": 1}
    net = subprocess.check_output(["dotnet", str(oracle), "engine-status"], timeout=120)
    rust = subprocess.check_output([*prefix, str(executable)], timeout=480 if prefix else 180)
    blocks = defaultdict(list)
    net, rust = net.splitlines(), rust.splitlines()
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Engine observation {i}, .NET 1.149 {a!r}, Rust {b!r}")
    for i, label in enumerate(("file", "location", "locations")):
        if net[i] != f"route {label} 0 0".encode():
            sys.exit(f"Failed route published a table: {net[i]}")
    if net[3] != b"released opened":
        sys.exit(f"Review transaction disposal after a changed owner: {net[3]}")
    shadow = [line for line in net if line.startswith(b"shadow ")]
    if shadow != [b"shadow create 3 1 1", b"shadow delete 3 1 0", b"shadow close 1"]:
        sys.exit(f"Review client files and remote deletion: {shadow}")
    if net.count(b"channel-name 0") != 1:
        sys.exit("Unexpected remote journal name")
    for line in net:
        blocks[line.split()[0].decode("ascii")].append(line)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review engine observations {counts}")
    print(f"Verified {sum(counts.values())} engine observations across {len(counts)} blocks")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
