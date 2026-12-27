"""Median of five runs. The Rust allocation run never contributes timing samples."""
import csv
import json
from pathlib import Path
from statistics import median
import sys

folder = Path(sys.argv[1])


def load(name):
    with (folder / name).open(encoding="utf-8-sig", newline="") as stream:
        return list(csv.DictReader(stream))


measurements = load("writers.csv")
memory = {(r["runtime"], int(r["n"])): int(r["peak_working_set_bytes"]) for r in load("memory.csv")}
summary = []
engines = {"net8": "net8", "rust": "alloc"}
if any(r["engine"].startswith("previous") for r in measurements):
    engines["previous"] = "previous-alloc"


def require(condition):
    if not condition:
        raise ValueError("Incomplete or inconsistent journal measurements")


def runs(runtime, n, writers):
    group = [r for r in measurements if r["engine"] == runtime and int(r["keys"]) == n and int(r["writers"]) == writers]
    require([int(r["run"]) for r in group] == list(range(5)))
    for r in group:
        require(int(r["ns"]) > 0 and int(r["disk"]) > 0)
        for prefix in ("c", "r", "p", "u"):
            p50, p95, p99 = (int(r[prefix + q]) for q in ("50", "95", "99"))
            require(0 <= p50 <= p95 <= p99 <= int(r["ns"]))
    return group


for n in sorted({int(r["keys"]) for r in measurements}):
    for workers in (1, 4):
        for runtime, counter in engines.items():
            group = runs(runtime, n, workers)
            allocations = group if runtime == "net8" else runs(counter, n, workers)
            require(all(int(r["allocated"]) > 0 for r in allocations))
            peak = memory[(runtime + "-" + str(workers), n)]
            require(peak > 0)
            row = dict(engine=runtime, keys=n, writers=workers, peak=peak)
            for field in ("ns", "c50", "c95", "c99", "r50", "r95", "r99",
                          "p50", "p95", "p99", "u50", "u95", "u99", "allocated", "disk"):
                values = [int(r[field]) for r in (allocations if field == "allocated" else group)]
                row[field] = [min(values), median(values), max(values)]
            row["committed_rows_per_second"] = round(2*n*1e9/row["ns"][1])
            summary.append(row)
            print(runtime, n, workers, row["ns"], row["committed_rows_per_second"], "committed rows/s")
require(len(summary) > 0 and len(measurements) == len(summary) // len(engines) * (2 * len(engines) - 1) * 5)
(folder / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
