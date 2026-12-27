"""Cross-check CLR utility values, exceptional inputs and state after errors."""
from collections import defaultdict
import hashlib
from itertools import product, zip_longest
from math import prod
import subprocess
import sys


# Read the OS counter in the same machine/VM as each tested process.
# WSL and its Windows host have different origins and clock resolutions.
def ticks(prefix):
    if prefix:
        if "--exec" not in prefix:
            raise ValueError(f"Unknown Linux launcher {prefix}")
        wsl=prefix[:prefix.index("--exec")+1]
        return int(subprocess.check_output([*wsl, "python3", "-c",
            "import time; print(time.clock_gettime_ns(6)//1000000)"],timeout=30))
    if sys.platform=="win32":
        import ctypes
        return ctypes.windll.kernel32.GetTickCount() & 0xFFFFFFFF
    import time
    return time.clock_gettime_ns(6)//1000000  # Linux CLOCK_MONOTONIC_COARSE


def run(cmd, limit, prefix=()):
    start=ticks(prefix)
    data=subprocess.check_output([*prefix,*cmd],timeout=limit)
    end=ticks(prefix)
    mask=0xFFFFFFFF
    width=(end-start)&mask
    if width>(limit+60)*1000:
        sys.exit(f"Invalid clock interval {start}..{end}")
    lines=data.splitlines()
    for pos,line in enumerate(lines):
        if not line.startswith(b"clock "):
            continue
        _,i,first,second=line.split()
        a=int(first)
        seed=a ^ 273326509 ^ (273326509>>19)
        seed^=seed>>8
        seed^=seed>>16
        seed^=seed<<11
        seed^=seed<<22
        seed&=mask
        if ((seed-start)&mask)>width:
            sys.exit(f"Default FastRandom seed {seed} outside {start}..{end}")
        b=842502087
        lo=(b^(b<<11))&mask
        if int(second)!=(lo^(lo>>8)^a^(a>>19)):
            sys.exit(f"Default FastRandom stream mismatch after {first}")
        # Keep the verified sample number, never the changing wall time.
        lines[pos]=b"clock "+i+b" in-range replay-ok"
    return lines


