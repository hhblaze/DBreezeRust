"""Run the Windows x64 Select/Commit race, sampling between test phases."""
import argparse
import csv
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools/insert-check"))
from draft_bench import memory


def io_bytes(child):
    # IO_COUNTERS contains three operation counts then three byte counts.
    # These are process transfers, not physical device traffic.
    measure = ctypes.WinDLL("kernel32", use_last_error=True).GetProcessIoCounters
    measure.argtypes = [wintypes.HANDLE, ctypes.POINTER(ctypes.c_uint64)]
    measure.restype = wintypes.BOOL
    data = (ctypes.c_uint64 * 6)()
    if not measure(int(child._handle), data):
        raise ctypes.WinError(ctypes.get_last_error())
    return data[3], data[4]


def build_exchange(home, env):
    build = {
        "path": ".artifacts/dbreeze-net8-reference-1.149.2026.1227-1e5af7b3/DBreeze.dll",
        "sha256": "1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A",
    }
    dll = ROOT / build["path"]
    if hashlib.sha256(dll.read_bytes()).hexdigest().upper() != build["sha256"]:
        raise SystemExit("Incorrect DBreeze.Net8 DLL")
    env["DOTNET_ADD_GLOBAL_TOOLS_TO_PATH"] = "0"
    subprocess.run(["dotnet", "build", "tools/read-scope/ReadScope.csproj",
                    "-c", "Release", "--artifacts-path", home, "-p:NuGetAudit=false",
                    f"-p:DBreezeAssemblyReference={dll}"], cwd=ROOT, env=env, check=True)
    return home / "bin/ReadScope/release/ReadScope.dll", build["sha256"]


