"""Reproduce the Windows random disk Insert test without retaining large databases."""
import argparse
from array import array
import csv
import ctypes as c
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import random
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


class Counters(c.Structure):
    _fields_ = [("size", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
        (s, c.c_size_t) for s in "peakws ws peakpp pp peaknp np page peakpage private".split()]


def memory(child):
    measure = c.WinDLL("psapi", use_last_error=True).GetProcessMemoryInfo
    measure.argtypes = [wintypes.HANDLE, c.POINTER(Counters), wintypes.DWORD]
    measure.restype = wintypes.BOOL
    data = Counters()
    data.size = c.sizeof(data)
    if not measure(int(child._handle), c.byref(data), data.size):
        raise c.WinError(c.get_last_error())
    return data


def trial(exe, source, root, budget):
    with tempfile.TemporaryDirectory(dir=root) as db:
        Path(db).resolve().relative_to(root)
        with subprocess.Popen([exe, source, db, str(budget)], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as child:
            try:
                if child.stdout.readline().strip() != "ready":
                    raise ValueError("warmup failed")
                base = memory(child)
                child.stdin.write("GO\n")
                child.stdin.flush()
                insert, commit = map(int, child.stdout.readline().split())
                peak = memory(child)
                child.stdin.write("GO\n")
                child.stdin.flush()
                if child.wait(timeout=60) != 0:
                    raise ValueError("worker failed")
            finally:
                if child.poll() is None:
                    child.kill()
        table = Path(db) / "table/10000001"
        digest = hashlib.sha256()
        with table.open("rb") as f:
            for block in iter(lambda: f.read(1024 * 1024), b""):
                digest.update(block)
        return dict(insert_ns=insert, commit_ns=commit, baseline_ws_B=base.ws,
                    peak_ws_B=peak.peakws, peak_commit_B=peak.peakpage,
                    file_B=table.stat().st_size, sha256=digest.hexdigest())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rows", nargs="+", type=int, default=[100000, 1000000])
    parser.add_argument("--mib", nargs="+", type=int, default=[16])
    parser.add_argument("--repeat", type=int, default=5)
    parser.add_argument("--sequential", action="store_true",
                        help="Generate increasing keys in the Rust worker without an input array")
    args = parser.parse_args()
    if (os.name != "nt" or min(args.rows) < 4000 or max(args.rows) >= 2**31
            or min(args.mib) < 1 or args.repeat < 1):
        parser.error("Windows x64, at least 4000 rows and positive limits required")
    parent = (ROOT / ".artifacts/draft-bench").resolve()
    parent.relative_to(ROOT)
    parent.mkdir(exist_ok=True, parents=True)
    home = Path(tempfile.mkdtemp(dir=parent)).resolve()
    print(home, flush=True)
    exe = home / "draft_bench.exe"
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / ".artifacts/target")).resolve()
    target.relative_to((ROOT / ".artifacts").resolve())
    env = dict(os.environ, TEMP=str(home), TMP=str(home), CARGO_TARGET_DIR=str(target))
    build = subprocess.run(["cargo", "build", "--release", "--lib", "--locked", "--offline",
                            "--message-format=json-render-diagnostics"],
                           cwd=ROOT, env=env, check=True, stdout=subprocess.PIPE)
    deps = sorted({f"-Ldependency={Path(path).parent}"
                   for item in map(json.loads, build.stdout.splitlines())
                   if item["reason"] == "compiler-artifact" and item["target"]["name"] != "dbreeze"
                   for path in item["filenames"] if path.endswith((".rlib", ".dll"))})
    subprocess.run(["rustc", "-O", "--edition", "2024", "--extern",
                    f"dbreeze={target / 'release/libdbreeze.rlib'}", *deps, "tools/insert-check/draft_bench.rs",
                    "-o", exe], cwd=ROOT, env=env, check=True)
    with (home / "measurements.csv").open("w", newline="", encoding="utf-8") as file:
        writer = None
        for count in args.rows:
            if shutil.disk_usage(home).free < (2 << 30) + count * 600:
                raise OSError("insufficient free space for both draft and table")
            source = home / "input.bin"
            with source.open("wb") as f:
                array("i", [-count if args.sequential else count]).tofile(f)
                if not args.sequential:
                    order = array("i", range(count))
                    random.Random(11).shuffle(order)
                    order.tofile(f)
                    del order
            expected = None
            for i in range(args.repeat):
                for budget in args.mib[::1 if i % 2 == 0 else -1]:
                    row = dict(order="sequential" if args.sequential else "random",
                               rows=count, node_MiB=budget, repeat=i+1,
                               **trial(exe, source, home, budget))
                    if expected and row["sha256"] != expected:
                        raise ValueError("table bytes differ")
                    expected = row["sha256"]
                    if not writer:
                        writer = csv.DictWriter(file, fieldnames=row, delimiter=";")
                        writer.writeheader()
                    writer.writerow(row)
                    file.flush()
                    print(count, budget, i+1, round((row["insert_ns"]+row["commit_ns"])/1e9, 3),
                          round(row["peak_ws_B"]/1048576, 1), flush=True)
            source.unlink()


if __name__ == "__main__":
    main()
