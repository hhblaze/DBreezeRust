"""Compare separate processes with copies of a common release .NET table."""
import csv
import json
import shutil
import subprocess
import tempfile
import threading
from pathlib import Path


def build_rust(root, home, env, name):
    build = subprocess.check_output(
        ["cargo", "build", "--release", "--lib", "--locked", "--offline",
         "--message-format=json-render-diagnostics"], cwd=root, env=env)
    deps = sorted({f"-Ldependency={Path(path).parent}"
                   for item in map(json.loads, build.splitlines())
                   if item["reason"] == "compiler-artifact" and item["target"]["name"] != "dbreeze"
                   for path in item["filenames"] if path.endswith((".rlib", ".dll"))})
    lib = Path(env["CARGO_TARGET_DIR"]) / "release/libdbreeze.rlib"
    exe = home / (name + ".exe")
    subprocess.run(["rustc", "-O", "--edition", "2024", "-Dwarnings", "--extern",
                    f"dbreeze={lib}", *deps, f"tools/read-scope/{name}.rs",
                    "-o", exe], cwd=root, env=env, check=True)
    return exe


def sample(cmd, db, env, memory, io_bytes):
    data = []
    cursor = ""
    with subprocess.Popen(cmd, cwd=db.parent, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as p:
        timeout = threading.Timer(240, p.kill)
        timeout.start()
        try:
            for line in p.stdout:
                if line.startswith("CURSOR "):
                    cursor = int(line.split()[1])
                    continue
                if not line.startswith("SAMPLE "):
                    continue
                _, point, step, managed = line.split()
                mem = memory(p)
                reads, writes = io_bytes(p)
                if point == "held":
                    start_r, start_w = reads, writes
                data.append([point, int(step), mem.private, mem.peakpage, mem.ws,
                             managed if managed != "-" else "", reads - start_r,
                             writes - start_w, len(list(db.glob("*.tmp"))), cursor])
                p.stdin.write("ok\n")
                p.stdin.flush()
            if p.wait() or [r[:2] for r in data] != [
                    ["held", 0], ["write", 1], ["write", 16], ["write", 32],
                    ["write", 64], ["released", 64]]:
                raise RuntimeError(f"Incomplete process: {cmd}")
        finally:
            timeout.cancel()
            if p.poll() is None:
                p.kill()
    if data[-1][-2] or list(db.glob("*.tmp")):
        raise RuntimeError("Temporary file outlived the reader")
    return data


def compare(root, home, env, reference, memory, io_bytes):
    probe, sha = reference
    rust = build_rust(root, home, env, "row_lifetime")

    def command(engine, db, mode):
        if engine == "net":
            return ["dotnet", probe, db, sha, "--lifetime", mode]
        return [rust, db, mode]

    both = ("idle", "owned", "missing", "lazy", "scoped", "loaded", "cursor")
    with tempfile.TemporaryDirectory(dir=home) as tmp, (home / "lifetime.csv").open("w", newline="") as out:
        seed = Path(tmp) / "seed"
        subprocess.run(command("net", seed, "seed"), cwd=home, env=env, check=True, timeout=180)
        files = ["10000001", "10000001.rol", "10000001.rhp"]
        sizes = [(seed / name).stat().st_size for name in files]
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow("engine mode stage commits private_bytes peak_commit working_set managed_live read_delta write_delta temporary_files cursor_revision table_growth rol_growth rhp_growth".split())
        for mode in (*both, "pin", "snapshot", "committed", "live", "live-loaded"):
            for engine in ("net", "rust") if mode in both else ("rust",):
                with tempfile.TemporaryDirectory(dir=home) as folder:
                    db = Path(folder) / "db"
                    shutil.copytree(seed, db)
                    rows = sample(command(engine, db, mode), db, env, memory, io_bytes)
                    if mode not in ("pin", "snapshot", "cursor") and any(row[-2] for row in rows):
                        raise RuntimeError(f"{engine} {mode} retained a temporary file")
                    growth = [(db / name).stat().st_size - size for name, size in zip(files, sizes)]
                    other = "rust" if engine == "net" else "net"
                    subprocess.run(command(other, db, "verify"), cwd=home, env=env, check=True, timeout=180)
                    for row in rows:
                        writer.writerow([engine, mode, *row, *(growth if row[0] == "released" else [""] * 3)])
                    out.flush()
                    print(engine, mode, *rows[-2], "growth", *growth, flush=True)


def compare_contract(root, home, env, reference, rust=None):
    """Keep the original observations on a mismatch. Never bless Rust-specific values."""
    probe, sha = reference
    rust = rust or build_rust(root, home, env, "live_rows")

    def run(engine, db, action):
        cmd = (["dotnet", probe, db, sha, "--row-contract", action]
               if engine == "net" else [rust, db, action])
        stdout = subprocess.check_output(cmd, env=env, text=True, cwd=home, timeout=100)
        if action == "disposed":
            print(stdout.splitlines()[-1])
        result = {}
        for line in stdout.splitlines():
            if line.startswith("ROW "):
                _, stage, key, value = line.split(" ", 3)
                if (stage, key) in result:
                    raise ValueError(f"Duplicate observation {line}")
                result[stage, key] = value
        if action == "write" and len(result) != 54:
            raise ValueError(f"Incomplete observations: {len(result)}")
        return result

    mismatches = 0
    with (home / "row-contract.csv").open("w", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(["creator", "stage", "operation", "net", "rust", "match"])
        for creator in ("net", "rust"):
            with tempfile.TemporaryDirectory(dir=home) as tmp:
                seed = Path(tmp) / "seed"
                run(creator, seed, "seed")
                run("net", seed, "disposed")
                results = {}
                for engine in ("net", "rust"):
                    db = Path(tmp) / engine
                    shutil.copytree(seed, db)
                    results[engine] = run(engine, db, "write")
                    for verifier in ("net", "rust"):
                        run(verifier, db, "verify")
                if results["net"].keys() != results["rust"].keys():
                    raise ValueError("Inconsistent observation keys")
                for key, expected in results["net"].items():
                    actual = results["rust"][key]
                    writer.writerow([creator, *key, expected, actual, int(expected == actual)])
                    if expected != actual:
                        print("DIFF", creator, *key, expected, actual)
                        mismatches += 1
                print("Verified both engines after reopening each copy created from", creator)
    if mismatches:
        raise SystemExit(f"{mismatches} retained-row differences in 108 comparisons")
    print("PASS 108 retained-row comparisons")
