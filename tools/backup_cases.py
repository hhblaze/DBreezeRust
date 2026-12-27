"""Replay identical valid and malformed IBP archives with the public APIs."""
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from struct import pack
import subprocess
import sys
import tempfile


def command(table, kind, payload=b""):
    return pack(">IQB", len(payload)+9, table, kind)+payload


def write(table, kind, offset, data):
    return command(table, kind, pack(">Q", (offset % (1 << 64)) ^ (1 << 63))+data)


def samples():
    initial = write(7, 0, 0, b"A")
    second = write(7, 0, 0, b"B")
    result = [{}, {"\ue000": second, "\U00010000": initial},
              {"1": b"", "2": b""}, {"2": second, "10": initial},
              {"3": initial*201 + second}, {"1": initial, "2": b"", "3": second}]
    for table in (0, 1, 123, *range(2**64-6, 2**64)):
        for kind in (0, 1, 2):
            prefix = write(table, kind, 2, b"abc")
            for tail in (b"", write(table, kind, 3, b"1"), write(table, kind, 12, b""),
                         command(table, 3), command(table, 4), command(table, 5),
                         command(table, 5) + write(table, kind, 5, b"hello")):
                result.append({"1": prefix, "2": tail})
    for n in (65535,65536,65537,131073):
        result.append({"1": write(12, 0, 0, (bytes(range(256))*513)[:n])})
    for kind in (3, 4, 5):
        h = command(12, kind)
        for tail in (b"", h, write(12, kind % 3, 1, b"x")):
            result.append({"1": h+tail})
    for length in range(len(initial)):
        result.append({"1": initial+second[:length]})
    for size in (0,1,8,9,10,16,17,18,19,2**31-1,2**31,2**32-1):
        result.append({"1": pack(">I", size)+initial[4:]})
    for kind in range(256):
        result.append({"1": command(1, kind, b"\x01")})
    for kind in (0, 1, 2):
        for offset in (-1,-2**63,2**63-2,2**63-1):
            result.append({"1": write(1, kind, offset, b"ab")})
    return result


def compare(oracle, executable):
    groups = defaultdict(list)
    cases = samples()
    with tempfile.TemporaryDirectory(dir=".artifacts") as work:
        source = Path(work)/"in"
        net = Path(work)/"net"
        rust = Path(work)/"rust"
        for n,archives in enumerate(cases):
            folder = source/str(n)
            folder.mkdir(parents=True)
            if n==0:
                (folder/"DBREEZE_ibp_1").write_bytes(b"ignored")
                (folder/"dbreeze_ibp_dir").mkdir()
            for filename, data in archives.items():
                (folder/("dbreeze_ibp_"+filename)).write_bytes(data)

        def run(args):
            return subprocess.check_output([*args, str(source), str(len(cases))], timeout=300).splitlines()

        left = run(["dotnet", str(oracle), "backup-cases", str(net)])
        right = run([str(executable), str(rust)])
        if left != right:
            sys.exit(f"Review backup results {len(left)} vs {len(right)} "
                     f"{[(i,a,b) for i,(a,b) in enumerate(zip(left,right)) if a!=b][:6]}")
        for line in left:
            groups[line.split()[0].decode()].append(line)
        if b"event stop" not in left or b"state 0 0" not in left:
            sys.exit("Missing progress or cancellation result")
        if (net/"1"/"7").read_bytes()!=b"B":
            sys.exit("Wrong UTF-16 ordinal archive order")

        def contents(path):
            return sorted((p.name,sha256(p.read_bytes()).hexdigest()) for p in path.iterdir())

        for n,archives in enumerate(cases):
            a = contents(net/str(n))
            b = contents(rust/str(n))
            if a!=b:
                sys.exit(f"Review restored files {n} {a} {b}")
            inputs = sorted((name,sha256(data).hexdigest()) for name,data in archives.items())
            groups["files"].append(repr((n,inputs,a)).encode())
    counts = {k:len(rows) for k,rows in groups.items()}
    if counts!={"init":6,"folder":70,"active":8,"paths":10,"state":15,"event":43,
                "progress":1245,"replay":510,"files":510}:
        sys.exit(f"Review backup groups {counts}")
    print(f"Verified {sum(counts.values())} backup results in {len(counts)} groups")
    return {k:(str(len(rows)),sha256(b"\n".join(rows)).hexdigest()) for k,rows in groups.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
