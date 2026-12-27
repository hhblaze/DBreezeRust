"""Byte sequence comparisons. Compare complete records including magnitudes."""
import hashlib
import subprocess
import sys


def compare(oracle, executable, *prefix):
    sections = [
        ("pair", 277108, 35, (
            "_Equals", "_ByteArrayEquals", "IfStringArrayStartsWith", "IfStringArraySmallerThen",
            "IfStringArraySmallerOrEqualThen", "IfStringArrayBiggerThen", "IfStringArrayBiggerOrEqualThen",
            "_ByteArrayEquals_EqualityBrokenIndex", "IndexOfByteArray", "Compare",
        )),
        ("pointer", 134546, 2, ("_IfPointerIsEmpty", "_IfDynamicDataPointerIsEmpty")),
        ("text", 385, 8, ("IndexOfStringInByteArray", "indexOfStringInByteArray")),
    ]
    result = {}
    with subprocess.Popen(["dotnet", str(oracle), "byte-relations"], stdout=subprocess.PIPE) as net, \
            subprocess.Popen([*prefix, str(executable)], stdout=subprocess.PIPE) as rust:
        try:
            for label, count, width, methods in sections:
                digest = hashlib.sha256()
                for start in range(0, count, 32768):
                    size = min(count - start, 32768) * width
                    a, b = net.stdout.read(size), rust.stdout.read(size)
                    if len(a) != size or len(b) != size:
                        sys.exit(f"Truncated {label} at {start}")
                    if a != b:
                        j = next(i for i, (x, y) in enumerate(zip(a, b)) if x != y) // width
                        part = slice(width * j, width * (j + 1))
                        sys.exit(f"{label} case {start+j}, .NET {a[part].hex()}, Rust {b[part].hex()}")
                    digest.update(a)
                for method in methods:
                    result[method] = [label, str(count), digest.hexdigest()]
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                sys.exit("Unexpected byte relation data or exit code")
        finally:
            for child in (net, rust):
                if child.poll() is None:
                    child.kill()
    print("Verified 277108 byte pairs, 134546 pointer inputs, 385 encoded searches")
    return result


if __name__ == "__main__":
    compare(*sys.argv[1:])