def reference_arrays():
    # Model CLR's zero-based loop independently of either client. A failed
    # assignment leaves the corresponding reference in the shallow copy.
    grids = [
        ([0], [-1]),
        ([3], [0]),
        ([3], [-1]),
        ([3], [-3]),
        ([3], [1]),
        ([2,2], [0,0]),
        ([2,2], [-1,0]),
        ([2,2], [1,0]),
        ([2,2], [0,-1]),
        ([2,2], [0,1]),
        ([2,2], [-1,-1]),
        ([2,2], [1,-1]),
        ([3,4], [-2,0]),
        ([3,4], [0,-2]),
        ([3,4], [-1,-1]),
        ([3,4], [0,0]),
        ([0,2], [1,0]),
        ([2,0], [-1,1]),
        ([2,3,2], [0,0,0]),
        ([2,3,2], [0,0,-1]),
        ([2,3,2], [0,-1,0]),
        ([2,3,2], [-1,0,0]),
        ([2,0,2], [0,1,1]),
        ([2,2], [-2147483648,0]),
        ([2,2], [0,2147483646]),
        ([2,2,2,2], [0,0,-1,0]),
        ([2,2,2,2], [0,0,0,-1]),
        ([2,2,2,2], [0,1,0,0]),
    ]

    def walk(shape, lower):
        for reversed_pos in product(*(range(n) for n in reversed(shape))):
            flat = 0
            for n, offset, coord in zip(shape, lower, reversed(reversed_pos)):
                if not 0 <= coord-offset < n:
                    raise IndexError()
                flat = flat*n + coord-offset
            yield flat

    def show(items, seen, kinds=True, base=10):
        encoded = []
        for v in items:
            if isinstance(v, str):
                encoded.append(v)
            else:
                kind, index = v
                number = seen.setdefault(v, len(seen))
                value = 777 if kind == "p" else base + (100 if kind == "s" else 0) + index
                encoded.append(f"{kind if kinds else ''}{number}={value}")
        return "[" + ",".join(encoded) + "]"

    for index, (shape, lower) in enumerate(grids):
        for clone, boxed, seed, layout in product(range(2), range(2), range(3), range(3)):
            source = ["_" if layout==2 and i%4==0 else ("s", i if layout==0 else i%3)
                      for i in range(prod(shape))]
            result = source.copy()
            copied = {0:("p",0)} if seed==1 and source else {}
            status = "ok"
            if seed!=2:
                try:
                    for i in walk(shape, lower):
                        if source[i]!="_":
                            key = source[i][1]
                            result[i] = copied.setdefault(key, ("d",key))
                except IndexError:
                    status = "IndexOutOfRangeException"
            yield (f"reference-bounds {index} {clone} {boxed} {seed} {layout} "
                   f"{status} {1+len(copied)} {show(result,{})}").encode()

    for rank, clone, low, target, seed in product((1,2), range(2), (-1,0,1), range(4), range(3)):
        child = [("s",i%2) for i in range(4)]
        parent = child.copy()
        parent[target] = "original"
        copied = {0:("p",0)} if seed==1 else {}
        status = "ok"
        try:
            for j in ([0,1,2,3] if rank==1 else [0,2,1,3]):
                if j == target:
                    if seed!=2:
                        for k in walk([2,2],[low,0]):
                            key = child[k][1]
                            child[k] = copied.setdefault(key,("d",key))
                    parent[j] = "partial"
                else:
                    key = parent[j][1]
                    parent[j] = copied.setdefault(key,("d",key))
        except IndexError:
            status = "IndexOutOfRangeException"
        seen = {}
        yield (f"reference-parents {rank} {clone} {low} {target} {seed} "
               f"{status} {2+len(copied)} {show(parent,seen,False,7)} {show(child,seen,False,7)}").encode()


    # Only explicit bindings register exact System.Object instances.
    # The containing arrays have their own entries in the dictionary.
    for clone, seed, mask in product(range(2), range(4), range(16)):
        owners = [(mask >> i) & 1 for i in range(4)]
        fresh = 3

        def ids(values, flags):
            nonlocal fresh
            result = []
            for i in values:
                if flags & (1 << i):
                    result.append("2")
                else:
                    result.append(str(fresh))
                    fresh += 1
            return ",".join(result)

        before = ids(owners, seed & 1)
        direct = ids((0, 1, 0, 1), seed)
        after = ids(owners, seed)
        yield (f"plain-object {clone} {seed} {mask} {1+(seed&1)} "
               f"{2+(seed&1)+(seed>>1)} {before} {direct} {after}").encode()


def compare_hnsw(oracle, executable, *prefix):
    net = run(["dotnet", str(oracle), "utility-hnsw"], 60)
    rust = run([str(executable), "--hnsw"], 60, prefix)
    if len(net) != 4096:
        sys.exit(f"Expected 4096 HNSW level draws, got {len(net)}")
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b or not a.startswith(f"hnsw {i} ".encode()):
            sys.exit(f"HNSW sample {i}, .NET {a!r}, Rust {b!r}")
    print("PASS 4096 NextDouble bit patterns and Graph.RandomLevel results (seed 42, M=15)")


def compare(oracle, executable, *prefix):
    expected = {"clock":4096, "bloom-owner": 4, "random": 65545, "bits": 1161, "invalid": 9, "default": 1,
                "null": 1, "hash": 66056, "stream": 66, "registry": 192, "delegate": 1,
                "capacity": 14, "integer": 78, "shape": 4627, "custom": 84,
                "callback": 103, "utf16": 65536}
    net = run(["dotnet", str(oracle), "utility-cases"],180)
    rust = run([str(executable)],240,prefix)
    blocks = defaultdict(list)
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review utility sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review utility observations {counts}")
    print(f"Verified {sum(counts.values())} utility samples across {len(counts)} blocks")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


if __name__ == "__main__":
    if sys.argv[3:4] == ["--hnsw"]:
        compare_hnsw(*sys.argv[1:3], *sys.argv[4:])
    elif sys.argv[3:4] == ["--reference-arrays"]:
        # Historical Rust regression only. CLR array emulation is outside the engine contract.
        observed = run([sys.argv[2], "--reference-arrays"], 60, sys.argv[4:])
        for i, (actual, model) in enumerate(zip_longest(observed, reference_arrays())):
            if actual != model:
                sys.exit(f"Review array retry {i}, Rust {actual!r}, expected {model!r}")
        print("Verified historical Rust array and object copy cases")
    else:
        compare(*sys.argv[1:])
