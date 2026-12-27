"""Append a DBreeze .NET series to the already measured Rust and SQLite workloads."""
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import winreg

from measure import CASES, FIXTURES, ROOT, stamp, trial

REPORT = ROOT / "_docs/benchmarks/windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0"
VERSION = "1.149.2026.1227"
DLL_SHA256 = "1e5af7b31f732c9e67d281b2075837670de3cf20492ff54d75f5453e401abd8a"


def existing_reference():
    with REPORT.with_name(REPORT.name + "-measurements.csv").open(newline="", encoding="ascii") as data:
        rows = [r for r in csv.DictReader(data) if r["engine"] in ("rust", "sqlite")]
    assert len(rows) == 12 * len(CASES)
    reference = {}
    for row in rows:
        key = (row["scenario"], 1_000_000)
        signature = tuple(int(row[field]) for field in ("operations", "checksum", "returned"))
        if signature != reference.setdefault(key, signature):
            raise ValueError(f"inconsistent published row: {row}")
    assert {key for key, _ in reference} == set(CASES)
    return reference


def measure(stage, workspace):
    if os.environ.get("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH") != "0" or os.environ.get("DOTNET_TieredCompilation") != "0":
        raise RuntimeError("Run via run-dotnet.ps1")
    reference = existing_reference()
    dll = stage / "bin/DotNet/release/DotNet.dll"
    version, dll_hash, runtime = subprocess.check_output(["dotnet", dll, "--identity"], text=True).strip().split(",")
    if version != VERSION or dll_hash.lower() != DLL_SHA256:
        raise ValueError("unexpected DBreeze runtime identity")
    fixtures = workspace / "fixtures"
    fixtures.mkdir()
    subprocess.run(["dotnet", dll, "export", fixtures], check=True)
    for count, digest in FIXTURES.items():
        if hashlib.sha256((fixtures / f"{count}.bin").read_bytes()).hexdigest() != digest:
            raise ValueError(f".NET fixture differs at {count:,} rows")
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as reg:
        cpu = winreg.QueryValueEx(reg, "ProcessorNameString")[0].strip()
    metadata = dict(
        started=stamp(), cpu=cpu, logical_processors=os.cpu_count(),
        os=platform.version(), architecture=platform.machine(),
        dbreeze_net8_version=version, dbreeze_net8_dll_sha256=DLL_SHA256,
        dotnet_runtime=runtime,
        dotnet_sdk=subprocess.check_output(["dotnet", "--version"], text=True).strip(),
        tiered_compilation=False, measured_rounds=6,
        fixture_sha256=FIXTURES,
        staged_sources_sha256={
            name: hashlib.sha256((stage / name).read_bytes()).hexdigest()
            for name in ("Suite.cs", "Parallel.cs")
        },
        driver_source_sha256=hashlib.sha256(Path(__file__).with_name("DotNet.cs").read_bytes()).hexdigest(),
    )
    trial(stage, workspace, "net", 0, reference, smoke=True, dotnet_dll=dll)
    with (workspace / "measurements.csv").open("x", encoding="ascii", newline="") as out, (
        workspace / "process.csv"
    ).open("x", encoding="ascii", newline="") as proc:
        writer = csv.writer(out, lineterminator="\n")
        peaks = csv.writer(proc, lineterminator="\n")
        writer.writerow(["round", "engine", "scenario", "operations", "nanoseconds",
                         "checksum", "returned", "closed_database_bytes"])
        peaks.writerow(["round", "engine", "peak_working_set_bytes", "peak_commit_bytes"])
        for repeat in range(1, 7):
            rows, peak = trial(stage, workspace, "net", repeat, reference, smoke=False, dotnet_dll=dll)
            writer.writerows(rows)
            peaks.writerow(peak)
            out.flush()
            proc.flush()
    metadata["finished"] = stamp()
    (workspace / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    stage, workspace = (Path(arg).resolve() for arg in sys.argv[1:])
    for path in (stage, workspace):
        path.relative_to((ROOT / ".artifacts").resolve())
    workspace.mkdir()
    measure(stage, workspace)
