"""Summarize a complete pair of workload runs. Raw measurements stay in .artifacts."""
import csv
import json
import sys
from pathlib import Path
from statistics import median
from collections import defaultdict

KEY = ["runtime", "n", "round", "operation", "count"]
LATENCY = ["p50_ns", "p95_ns", "p99_ns"]


def records(path, fields):
    with path.open(encoding="utf-8-sig", newline="") as src:
        reader = csv.DictReader(src)
        if reader.fieldnames != fields:
            raise ValueError(f"{path.name}: wrong columns")
        for row in reader:
            if None in row or not all(row.values()):
                raise ValueError(f"{path.name}:{reader.line_num}: malformed row")
            yield row


def measurements(sizes, runtimes, mutations, disk):
    expected = set()
    for n in sizes:
        changes = min(n, mutations or n)
        amounts = dict(insert=n, commit=1, select=n, parallel4=n, reader1=n,
                       writer1=n, range=n//2 - n//4, prefix=min(n, 65536),
                       full=n, update=changes, rollback=1, remove=changes)
        if disk:
            amounts["files"] = 1
        expected.update((runtime, n, trial, op, count) for runtime in runtimes
                        for trial in range(5) for op, count in amounts.items())
    return expected


def validate(path):
    """Require every requested operation, engine, size and trial exactly once."""
    root = path.parent
    settings = json.loads((root / "environment.json").read_text("utf-8-sig"))
    sizes, runtimes = settings["sizes"], settings["runtimes"]
    mutations = settings["mutations"]
    if (not sizes or any(n < 4 for n in sizes) or len(set(sizes)) != len(sizes)
            or runtimes not in (["rust"], ["net8", "rust"], ["rust", "net8"])
            or mutations < 0 or settings["warmup"] != 1 or settings["rounds"] != 5
            or (settings["order"], settings["seed"]) not in (("random", 11), ("sequential", None))):
        raise ValueError("Invalid benchmark configuration")
    pending = measurements(sizes, runtimes, mutations, settings["disk"])
    allocations = {key for key in pending if key[3] != "files"}
    for row in records(path, KEY + ["ns_or_bytes"] + LATENCY):
        key = (row["runtime"], int(row["n"]), int(row["round"]), row["operation"], int(row["count"]))
        p50, p95, p99 = (int(row[q]) for q in LATENCY)
        elapsed = int(row["ns_or_bytes"])
        if (key not in pending or elapsed <= 0 or not 0 <= p50 <= p95 <= p99 <= elapsed
                or p99 and key[3] not in ("insert", "select", "update", "remove")):
            raise ValueError(f"Unexpected timing record {row}")
        pending.remove(key)
    if pending:
        raise ValueError(f"Missing timing record {min(pending)}")
    if settings["allocations"]:
        for row in records(root / "allocations.csv", KEY + ["allocated_bytes"]):
            key = (row["runtime"], int(row["n"]), int(row["round"]), row["operation"], int(row["count"]))
            if key not in allocations or int(row["allocated_bytes"]) < 0:
                raise ValueError(f"Unexpected allocation record {row}")
            allocations.remove(key)
        if allocations:
            raise ValueError(f"Missing allocation record {min(allocations)}")
    if settings["memory"]:
        peaks = {(runtime, n) for runtime in runtimes for n in sizes}
        fields = ["runtime", "n", "peak_working_set_bytes", "samples"]
        for row in records(root / "memory.csv", fields):
            key = row["runtime"], int(row["n"])
            if key not in peaks or min(int(row[q]) for q in fields[2:]) < 1:
                raise ValueError(f"Unexpected memory record {row}")
            peaks.remove(key)
        if peaks:
            raise ValueError(f"Missing peak memory record {min(peaks)}")
    return settings


def summarize(path):
    settings = validate(path) if (path.parent / "environment.json").exists() else None
    allocated = defaultdict(list)
    if settings and settings["allocations"]:
        for row in records(path.parent / "allocations.csv", KEY + ["allocated_bytes"]):
            allocated[row["runtime"], row["n"], row["operation"]].append(int(row["allocated_bytes"]))
    data = defaultdict(list)
    with path.open(encoding="utf-8-sig", newline="") as src:
        for record in csv.DictReader(src):
            key = (int(record["n"]), record["operation"], int(record["count"]))
            data[key, record["runtime"]].append(record)
    if not data:
        raise ValueError("No complete groups")
    def cell(rows, count, op):
        if sorted(int(r["round"]) for r in rows) != list(range(5)):
            raise ValueError("Expected five measurements with distinct round numbers")
        vals = sorted(int(r["ns_or_bytes"]) for r in rows)
        if op == "files":
            return f"{vals[2]} B"
        timings = " / ".join(f"{ns/1e6:.3f}" for ns in [vals[0], vals[2], vals[4]])
        rate = round(count * 1e9 / vals[2])
        quantiles = [int(median(int(r[q]) for r in rows)) for q in ["p50_ns","p95_ns","p99_ns"]]
        tail = " · " + "/".join(map(str,quantiles)) if any(quantiles) else ""
        values = allocated[rows[0]["runtime"], rows[0]["n"], op]
        extra = f" · {int(median(values))} B" if values else ""
        return f"{timings} · {rate}{tail}{extra}"
    for n, op, count in sorted({k for k, runtime in data}):
        row = [str(n),op,str(count)]
        for runtime in ["net8","rust"]:
            if settings and runtime not in settings["runtimes"]:
                row.append("—")
                continue
            row.append(cell(data[(n,op,count),runtime], count, op))
        print("| " + " | ".join(row) + " |")

if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    if len(sys.argv) == 3 and sys.argv[1] == "--check":
        validate(Path(sys.argv[2]))
        print("PASS complete workload matrix")
        sys.exit(0)
    if len(sys.argv) < 2:
        sys.exit("Pass one or more paths to workload.csv")
    print("| Записей | Операция | Объём | .NET 8 | Rust |")
    print("|---|---|---|---|---|")
    for name in sys.argv[1:]:
        summarize(Path(name))
