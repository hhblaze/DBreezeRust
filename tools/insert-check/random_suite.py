"""Pair the original classic Rust workers without changing any timed loop."""

import argparse
import csv
import datetime
import hashlib
import subprocess
import sys
import tempfile
from pathlib import Path

from random_ab import ART, FIXTURES, ROOT, counters

sys.path.insert(0, str(ROOT / "tools/windows-sqlite"))
import measure


def trial(binary, inputs, work):
    with tempfile.TemporaryDirectory(dir=work) as directory:
        cmd = [binary, "rust", directory, inputs, "full"]
        with subprocess.Popen(cmd, cwd=directory, stdout=subprocess.PIPE, text=True) as child:
            try:
                raw = []
                seen = {}
                for line in child.stdout:
                    row = line.strip().split(",")
                    if row[0] in ("parallel", "random") and int(row[1]) >= 200000:
                        seen[row[0]] = counters(child)
                    raw.append(row)
                if child.wait(timeout=60) != 0:
                    raise RuntimeError(binary)
            finally:
                if child.poll() is None:
                    child.kill()
                child.wait()
    if [r[0] for r in raw] != list(measure.CASES) * 2:
        raise ValueError(f"Unexpected suite output {raw}")
    before, after = seen["parallel"], seen["random"]
    d = {k: after[k] - before[k] for k in before}
    busy = d["cpu_capacity_100ns"] - d["cpu_idle_100ns"] - d["user_100ns"] - d["kernel_100ns"]
    d["other_cpu_pct"] = round(100 * busy / d["cpu_capacity_100ns"], 3)
    return raw, d


def compare(work, fixtures, labels, count):
    ref = {}
    expected = {}
    base = ROOT / "_docs/benchmarks/windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0-measurements.csv"
    with base.open(encoding="ascii", newline="") as stream:
        for r in csv.DictReader(stream):
            sig = tuple(int(r[k]) for k in ("operations", "checksum", "returned"))
            if sig != expected.setdefault(r["scenario"], sig):
                raise ValueError("Inconsistent historical runs")
    for name, digest in FIXTURES.items():
        if hashlib.sha256((fixtures / name).read_bytes()).hexdigest() != digest:
            raise ValueError(name)
    with (work / "classic.csv").open("x", encoding="ascii", newline="") as stream:
        writer = None
        for i in range(1, count + 1):
            for slot, label in enumerate(labels if i % 2 else labels[::-1], 1):
                started = datetime.datetime.now().astimezone().isoformat(timespec="milliseconds")
                print("START", i, label, started, flush=True)
                rows, extra = trial(work / (label + ".exe"), fixtures, work)
                for j, (case, *nums) in enumerate(rows):
                    ops, ns, checksum, returned, size = map(int, nums)
                    sig = ops, checksum, returned
                    if min(ns, size) <= 0 or sig != ref.setdefault(j, sig):
                        raise ValueError((i, label, case, sig))
                    if j < len(measure.CASES):
                        continue
                    if sig != expected[case] or (case == "random" and size != 278056000):
                        raise ValueError((i, label, case, sig, size))
                    data = {
                        "round": i,
                        "slot": slot,
                        "build": label,
                        "started": started,
                        "case": case,
                        "operations": ops,
                        "elapsed_ns": ns,
                        "checksum": checksum,
                        "returned": returned,
                        "closed_bytes": size,
                    }
                    if writer is None:
                        writer = csv.DictWriter(
                            stream, fieldnames=[*data, *extra], lineterminator="\n"
                        )
                        writer.writeheader()
                    if case == "random":
                        data.update(extra)
                        print(
                            "PASS",
                            i,
                            label,
                            "random ms",
                            round(ns / 1e6, 2),
                            "other CPU",
                            extra["other_cpu_pct"],
                            flush=True,
                        )
                    writer.writerow(data)
                stream.flush()


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("work", type=Path)
    cli.add_argument("fixtures", type=Path)
    cli.add_argument("labels", nargs=2)
    cli.add_argument("--rounds", type=int, default=6)
    args = cli.parse_args()
    base = args.work.resolve(strict=True)
    base.relative_to(ART)
    compare(base, args.fixtures.resolve(strict=True), args.labels, args.rounds)