def main():
    parser = argparse.ArgumentParser()
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--read-heavy", action="store_true",
                       help="Race on a million keys, then exchange the database with .NET 1.149")
    modes.add_argument("--retention", action="store_true",
                       help="Hold rows across rewrites, then release one version at a time")
    modes.add_argument("--rows", action="store_true",
                       help="Compare row lifetimes across 64 short writer transactions per pass")
    modes.add_argument("--repeat", action="store_true",
                       help="Keep the same row for ten complete rewrites in 640 commits")
    modes.add_argument("--lifetime", action="store_true",
                       help="Compare .NET 1.149 and Rust rows on identical table copies")
    modes.add_argument("--row-contract", action="store_true",
                       help="Compare retained rows, nested reads and relocated blocks across Commit")
    modes.add_argument("--dotnet-costs", action="store_true",
                       help="Collect 1.149 read counters on two physical layouts")
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("The sampler requires Windows. The short Rust test is portable.")
    artifacts = (ROOT / ".artifacts").resolve()
    artifacts.mkdir(exist_ok=True)
    home = Path(tempfile.mkdtemp(dir=artifacts, prefix="read-pressure-"))
    print(home, flush=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", artifacts / "target")).resolve()
    target.relative_to(artifacts)
    env = dict(os.environ, TEMP=str(home), TMP=str(home), CARGO_TARGET_DIR=str(target))
    if args.lifetime or args.row_contract:
        sys.path.insert(0, str(ROOT / "tools/read-scope"))
        from row_lifetime import compare, compare_contract
        env["DOTNET_TieredCompilation"] = "0"
        reference = build_exchange(home, env)
        if args.row_contract:
            compare_contract(root=ROOT, home=home, env=env, reference=reference)
        else:
            compare(ROOT, home, env, reference, memory, io_bytes)
        return
    if args.dotnet_costs:
        sys.path.insert(0, str(ROOT / "tools/windows-api"))
        from measure import fixture
        fixture(home)
        env["DOTNET_TieredCompilation"] = "0"
        probe, digest = build_exchange(home, env)
        with tempfile.TemporaryDirectory(dir=home) as db:
            (Path(db) / "input.bin").write_bytes((home / "input.bin").read_bytes())
            subprocess.run(["dotnet", probe, db, digest, "--costs"],
                           check=True, env=env, cwd=home, timeout=180)
            (Path(db) / "costs.csv").replace(home / "costs.csv")
        return
    build = subprocess.run(
        ["cargo", "test", "--test", "read_pressure", "--release", "--no-run",
         "--locked", "--offline", "--message-format=json-render-diagnostics"],
        cwd=ROOT, env=env, check=True, stdout=subprocess.PIPE)
    exe, = [r["executable"] for r in map(json.loads, build.stdout.splitlines())
            if r.get("executable") and r["target"]["name"] == "read_pressure"]
    test = "committed_select_under_publication_pressure"
    env["DBREEZE_PRESSURE_PROFILE"] = "read-heavy" if args.read_heavy else "write-heavy"
    if args.retention:
        test = "one_row_keeps_a_version_across_whole_table_rewrites"
        env["DBREEZE_PRESSURE_PROFILE"] = "retention"
    rows = args.rows or args.repeat
    if rows:
        test = "retaining_a_point_row_during_batched_rewrites"
        env["DBREEZE_PRESSURE_PROFILE"] = "repeat" if args.repeat else "rows"
    if args.read_heavy:
        probe, digest = build_exchange(home, env)
    exchanged = False
    with subprocess.Popen([exe, "--nocapture", "--exact", test],
                          cwd=ROOT, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        timeout = threading.Timer(1200, p.kill)
        timeout.start()
        try:
            with (home / "samples.csv").open("w", newline="") as out:
                writer = csv.writer(out, lineterminator="\n")
                field = "versions_held" if args.retention else "commits"
                if rows:
                    field = "prior_version"
                counters = "temporary_files elapsed_ms" if rows else "selects overlapping_selects pinned_scans elapsed_ms"
                io = " process_read_bytes process_write_bytes" if rows else ""
                writer.writerow(f"stage {field} pages page_bytes nodes edge_bytes working_set private_bytes peak_working_set peak_commit {counters}{io}".split())
                counts, samples = {}, []
                for line in p.stdout:
                    print(line.rstrip(), flush=True)
                    if line.startswith(("READS ", "REWRITE ")):
                        _, turn, *numbers = line.split()
                        counts[turn] = numbers
                    if line.startswith("EXCHANGE "):
                        if not args.read_heavy or exchanged:
                            raise SystemExit("Unexpected database exchange")
                        path = (ROOT / line.strip().split(" ", 1)[1]).resolve(strict=True)
                        path.relative_to(artifacts / "test")
                        subprocess.run(["dotnet", probe, path, digest], check=True, env=env,
                                       cwd=home, timeout=180)
                        exchanged = True
                        p.stdin.write("ok\n")
                        p.stdin.flush()
                    if line.startswith("SAMPLE "):
                        _, stage, turn, *cache = line.split()
                        usage = memory(p)
                        samples.append(stage)
                        writer.writerow([stage, turn, *cache, usage.ws, usage.private, usage.peakws,
                                         usage.peakpage, *counts.pop(turn, [""] * len(counters.split())),
                                         *(io_bytes(p) if rows else ())])
                        out.flush()
                        p.stdin.write("ok\n")
                        p.stdin.flush()
            stages = ["pinned"] if args.read_heavy else ["pinned", "live", "live", "live", "pinned"]
            expected = ["initial"] + [
                s for stage in stages for s in (stage, "released")
            ] + ["reopened"]
            if args.retention:
                expected = ["baseline", "shared"] + ["distinct"] * 4 + ["drop"] * 4
            if args.rows:
                expected = [s for k in ("idle", "owned", "lazy", "loaded", "pin")
                            for s in ("before", k, "dropped")]
            if args.repeat:
                expected = ["before", "retained"] * 10 + ["dropped"]
            if p.wait() or counts or exchanged != args.read_heavy or samples != expected:
                raise SystemExit("Incomplete read pressure test")
        finally:
            timeout.cancel()
            if p.poll() is None:
                p.kill()


if __name__ == "__main__":
    main()
