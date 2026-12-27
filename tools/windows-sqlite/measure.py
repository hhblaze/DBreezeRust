"""Reproduce the v1 fixtures and measure the two native engines on Windows x64."""
import argparse
from array import array
import csv
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
import winreg
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/insert-check"))
from draft_bench import memory

CASES = (
    "seq", "batch", "parallel", "random", "point", "mixed", "forward",
    "backward", "ranges", "read4", "prefix", "update", "delete",
)
ARCHIVE_SHA3 = "5f7a30b2c16df8173222e9f2d32713ee894c0b8bc71e378d5880043ed3820a14"
SQLITE_SHA256 = "1f6993a4eb45403b6bf7145a1f08193634aea21b69b84ee8ce5ce2861e7ac94d"
FIXTURES = {
    10_000: "b6f6bf42bf60b872ea20dcc3a739928905c11336f0b05876f7b505dbc3463f99",
    1_000_000: "defbc8e3ca9fcc241ebd6e93c91d054560f15634889ae8046a55c316ffed450d",
}


def fixture_keys(count):
    """The seeded System.Random sequence used by the original C# fixture."""
    limit = 2_147_483_647
    state = [0] * 56
    previous = state[55] = 161_803_398 - 20_260_826
    current = 1
    for i in range(1, 55):
        state[(21 * i) % 55] = current
        current, previous = (previous - current) % limit, current
    for _ in range(4):
        for i in range(1, 56):
            state[i] = (state[i] - state[1 + (i + 30) % 55]) % limit
    a, b = 0, 21
    keys = array("q", range(count))
    for i in range(count - 1, 0, -1):
        a = a % 55 + 1
        b = b % 55 + 1
        sample = state[a] = (state[a] - state[b]) % limit
        j = int((sample * (1.0 / limit)) * (i + 1))
        keys[i], keys[j] = keys[j], keys[i]
    return keys


def fixture_payload():
    pool = bytearray()
    for offset in (0, 0xa5a5a5a5):
        for entry in range(1024):
            value = (20_260_826 + entry * 2_654_435_761 + offset) & 0xffffffff
            for _ in range(256):
                value = (1_664_525 * value + 1_013_904_223) & 0xffffffff
                pool.append(value >> 24)
    return pool


def prepare(folder, zip_path):
    contents = zip_path.read_bytes()
    if hashlib.sha3_256(contents).hexdigest() != ARCHIVE_SHA3:
        raise ValueError(f"unrecognized SQLite 3.55.0 archive: {zip_path}")
    with ZipFile(zip_path) as archive:
        dll = archive.read("sqlite3.dll")
    if hashlib.sha256(dll).hexdigest() != SQLITE_SHA256:
        raise ValueError("unexpected SQLite DLL digest")
    (folder / "sqlite3.dll").write_bytes(dll)
    pool = fixture_payload()
    for count, digest in FIXTURES.items():
        path = folder / f"{count}.bin"
        fixture = fixture_keys(count).tobytes() + pool
        if hashlib.sha256(fixture).hexdigest() != digest:
            raise ValueError(f"{count:,} input differs from v1 fixture")
        path.write_bytes(fixture)


def stamp():
    return dt.datetime.now().astimezone().isoformat(timespec="seconds")


