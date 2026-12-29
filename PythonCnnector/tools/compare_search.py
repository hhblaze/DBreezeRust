"""Alternate the two wheel versions to distinguish drift from a version effect."""

import csv
import json
import subprocess
import sys
from pathlib import Path

from benchmark import FIELDS

if __name__ == "__main__":
    baseline, candidate, output = sys.argv[1:]
    benchmark = Path(__file__).with_name("benchmark.py")
    digests = {}
    with open(output, "w", encoding="utf-8", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["round", "order", *FIELDS])
        for number in range(1, 7):
            order = (baseline, candidate) if number % 2 else (candidate, baseline)
            for position, executable in enumerate(order, 1):
                data = subprocess.check_output(
                    [executable, "-I", "-B", benchmark, "--worker", "disk", "paired"],
                    text=True,
                    timeout=120,
                )
                for line in data.splitlines():
                    row = json.loads(line)
                    expected = "0.118.0" if executable == baseline else "0.118.1"
                    assert row[0] == expected
                    if digests.setdefault(row[2], row[-1]) != row[-1]:
                        raise ValueError(f"Result mismatch for {row[2]}")
                    writer.writerow([number, position, *row])
                stream.flush()
            print("Checked round", number, flush=True)
