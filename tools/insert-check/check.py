"""Cross-engine test after forced process exit with Windows process I/O counters."""
import csv
import ctypes
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
import threading
from array import array
from ctypes import wintypes

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/windows-api"))
from measure import fixture, digest, IDENTITY

CASES = ("seq", "kv", "local", "batch")
# Same key permutation as the published Windows experiment.
INPUT_SHA = "52c1d1a404171b46d4acb002897a07127086f5de1ae9a696ffe43a5186429684"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def io_counts(child):
    # IO_COUNTERS comprises six consecutive ULONGLONG fields. Counts include
    # standard streams and any Windows caching. They are not physical IOPS.
    fields = (ctypes.c_ulonglong * 6)()
    read_counters = ctypes.WinDLL("kernel32", use_last_error=True).GetProcessIoCounters
    read_counters.argtypes = [wintypes.HANDLE, ctypes.POINTER(ctypes.c_ulonglong)]
    read_counters.restype = wintypes.BOOL
    if not read_counters(int(child._handle), fields):
        raise ctypes.WinError(ctypes.get_last_error())
    return fields[0], fields[1], fields[3], fields[4]


def trial(program, db, source, op):
    result = {}
    with subprocess.Popen(program + [op, str(db), str(source)], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, cwd=db.parent) as child:
        timer = threading.Timer(180, child.kill)
        timer.start()
        try:
            def read():
                line = child.stdout.readline().strip()
                require(line, (op, db, "no response", child.poll()))
                return line

            if program[0] == "dotnet":
                require(read() == "DLL " + IDENTITY["1.149"], "unexpected DLL")
            if op != "write":
                require(read() == "PASS " + op and child.wait() == 0, (op, db))
                return
            for name in CASES:
                require(read() == "READY " + name, (op, name, db))
                before = io_counts(child)
                child.stdin.write("GO\n")
                child.stdin.flush()
                got, insert, commit = read().split()
                after = io_counts(child)
                require(got == name and min(int(insert), int(commit)) > 0, (got, name))
                io = [x - y for x, y in zip(after, before)]
                result[name] = dict(insert_ns=int(insert), commit_ns=int(commit),
                                    reads=io[0], writes=io[1], bytes_read=io[2], bytes_written=io[3])
            # Last Commit returned. The child is stopped before engine/tx disposal.
            require(child.poll() is None, "writer already closed")
            child.kill()
            require(child.wait() != 0, "writer exited normally")
            return result
        finally:
            timer.cancel()
            if child.poll() is None:
                child.kill()


def check_files(db):
    # All four tables have been updated, but no rollback should be pending.
    # DBreeze flips the sign bit of Int64, including zero, in the marker file.
    used = {"_DBreezeSchema", "10000001", "10000002", "10000003", "10000004"}
    unused = {"_DBreezeResources", "_DBreezeTextIndexer", "_DBreezeTranJrnl"}
    expected = {name + suffix for name in used | unused for suffix in ("", ".rol", ".rhp")}
    require({p.name for p in db.iterdir()} == expected, ("file set", db))
    for name in used | unused:
        marker = (db / (name + ".rhp")).read_bytes()
        require(marker == (bytes.fromhex("8000000000000000") if name in used else b""),
                ("unexpected marker", db, name))
        require((db / name).stat().st_size >= 64, ("missing root", db, name))


def export_csv(records, destination):
    require(len(records) == 12, "incomplete comparison")
    seen = set()
    rows = []
    for record in records:
        repeat, engine = record["repeat"], record["engine"]
        require(engine in ("rust", "net") and repeat in range(1, 7), "invalid run")
        require((engine, repeat) not in seen, "duplicate run")
        seen.add((engine, repeat))
        for mode in CASES:
            result = record["measurements"][mode]
            total = result["insert_ns"] + result["commit_ns"]
            rows.append(dict(engine=engine, repeat=repeat, mode=mode, count=100000,
                             commits=100 if mode == "batch" else 1, **result,
                             total_ns=total, per_second=round(1e14/total)))
    with destination.open("w", newline="", encoding="utf-8-sig") as file:
        writer = csv.DictWriter(file, fieldnames=list(rows[0]), delimiter=";")
        writer.writeheader()
        writer.writerows(rows)


def main():
    home = Path(sys.argv[1]).resolve()
    home.relative_to((ROOT / ".artifacts").resolve())
    require(os.environ.get("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH") == "0" and
            os.environ.get("DOTNET_TieredCompilation") == "0", "see tools/insert-check.ps1")
    out = home / "results"
    out.mkdir()
    fixture(out)
    source = out / "input.bin"
    require(digest(source) == INPUT_SHA, "key permutation has changed")
    with source.open("rb") as f:
        keys = array("i")
        keys.fromfile(f, 100001)
    require(keys.pop(0) == 100000 and sorted(keys) == list(range(100000)), "bad fixture")
    for mode, order in [("kv", keys), ("local", sorted(keys, key=lambda k: k >> 8))]:
        print(mode, "prefix changes", sum(a >> 8 != b >> 8 for a, b in zip(order, order[1:])))
    net = ["dotnet", str(home / "net/bin/InsertCheck/release/InsertCheck.dll")]
    rust = [str(home / "insert_check.exe")]
    programs = {"net": net, "rust": rust}
    records = []
    for repeat in range(6):
        for engine, peer in ([("rust", "net"), ("net", "rust")][::1 if repeat % 2 == 0 else -1]):
            db = out / f"{engine}-{repeat}"
            db.mkdir()
            obs = trial(programs[engine], db, source, "write")
            sizes = sorted(p.stat().st_size for p in db.iterdir() if p.name.isdigit())
            require(len(sizes) == 4, sizes)
            print(engine, repeat + 1, "ms", [round((x["insert_ns"]+x["commit_ns"])/1e6) for x in obs.values()],
                  "file lengths", sizes, flush=True)
            trial(programs[peer], db, source, "edit")
            trial(programs[engine], db, source, "verify")
            check_files(db)
            item = dict(engine=engine, repeat=repeat+1, measurements=obs, sizes=sizes)
            records.append(item)
            with (out / "results.jsonl").open("a", encoding="utf-8") as log:
                log.write(json.dumps(item) + "\n")
            print("PASS", engine, peer, engine, repeat + 1, flush=True)
    for name in CASES:
        for engine in programs:
            group = [r["measurements"][name] for r in records if r["engine"] == engine]
            total = [r["insert_ns"] + r["commit_ns"] for r in group]
            values = [round(median(r[k] for r in group) / (1e6 if k.endswith("_ns") else 1), 2)
                      for k in group[0]]
            print(name, engine, "median insert ms, commit ms, I/O", values,
                  "total ms", round(median(total)/1e6, 2), "rows/s", round(1e14/median(total)))
    export_csv(records, out / "windows-insert-1.149.csv")
    print("PASS 12 forced exits, 9 600 000 rows verified")


if __name__ == "__main__":
    main()