def trial(folder, workspace, engine, repeat, reference, smoke, dotnet_dll=None):
    print(stamp(), "start", repeat, engine, flush=True)
    with tempfile.TemporaryDirectory(dir=workspace, prefix=f"{repeat}-{engine}-") as path:
        mode = "smoke" if smoke else "full"
        cmd = (["dotnet", dotnet_dll, mode, path] if dotnet_dll else
               [folder / "bench.exe", engine, path, folder, mode])
        log_path = workspace / f"{repeat}-{engine}.log"
        with log_path.open("wb") as stream, subprocess.Popen(cmd, cwd=path, stdout=stream, stderr=subprocess.STDOUT) as child:
            try:
                status = child.wait(timeout=1800)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                raise
            if status:
                raise RuntimeError(f"benchmark failed ({status}): {log_path}")
            peaks = memory(child)
        lines = log_path.read_text(encoding="utf-8").splitlines()
    groups = (10_000,) if smoke else (10_000, 1_000_000)
    if len(lines) != len(CASES) * len(groups):
        raise ValueError(log_path)
    rows = []
    for n, count in zip(range(0, len(lines), len(CASES)), groups):
        observed = set()
        counts = dict(parallel=count // 5, point=min(count, 250_000), mixed=min(count, 250_000),
                      read4=4 * min(count, 100_000), update=count // 4, delete=count // 10)
        for line in lines[n:n + len(CASES)]:
            case, *raw = line.split(",")
            ops, ns, checksum, returned, size = map(int, raw)
            signature = ops, checksum, returned
            expected = counts.get(case, count)
            expected_returned = expected * 9 // 10 if case == "mixed" else expected
            if (case in observed or case not in CASES or ops != expected or returned != expected_returned
                    or ns <= 0 or size <= 0 or signature != reference.setdefault((case, count), signature)):
                raise ValueError((engine, repeat, case, count, signature, reference, log_path))
            observed.add(case)
            if count == 1_000_000:
                rows.append((repeat, engine, case, ops, ns, checksum, returned, size))
        if observed != set(CASES):
            raise ValueError((engine, repeat, observed, log_path))
    print(stamp(), "checked", repeat, engine, flush=True)
    return rows, (repeat, engine, peaks.peakws, peaks.peakpage)


def run(folder, workspace):
    config = json.loads((folder / "build.json").read_text(encoding="utf-8-sig"))
    identity = subprocess.check_output([folder / "bench.exe", "--identity"], text=True).splitlines()
    if identity[0] != "version=3.55.0":
        raise ValueError(identity)
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as reg:
        cpu = winreg.QueryValueEx(reg, "ProcessorNameString")[0].strip()
    metadata = dict(
        config, started=stamp(), cpu=cpu, logical_processors=os.cpu_count(),
        os=platform.version(), architecture=platform.machine(),
        sqlite_version=identity[0].removeprefix("version="),
        sqlite_source_id=identity[1].removeprefix("source_id="),
        sqlite_compile_options=[item.removeprefix("option=") for item in identity[2:]],
        sqlite_archive_sha3_256=ARCHIVE_SHA3, sqlite_dll_sha256=SQLITE_SHA256,
        fixture_sha256=FIXTURES, measured_rounds=6,
        benchmark_exe_sha256=hashlib.sha256((folder / "bench.exe").read_bytes()).hexdigest(),
    )
    reference = {}
    for engine in ("rust", "sqlite"):
        trial(folder, workspace, engine, 0, reference, smoke=True)
    with (workspace / "measurements.csv").open("x", encoding="ascii", newline="") as out, (
        workspace / "process.csv"
    ).open("x", encoding="ascii", newline="") as proc:
        writer = csv.writer(out, lineterminator="\n")
        peaks = csv.writer(proc, lineterminator="\n")
        writer.writerow(["round", "engine", "scenario", "operations", "nanoseconds",
                         "checksum", "returned", "closed_database_bytes"])
        peaks.writerow(["round", "engine", "peak_working_set_bytes", "peak_commit_bytes"])
        for repeat in range(1, 7):
            order = ("rust", "sqlite") if repeat % 2 else ("sqlite", "rust")
            for engine in order:
                rows, peak = trial(folder, workspace, engine, repeat, reference, smoke=False)
                writer.writerows(rows)
                peaks.writerow(peak)
                out.flush()
                proc.flush()
    metadata["finished"] = stamp()
    (workspace / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--prepare", type=Path, metavar="SQLITE_ARCHIVE")
    mode.add_argument("--run", type=Path, metavar="RUN_DIRECTORY")
    args = parser.parse_args()
    stage = args.stage.resolve()
    stage.relative_to((ROOT / ".artifacts").resolve())
    if args.prepare:
        prepare(stage, args.prepare)
    else:
        workspace = args.run.resolve()
        workspace.relative_to((ROOT / ".artifacts").resolve())
        workspace.mkdir()
        run(stage, workspace)
