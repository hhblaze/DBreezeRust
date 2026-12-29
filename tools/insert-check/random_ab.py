"""Run matched dbreeze random insertion probes one at a time on Windows x64."""

import argparse
import csv
import ctypes as c
import datetime
import hashlib
import subprocess
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

from draft_bench import memory

ROOT = Path(__file__).resolve().parents[2]
ART = (ROOT / ".artifacts").resolve()
kernel = c.WinDLL("kernel32", use_last_error=True)
U64 = c.c_uint64
P = c.POINTER(U64)
kernel.GetProcessTimes.argtypes = [w.HANDLE, P, P, P, P]
kernel.QueryProcessCycleTime.argtypes = [w.HANDLE, P]
kernel.GetProcessIoCounters.argtypes = [w.HANDLE, P]
kernel.GetSystemTimes.argtypes = [P, P, P]
FIXTURES = {
    "10000.bin": "b6f6bf42bf60b872ea20dcc3a739928905c11336f0b05876f7b505dbc3463f99",
    "1000000.bin": "defbc8e3ca9fcc241ebd6e93c91d054560f15634889ae8046a55c316ffed450d",
}
EXPECTED = -7139303159362386508


def counters(child):
    handle = int(child._handle)
    items = [U64() for _ in range(8)]
    refs = [c.byref(x) for x in items]
    data = (U64 * 6)()
    if not (
        kernel.GetSystemTimes(*refs[:3])
        and kernel.GetProcessTimes(handle, *refs[3:7])
        and kernel.QueryProcessCycleTime(handle, refs[7])
        and kernel.GetProcessIoCounters(handle, data)
    ):
        raise c.WinError(c.get_last_error())
    idle, system, apps, _, _, os_time, user, cycles = (i.value for i in items)
    return {
        "kernel_100ns": os_time,
        "user_100ns": user,
        "cycles": cycles,
        "cpu_capacity_100ns": system + apps,
        "cpu_idle_100ns": idle,
        "read_ops": data[0],
        "write_ops": data[1],
        "read_bytes": data[3],
        "write_bytes": data[4],
    }


def run(binary, fixtures, case, work, verify):
    with tempfile.TemporaryDirectory(dir=work) as directory:
        cmd = [binary, directory, fixtures, case]
        if verify:
            cmd.append("--verify-all")
        with subprocess.Popen(
            cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        ) as child:
            try:
                stamps = []
                for phase in ("ready", "done"):
                    if child.stdout.readline().strip() != phase:
                        raise ValueError(f"{binary} failed at {phase}")
                    stamps.append(counters(child))
                    if phase == "done":
                        peak = memory(child)
                    child.stdin.write("go\n")
                    child.stdin.flush()
                stdout, _ = child.communicate(timeout=180)
                if child.returncode:
                    raise RuntimeError(f"{binary} failed verification")
            finally:
                if child.poll() is None:
                    child.kill()
        n, opening, sort, insert, commit, drop, checksum = map(int, stdout.strip().split(","))
        if n != 1_000_000 or checksum != EXPECTED or min(insert, commit) <= 0:
            raise ValueError(stdout)
        files = list((Path(directory) / "main").iterdir())
        size = sum(p.stat().st_size for p in files)
        a, b = stamps
        changes = {name: b[name] - a[name] for name in a}
        busy = changes["cpu_capacity_100ns"] - changes["cpu_idle_100ns"]
        others = busy - changes["kernel_100ns"] - changes["user_100ns"]
        return dict(
            open_ns=opening,
            sort_ns=sort,
            insert_ns=insert,
            commit_ns=commit,
            drop_ns=drop,
            elapsed_ns=opening + sort + insert + commit + drop,
            operations=n,
            checksum=checksum,
            closed_bytes=size,
            peak_ws=peak.peakws,
            peak_private=peak.peakpage,
            **changes,
            other_cpu_pct=round(100 * others / changes["cpu_capacity_100ns"], 3),
        )


def host_clock():
    idle, os_time, user = U64(), U64(), U64()
    if not kernel.GetSystemTimes(c.byref(idle), c.byref(os_time), c.byref(user)):
        raise c.WinError(c.get_last_error())
    return os_time.value + user.value, idle.value


def idle_window(deadline):
    # Check before a complete pair. Never discard a sample based on its timing.
    total, idle = host_clock()
    while time.monotonic() < deadline:
        time.sleep(0.5)
        end, rest = host_clock()
        if end > total:
            load = 100 * (1 - (rest - idle) / (end - total))
            if load <= 10:
                return round(load, 3)
        total, idle = end, rest
    raise TimeoutError("No quiet interval available for the next pair")


def compare(work, fixtures, labels, rounds, cases, out, verify_all, quiet_seconds):
    for name, digest in FIXTURES.items():
        if hashlib.sha256((fixtures / name).read_bytes()).hexdigest() != digest:
            raise ValueError(name)
    if len(set(labels)) != len(labels) or not labels or rounds <= 0:
        raise ValueError("Invalid pair or rounds")
    sizes = {}
    with out.open("x", encoding="ascii", newline="") as file:
        writer = None
        deadline = time.monotonic() + quiet_seconds
        for i in range(1, rounds + 1):
            load = idle_window(deadline) if quiet_seconds else None
            pairs = [(label, case) for case in cases for label in labels]
            if len(labels) == 1 and len(cases) > 2:
                # A balanced rotation of order within the round.
                shift = ((i - 1) // 2) % len(pairs)
                pairs = pairs[shift:] + pairs[:shift]
            if i % 2 == 0:
                pairs.reverse()
            for position, (label, case) in enumerate(pairs, 1):
                started = datetime.datetime.now().astimezone().isoformat(timespec="milliseconds")
                row = run(work / (label + ".exe"), fixtures, case, work, verify_all)
                if row["closed_bytes"] != sizes.setdefault(case, row["closed_bytes"]):
                    raise ValueError(f"Different file lengths {row}")
                record = dict(
                    round=i, slot=position, build=label, case=case, started=started, **row
                )
                if load is not None:
                    record["cpu_before_pair_pct"] = load
                if writer is None:
                    writer = csv.DictWriter(file, fieldnames=record, lineterminator="\n")
                    writer.writeheader()
                writer.writerow(record)
                file.flush()
                print(
                    i,
                    case,
                    label,
                    *[round(row[k] / 1e6, 2) for k in ("insert_ns", "commit_ns", "elapsed_ns")],
                    "ms",
                    row["cycles"] // 1_000_000,
                    "Mcycles",
                    row["other_cpu_pct"],
                    "% other CPU",
                    flush=True,
                )


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("work", type=Path)
    cli.add_argument("fixtures", type=Path)
    cli.add_argument("output")
    cli.add_argument("labels", nargs="+")
    cli.add_argument("--rounds", type=int, default=12)
    cli.add_argument(
        "--cases", nargs="+", choices=["random", "seq", "sorted", "sorted-refs"], default=["random"]
    )
    cli.add_argument("--verify-all", action="store_true")
    cli.add_argument(
        "--quiet-seconds",
        type=int,
        default=0,
        help="Only start rounds below 10 percent host load, bounded by this total series duration",
    )
    args = cli.parse_args()
    base = args.work.resolve(strict=True)
    base.relative_to(ART)
    compare(
        base,
        args.fixtures,
        args.labels,
        args.rounds,
        args.cases,
        base / (args.output + ".csv"),
        args.verify_all,
        args.quiet_seconds,
    )
