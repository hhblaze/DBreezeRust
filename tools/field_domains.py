"""Streaming comparison of scalar fields and a separate set of wrong lengths."""
from pathlib import Path
import hashlib
import subprocess
import sys


def compare_chunked(net, rust, label, count, width):
    digest = hashlib.sha256()
    for start in range(0, count, 65536):
        length = width * min(65536, count - start)
        a, b = net.read(length), rust.read(length)
        if len(a) != length or len(b) != length:
            raise ValueError(f"truncated stream at {label} {start}")
        if a != b:
            offset = next(i for i, (x, y) in enumerate(zip(a, b)) if x != y)
            pos = offset // width * width
            raise ValueError(f"{label} input {start + offset // width} "
                             f"net={a[pos:pos+width].hex()} rust={b[pos:pos+width].hex()}")
        digest.update(a)
    return digest.hexdigest()


def compare(oracle, executable):
    reference = ["dotnet", str(oracle), "small-fields"]
    observed = [str(executable)]
    results = {}
    edge_cases = 0
    with subprocess.Popen(reference, stdout=subprocess.PIPE) as net, \
            subprocess.Popen(observed, stdout=subprocess.PIPE) as rust:
        try:
            for _ in range(32):
                reference_line = net.stdout.readline(1024).decode("ascii").strip()
                rust_line = rust.stdout.readline(1024).decode("ascii").strip()
                signature, n, width = reference_line.split("\t")
                path, ty, count, size = rust_line.split("\t")
                if (n, width) != (count, size) or signature in results:
                    raise ValueError(f"field shape: {reference_line} vs {rust_line}")
                digest = compare_chunked(net.stdout, rust.stdout, signature, int(n), int(width))
                edge_count, edge_digest = "-", "-"
                if signature.endswith("(Byte[])"):
                    # For widths 0, 1, 2 enumerate every possible input. For
                    # 3..5, enumerate each two-byte prefix with three suffixes.
                    valid = {256: 1, 65536: 2, 16777216: 3}[int(n)]
                    extra = sum(k for i, k in enumerate([1, 256, 65536] + [3*65536]*3) if i != valid)
                    edge_cases += extra
                    edge_count = str(extra)
                    edge_digest = compare_chunked(net.stdout, rust.stdout, signature + " width", extra, 3)
                results[signature] = (path, ty, count, digest, edge_count, edge_digest)
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                raise ValueError("unexpected extra fields or failed probe")
        finally:
            for process in (net, rust):
                if process.poll() is None:
                    process.kill()
    total = sum(int(v[2]) for v in results.values())
    print(f"Verified {len(results)} field overloads, {total} exact inputs, {edge_cases} wrong widths")
    return results


if __name__ == "__main__":
    for method, record in compare(Path(sys.argv[1]), Path(sys.argv[2])).items():
        print(method, *record, sep="\t")
