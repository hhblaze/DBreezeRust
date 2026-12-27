"""Report medians and ranges from the in-memory search benchmark."""
import csv
import pathlib
import statistics
import sys

def summary(rows, key, divisor=1):
    values = [r[key] / divisor for r in rows]
    return " / ".join(f"{n:.3f}" for n in (min(values), statistics.median(values), max(values)))

def med(rows, key):
    return statistics.median(r[key] for r in rows)

def report(path):
    groups = {"net8": [], "rust": []}
    with path.open(encoding="utf-8-sig", newline="") as stream:
        for record in csv.DictReader(stream):
            engine = record.pop("engine")
            row = {key: int(value) for key, value in record.items()}
            if row["matches"] != 10000 or not 0 <= row["found"] <= 100:
                raise ValueError(f"{engine} round {row['run']} returned invalid counts")
            for name in ("exact", "nearest"):
                p = [row[f"{name}_p{n}_ns"] for n in (50, 95, 99)]
                if min(p) <= 0 or p != sorted(p):
                    raise ValueError(f"Bad latency samples for {engine} {name}")
            groups[engine].append(row)
    for engine, rows in groups.items():
        if sorted(r["run"] for r in rows) != list(range(5)):
            raise ValueError(f"Incomplete or duplicate repetitions for {engine}")
        print(engine, "peak MiB", round(max(r["peak_bytes"] for r in rows)/2**20, 2),
              "top-1", [r["found"] for r in rows])
        for name, count, latency in (("text", 10000, None), ("search", 100, "exact"),
                                      ("graph", 10000, None), ("nearest", 100, "nearest")):
            time = name + "_us"
            if min(min(r[time], r[name + "_bytes"]) for r in rows) <= 0:
                raise ValueError(f"Missing duration or allocations for {engine} {name}")
            rate = count * 1_000_000 / med(rows, time)
            print(name, "ms", summary(rows,time,1000), "ops/s", round(rate),
                  "allocated MiB", round(med(rows, name + "_bytes") / 2**20, 3))
            if latency:
                print("p50/p95/p99 us", " / ".join(f"{med(rows,f'{latency}_p{p}_ns') / 1000:.3f}" for p in (50,95,99)))

if __name__ == "__main__":
    report(pathlib.Path(sys.argv[1]))
