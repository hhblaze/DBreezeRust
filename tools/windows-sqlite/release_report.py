"""Write the one public, version-independent report after validating all six rounds."""
import argparse
import csv
import hashlib
from itertools import product
import json
from pathlib import Path
from statistics import median

ROOT = Path(__file__).resolve().parents[2]
REPORT = ROOT.parent / "DBreeze/Documentation/benchmarks/DBreezeVsSQLite.md"
ENGINES = {"net": "DBreeze .NET", "rust": "DBreeze Rust", "sqlite": "SQLite"}
LABELS = {
    "seq": "Sequential bulk insert",
    "batch": "Sequential insert, batches of 1,000",
    "parallel": "Parallel insert, 20 writers, batches of 50",
    "random": "Random bulk insert",
    "point": "Random point reads, 100% hits",
    "mixed": "Mixed point reads, 90% hits",
    "forward": "Full forward traversal",
    "backward": "Full backward traversal",
    "ranges": "Bounded range reads, 1,000 rows per query",
    "read4": "Parallel point reads, 4 readers",
    "prefix": "Prefix traversal",
    "update": "Random update",
    "delete": "Random delete",
}
WRITES = {"seq", "batch", "parallel", "random", "update", "delete"}
ROUNDS = range(1, 7)


def validate(stage, peaks=False):
    expected = set(product(ENGINES, ROUNDS)) if peaks else set(product(ENGINES, ROUNDS, LABELS))
    filename = "process.csv" if peaks else "measurements.csv"
    data, checks = {}, {}
    for folder in ("pair", "net"):
        with (stage / folder / filename).open(encoding="ascii", newline="") as stream:
            for row in csv.DictReader(stream):
                key = (row["engine"], int(row["round"]))
                if peaks:
                    numeric = ("peak_working_set_bytes", "peak_commit_bytes")
                else:
                    case = row["scenario"]
                    key += (case,)
                    signature = tuple(int(row[k]) for k in ("operations", "checksum", "returned"))
                    if checks.setdefault(case, signature) != signature:
                        raise ValueError(f"Result mismatch for {case}")
                    numeric = ("operations", "nanoseconds", "closed_database_bytes")
                if key not in expected or min(int(row[k]) for k in numeric) <= 0:
                    raise ValueError(f"Invalid or duplicate observation {key}")
                expected.remove(key)
                data[key] = row
    if expected:
        raise ValueError(f"Missing observation {next(iter(expected))}")
    return data


def table(header, rows):
    def line(cells):
        return "| " + " | ".join(map(str, cells)) + " |"
    return "\n".join([line(header), line(["---"] + ["---:"] * (len(header) - 1)), *map(line, rows)])


