"""Run the historical disk workload bodies against the selected local release packages."""

import csv
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

import measure

ROOT = measure.ROOT
SUITE = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT / "tools/windows-148"))
from prepare import stage_suite


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def prepare(stage, sqlite, rust_version, net_version, dll):
    if sqlite.suffix.lower() == ".zip":
        measure.prepare(stage, sqlite)
    else:
        if sha(sqlite) != measure.SQLITE_SHA256:
            raise ValueError("SQLite DLL differs from the official 3.55.0 build")
        shutil.copyfile(sqlite, stage / "sqlite3.dll")
        pool = measure.fixture_payload()
        for count in measure.FIXTURES:
            (stage / f"{count}.bin").write_bytes(measure.fixture_keys(count).tobytes() + pool)
    driver = stage / "driver"
    driver.mkdir()
    stage_suite(driver)
    shutil.copyfile(SUITE / "DotNet.csproj", driver / "DotNet.csproj")
    original = (SUITE / "DotNet.cs").read_text(encoding="utf-8-sig")
    a = original.index("const string version")
    b = original.index("var assembly =", a)
    digest = sha(dll)
    pin = f'const string version = "{net_version}";\nconst string sha = "{digest.upper()}";\n'
    (driver / "DotNet.cs").write_text(original[:a] + pin + original[b:], encoding="utf-8")
    (stage / "release.json").write_text(json.dumps({
        "version": net_version, "dll_hash": digest, "dll_path": str(dll),
    }), encoding="utf-8")
    (stage / "build.json").write_text(json.dumps({
        "dbreeze_version": rust_version,
        "dbreeze_build": "Windows x64 release ZIP",
        "dbreeze_rlib_sha256": sha(stage / "rust/libdbreeze.rlib"),
        "rustc": subprocess.check_output(["rustc", "-Vv"], text=True).splitlines(),
        "sqlite_input": sqlite.name,
    }), encoding="utf-8")


def check(stage):
    runner = stage / "driver-build/bin/DotNet/release/DotNet.dll"
    version, digest, runtime = (
        subprocess.check_output(["dotnet", runner, "--identity"], text=True).strip().split(",")
    )
    if digest.lower() != sha(stage / "driver-build/bin/DotNet/release/DBreeze.dll") or not runtime.startswith("8."):
        raise ValueError("Invalid .NET benchmark build")
    identity = json.loads((stage / "release.json").read_text(encoding="utf-8"))
    if (
        digest.lower() != identity["dll_hash"] or version != identity["version"]
    ):
        raise ValueError("Unexpected release identity")
    if sha(stage / "sqlite3.dll") != measure.SQLITE_SHA256:
        raise ValueError("Unexpected SQLite DLL")
    fixtures = stage / "fixtures"
    fixtures.mkdir(exist_ok=True)
    subprocess.run(["dotnet", runner, "export", fixtures], check=True)
    for count, expected in measure.FIXTURES.items():
        name = f"{count}.bin"
        if sha(stage / name) != expected or sha(fixtures / name) != expected:
            raise ValueError(f"Fixture mismatch: {count}")
    print("PASS fixture bytes and runtime identities", version, runtime, digest, flush=True)
    return runner, version, digest.lower(), runtime


def run(stage):
    runner, version, digest, runtime = check(stage)
    pair = stage / "pair"
    pair.mkdir()
    measure.run(stage, pair)
    ref = {}
    with (pair / "measurements.csv").open(newline="", encoding="ascii") as f:
        rows = list(csv.DictReader(f))
    if len(rows) != 156:
        raise ValueError("Incomplete paired series")
    for row in rows:
        signature = tuple(int(row[k]) for k in ("operations", "checksum", "returned"))
        if signature != ref.setdefault((row["scenario"], 1000000), signature):
            raise ValueError(row)
    if {k for k, _ in ref} != set(measure.CASES):
        raise ValueError("Incomplete case list")
    net = stage / "net"
    net.mkdir()
    os.environ["DOTNET_TieredCompilation"] = "0"
    metadata = {
        "started": measure.stamp(),
        "dbreeze_net8_version": version,
        "dbreeze_net8_dll_sha256": digest,
        "dotnet_runtime": runtime,
        "tiered_compilation": False,
        "dotnet_sdk": subprocess.check_output(["dotnet", "--version"], text=True).strip(),
        "measured_rounds": 6,
        "build": "net8.0 from the selected NuGet package",
        "staged_sources_sha256": {p.name: sha(p) for p in (stage / "driver").glob("*.cs")},
    }
    measure.trial(stage, net, "net", 0, ref, smoke=True, dotnet_dll=runner)
    with (
        (net / "measurements.csv").open("x", encoding="ascii", newline="") as out,
        (net / "process.csv").open("x", encoding="ascii", newline="") as proc,
    ):
        writer = csv.writer(out, lineterminator="\n")
        peaks = csv.writer(proc, lineterminator="\n")
        writer.writerow(
            [
                "round",
                "engine",
                "scenario",
                "operations",
                "nanoseconds",
                "checksum",
                "returned",
                "closed_database_bytes",
            ]
        )
        peaks.writerow(["round", "engine", "peak_working_set_bytes", "peak_commit_bytes"])
        for i in range(1, 7):
            values, peak = measure.trial(stage, net, "net", i, ref, smoke=False, dotnet_dll=runner)
            writer.writerows(values)
            peaks.writerow(peak)
            out.flush()
            proc.flush()
    metadata["finished"] = measure.stamp()
    (net / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    action, path, *params = sys.argv[1:]
    work = Path(path).resolve()
    work.relative_to((ROOT / ".artifacts").resolve())
    if action == "prepare":
        sqlite, rv, nv, dll = params
        prepare(work, Path(sqlite), rv, nv, Path(dll))
    elif action == "run":
        if os.getenv("DOTNET_TieredCompilation") != "0":
            raise ValueError("Run via run-release.ps1")
        run(work)
        from release_report import write_report
        write_report(work)
    else:
        raise ValueError(action)
