"""Compare result arrays, errors and post-copy contents as variable-length records."""
import hashlib
import subprocess
import sys


def lengths():
    limit = 0x7fffffc7
    sizes = [i*2**28+j for i in range(9) for j in range(-64,65) if 0 <= i*2**28+j <= limit]
    state = 17
    for _ in range(8192):
        state = (state*1664525+1013904223) % 2**32
        sizes.append(state % (limit+1))
    for n in sizes:
        count = n * 8
        yield b"\xf9" if count > limit else b"\x04"+count.to_bytes(4,"little")


def compare(oracle, executable, *prefix):
    sections = {"slice": 896, "move": 113120, "grow": 476, "join": 69169,
                "many": 5175, "oversize": 6, "number": 692162, "double": 33030,
                "double-length": 9168}
    results = {}
    with subprocess.Popen(["dotnet", str(oracle), "byte-actions"], stdout=subprocess.PIPE) as net, \
            subprocess.Popen([*prefix, str(executable)], stdout=subprocess.PIPE) as rust:
        try:
            def read(stream, label, count):
                parts = stream.readline(1024).decode("ascii").strip().split("\t")
                if len(parts) != 3 or parts[:2] != [label, str(count)]:
                    sys.exit(f"Review block header {parts}, expected {label} {count}")
                size = int(parts[2])
                if size > 1 << 24 or size < count:
                    sys.exit(f"Invalid block size in {label}")
                data = stream.read(size)
                if len(data) != size:
                    sys.exit(f"Truncated {label} after {len(data)} bytes")
                return data

            def records(data):
                i = 0
                while i < len(data):
                    n = 1 + (data[i] if data[i] < 248 else 0)
                    yield data[i:i+n]
                    i += n
                if i != len(data):
                    sys.exit("Truncated byte record")

            for label, count in sections.items():
                a = read(net.stdout, label, count)
                b = read(rust.stdout, label, count)
                if a != b:
                    for idx, (x, y) in enumerate(zip(records(a), records(b))):
                        if x != y:
                            sys.exit(f"{label} case {idx}, .NET {x.hex()}, Rust {y.hex()}")
                    sys.exit(f"Block length mismatch in {label}")
                if sum(1 for _ in records(a)) != count:
                    sys.exit(f"Review record count in {label}")
                if label == "oversize" and a != b"\xf9" * count:
                    sys.exit("Unexpected oversized IList outcome")
                if label == "double-length" and a != b"".join(lengths()):
                    sys.exit("Unexpected DoubleArrayToByteArray overflow behavior")
                results[label] = (str(count), hashlib.sha256(a).hexdigest())
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                sys.exit("Unexpected byte action data or exit code")
        finally:
            for child in (net, rust):
                if child.poll() is None:
                    child.kill()
    print(f"Verified {sum(sections.values())} byte action records across {len(sections)} blocks")
    return results


if __name__ == "__main__":
    compare(*sys.argv[1:])