def render(stage):
    data = validate(stage)
    peaks = validate(stage, True)
    pair, net = [json.loads((stage / d / "environment.json").read_text(encoding="utf-8"))
                 for d in ("pair", "net")]
    for rel, expected in {
        "sqlite3.dll": pair["sqlite_dll_sha256"],
        "bench.exe": pair["benchmark_exe_sha256"],
        "rust/libdbreeze.rlib": pair["dbreeze_rlib_sha256"],
        "driver-build/bin/DotNet/release/DBreeze.dll": net["dbreeze_net8_dll_sha256"],
        **{f"{n}.bin": h for n, h in pair["fixture_sha256"].items()},
    }.items():
        if hashlib.sha256((stage / rel).read_bytes()).hexdigest() != expected:
            raise ValueError(f"Staged file changed: {rel}")

    rates, times, sizes, raw = [], [], [], []
    fastest = dict.fromkeys(ENGINES, 0)
    all_rates = {}
    noisy = 0
    for case, label in LABELS.items():
        n = int(data["rust", 1, case]["operations"])
        samples = {e: [int(data[e, r, case]["nanoseconds"]) for r in ROUNDS] for e in ENGINES}
        speed = {e: n * 1e9 / median(t) for e, t in samples.items()}
        all_rates[case] = speed
        fastest[max(speed, key=speed.get)] += 1
        for e, t in samples.items():
            raw.append([label, ENGINES[e], *(f"{v/1e6:,.2f}" for v in t)])
            if max(t) > 1.5 * min(t):
                noisy += 1
        unit = "writes/s" if case in WRITES else "queries/s" if case in {"point", "mixed", "read4"} else "rows/s"
        rates.append([label, f"{n:,}", unit, *(f"{v:,.0f}" for v in speed.values()),
                      f"{speed['rust']/speed['net']:.2f}×",
                      *(f"{speed[e]/speed['sqlite']:.2f}×" for e in ("net", "rust"))])
        durations = []
        for t in samples.values():
            flag = " †" if max(t) > 1.5 * min(t) else ""
            durations.append(f"{median(t)/1e6:,.1f} ({min(t)/1e6:,.1f}–{max(t)/1e6:,.1f}){flag}")
        times.append([label, *durations])
        if case in WRITES or case == "prefix":
            sizes.append([label, *(f"{median(int(data[e,r,case]['closed_database_bytes']) for r in ROUNDS)/2**20:.1f}"
                                   for e in ENGINES)])
    memory = [[name, *(f"{median(int(peaks[e,r][k]) for r in ROUNDS)/2**20:.1f}"
                       for k in ("peak_working_set_bytes", "peak_commit_bytes"))]
              for e, name in ENGINES.items()]
    checks = [[name, data["rust", 1, c]["returned"], data["rust", 1, c]["checksum"]]
              for c, name in LABELS.items()]
    builds = [
        ["DBreeze .NET", net["dbreeze_net8_version"], net["dbreeze_net8_dll_sha256"]],
        ["DBreeze Rust", pair["dbreeze_version"], pair["dbreeze_rlib_sha256"]],
        ["SQLite", pair["sqlite_version"], pair["sqlite_dll_sha256"]],
    ]
    spread = (f"A dagger (†) marks the {noisy} series where the slowest trial took more than "
              "1.5 times as long as the fastest. Small differences in medians can fall within this variation."
              if noisy else "No series exceeded a 1.5× ratio between its slowest and fastest trials.")
    rows = all_rates["random"]
    batch = all_rates["batch"]
    return f"""# DBreeze .NET, DBreeze Rust and SQLite

**Windows x64 disk benchmark**

{pair['started'][:10]} · {pair['cpu'].strip()} · {pair['logical_processors']} logical processors · Windows {pair['os']}

**DBreeze .NET {net['dbreeze_net8_version']}**, **DBreeze Rust {pair['dbreeze_version']}** and **SQLite {pair['sqlite_version']}**

This page is updated in place after each release. It covers ordered key–value operations on disk. It does not measure BM25, vector search or background indexing.

## Results at a glance

Across 13 workloads, DBreeze .NET led {fastest['net']} by median throughput, DBreeze Rust led {fastest['rust']} and SQLite led {fastest['sqlite']}. Each workload has six measured runs per engine.

- **Random bulk insert, one commit.** DBreeze .NET reached {rows['net']:,.0f} writes/s, Rust {rows['rust']:,.0f} and SQLite {rows['sqlite']:,.0f}.
- **Sequential inserts, one commit per 1,000 rows.** DBreeze .NET reached {batch['net']:,.0f} writes/s, Rust {batch['rust']:,.0f} and SQLite {batch['sqlite']:,.0f}. Choose the row that matches your transaction size.

## Throughput

Rates divide the operation count by median elapsed time. Each ratio divides the first engine’s throughput by the second’s. A ratio above 1.00× favors the first engine.

{table(['Workload', 'Operations', 'Unit', *ENGINES.values(), 'Rust / .NET', '.NET / SQLite', 'Rust / SQLite'], rates)}

## Elapsed time and variability

Milliseconds per workload, shown as median (minimum–maximum). All trials are included. {spread}

{table(['Workload', *ENGINES.values()], times)}

## Storage and memory

Median size of each closed database in MiB, including its accompanying files. Updates and deletes start from separate copies of the sequential database. These sizes describe this workload and do not predict long-term churn.

{table(['Workload', *ENGINES.values()], sizes)}

Median of the six Windows process peaks in MiB. Each peak covers the whole run, including warm-up and verification. Working set includes resident mapped pages. Private commit measures committed process memory. Neither metric isolates the allocations of an individual operation.

{table(['Engine', 'Peak working set', 'Peak private commit'], memory)}

## Method

The input contains 1,000,000 signed 64-bit keys and 256-byte payloads drawn from deterministic pools of 1,024 values. The permutation seed is 20260826. Both input generators produced identical fixtures. Each measured process first runs the suite on 10,000 rows. The timed rows above use the larger database.

- A bulk insert, random update or delete uses one commit. Batched inserts commit every 1,000 rows. Parallel inserts use 20 writers, each writing 10,000 rows in groups of 50. SQLite keeps all 20 tables in one database.
- Range reads cover 1,000 ranges of 1,000 rows. Prefix reads use 1,000 groups. DBreeze uses a big-endian composite key. SQLite uses a composite primary key with WITHOUT ROWID.
- SQLite uses prepared statements, WAL and synchronous=FULL. DBreeze uses its ordinary disk commits. Operating-system file caches remain enabled.
- Rust and SQLite alternate which process runs first in each pair. The six .NET processes run afterwards with tiered compilation disabled. Time of execution and host activity may affect comparisons. The figures describe one machine.
- The drivers use the Windows x64 Rust release archive ({pair['rustc'][0]}) and the net8.0 DLL from the DBreeze NuGet package. The .NET SDK was {net['dotnet_sdk']} and the runtime was {net['dotnet_runtime']}.

## Correctness and repeatability

All 234 observations matched on operation count, returned count and checksum across the three engines. Process memory was recorded for 18 measured processes. Neither the warm-up nor the separate smoke tests contribute to the headline rates.

<details>
<summary>Build identities and input fingerprints</summary>

{table(['Engine', 'Version', 'SHA-256 of the measured library'], builds)}

- 10,000-row fixture SHA-256 `{pair['fixture_sha256']['10000']}`
- 1,000,000-row fixture SHA-256 `{pair['fixture_sha256']['1000000']}`
- Measurement window from {pair['started']} to {net['finished']}

</details>

<details>
<summary>Returned counts and checksums</summary>

{table(['Workload', 'Returned', 'Checksum'], checks)}

</details>

<details>
<summary>All elapsed times in execution order, milliseconds</summary>

{table(['Workload', 'Engine', *[f'Run {i}' for i in ROUNDS]], raw)}

</details>

## Reproduce

Use adjacent DBreeze and DBreezeRust checkouts on Windows x64 with the matching Rust compiler, .NET SDK, Python 3.13 and the NuGet dependency cache. Put the DBreeze release package in Deployment/Nuget. Supply the Windows Rust ZIP and its matching .sha256 file. From the DBreezeRust checkout, run the [release benchmark](https://github.com/hhblaze/DBreezeRust/blob/main/tools/windows-sqlite/run-release.ps1) with the official SQLite ZIP.

```powershell
./tools/windows-sqlite/run-release.ps1 `
    -RustArchive ./dbreeze-{pair['dbreeze_version']}-x86_64-pc-windows-msvc.zip `
    -SQLiteArchive ./sqlite-dll-win-x64-3550000.zip
```

The runner validates the library identities and both fixture hashes before timing. A failed or incomplete series leaves the existing report in place.
"""


def write_report(stage):
    output = render(stage)
    REPORT.parent.mkdir(parents=True, exist_ok=True)
    temporary = REPORT.with_suffix(".md.tmp")
    temporary.write_text(output, encoding="utf-8", newline="\n")
    temporary.replace(REPORT)
    print("PASS 234 measurements, 18 process records and input fingerprints", REPORT)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("stage", type=Path)
    write_report(cli.parse_args().stage)
