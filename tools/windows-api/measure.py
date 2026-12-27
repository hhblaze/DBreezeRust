"""Run one engine at a time on fresh databases under .artifacts."""
import hashlib
import itertools
import json
import os
import platform
import subprocess
import datetime
import winreg

from array import array
from pathlib import Path
import random
import sys


def fixture(folder, n=100000):
    assert sys.byteorder == 'little'
    seed = random.Random(11)
    order = list(range(n))
    seed.shuffle(order)
    with (folder / 'input.bin').open('wb') as f:
        array('i', [n]).tofile(f)
        array('i', order).tofile(f)
        array('f', (seed.getrandbits(16) - 32768 for _ in range(10200 * 32))).tofile(f)


ENGINES = ("1.138", "1.147", "rust")
IDENTITY = {
    "1.138": "1.138.2026.603 160C80EFA9A21C04BBFBF0FF284BF92B5E87CD053C188C5145B0AFD366495C4C",
    "1.147": "1.147.2026.1224 DD46F95516C34A0B6C1F0FA883C502EF4443AB6D4C5FCC4FC29E9AE0B27A7534",
    "1.148": "1.148.2026.1225 7FA760AD4C9290DE068EA7ECA26D48BF61A24A170C5908224147578BBC86F456",
    "1.149": "1.149.2026.1227 1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A",
}
ROOT = Path(__file__).resolve().parents[2]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stamp():
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def main():
    out = Path(sys.argv[1]).resolve()
    out.relative_to((ROOT / ".artifacts/windows-api").resolve())
    assert os.environ["DOTNET_ADD_GLOBAL_TOOLS_TO_PATH"] == "0"
    assert os.environ["DOTNET_TieredCompilation"] == "0"
    data = out / "input.bin"
    results = out / "runs.jsonl"
    if results.exists():
        raise FileExistsError(results)
    fixture(out)
    programs = {e: ["dotnet", str(out / e / "bin/Compare/release/Compare.dll")] if e != "rust"
                else [str(out / "compare.exe")] for e in ENGINES}
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as reg:
        cpu = winreg.QueryValueEx(reg, "ProcessorNameString")[0].strip()
    meta = dict(start=stamp(), cpu=cpu, threads=os.cpu_count(), os=platform.version(),
                system=platform.system(), machine=platform.machine(), volume=out.drive.rstrip(":"),
                rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
                version="0.117.0", sha256=digest(data), tiered_compilation=False,
                library=digest(ROOT / ".artifacts/target/release/libdbreeze.rlib"),
                executables={e: digest(Path(v[-1])) for e, v in programs.items()},
                sources={f: digest(Path(__file__).with_name(f)) for f in ("compare.rs", "Program.cs", "Compare.csproj")})
    print(json.dumps(meta, ensure_ascii=False))
    for group in ("rows", "search"):
        for mode in ("disk", "memory"):
            for run, engines in enumerate(itertools.permutations(ENGINES), 1):
                for engine in engines:
                    key = f"{group}-{mode}-{run}-{engine}"
                    db = out / key
                    db.mkdir()
                    log = out / (key + ".txt")
                    print(stamp(), "start", key, flush=True)
                    with log.open("wb") as stream:
                        rc = subprocess.call(programs[engine] + [str(db), mode, str(data), group],
                                             cwd=db, stdout=stream, stderr=subprocess.STDOUT, timeout=600)
                    rows = log.read_text(encoding="utf-8-sig").splitlines()
                    if rc:
                        raise RuntimeError((key, rc, rows[-6:]))
                    if engine != "rust":
                        identity = rows.pop(0)
                        if not identity.startswith("DLL " + IDENTITY[engine] + " "):
                            raise RuntimeError(identity)
                        runtime = identity.split()[-1]
                        if meta.setdefault("runtime", runtime) != runtime:
                            raise RuntimeError(identity)
                    observed = {}
                    ids = []
                    for line in rows:
                        if line.startswith("IDs "):
                            ids = list(map(int, line[4:].split(",")))
                            continue
                        label, count, ns, checksum = line.split(",")
                        if label in observed or int(ns) <= 0 or int(count) <= 0:
                            raise RuntimeError(line)
                        observed[label] = [int(count), int(ns), int(checksum)]
                    if len(observed) != (16 if group == "rows" else 5) or len(ids) != (0 if group == "rows" else 2000):
                        raise RuntimeError((key, list(observed), len(ids)))
                    entry = dict(mode=mode, group=group, run=run, engine=engine, observed=observed, ids=ids)
                    with results.open("a", encoding="utf-8") as f:
                        f.write(json.dumps(entry, separators=(",", ":")) + "\n")
                    print(stamp(), "pass", key, round(sum(v[1] for v in observed.values()) / 1e9, 3), "s", flush=True)
    meta["finish"] = stamp()
    meta["comparators"] = IDENTITY
    (out / "environment.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
    print("PASS 72 processes")


if __name__ == "__main__":
    main()
