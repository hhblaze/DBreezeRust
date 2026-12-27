"""Verify live .NET / Rust parity and the recorded groups for DBreeze.Net8 1.149."""
from collections import defaultdict
import csv
import hashlib
from itertools import zip_longest
from pathlib import Path
import sys


def check_samples(group, net, rust):
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review {group} sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    return check_groups(group, blocks)


def check_groups(group, blocks, separator=b"\n"):
    actual = {name: (str(len(records)), hashlib.sha256(separator.join(records)).hexdigest())
              for name, records in blocks.items()}
    return check_digests(group, actual)


def recorded(group, root=Path(__file__).resolve().parents[1]):
    path = root / "tests" / f"{group}-144.tsv"
    with path.open(encoding="utf-8") as source:
        rows = list(csv.DictReader(source, delimiter="\t"))
    expected = {r[f"{group}_groups"]: (r[f"{group}_records"], r[f"{group}_sha256"]) for r in rows}
    if len(rows) != len(expected):
        raise ValueError(f"Duplicate evidence in {path}")
    return expected


def check_digests(group, actual):
    expected = recorded(group)
    changed = sorted(k for k in actual.keys() | expected.keys() if actual.get(k) != expected.get(k))
    if changed:
        sys.exit(f"Review 1.149 evidence in tests/{group}-144.tsv, changed groups {changed}")
    total = sum(int(count) for count, _ in actual.values())
    print(f"Verified {total} {group} samples across {len(actual)} blocks against 1.149")
    return actual
