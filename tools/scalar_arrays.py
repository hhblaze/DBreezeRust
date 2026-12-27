"""Compare null, length, marker and UTF-16 boundary cases as binary streams."""
from pathlib import Path
import hashlib
import runpy
import subprocess
import sys


def compare_arrays(oracle, executable, *prefix):
    result = {}
    with subprocess.Popen(["dotnet", str(oracle), "scalar-arrays"], stdout=subprocess.PIPE) as net, \
            subprocess.Popen([*prefix, str(executable)], stdout=subprocess.PIPE) as rust:
        try:
            for _ in range(42):
                signature = net.stdout.readline(1024).decode("ascii").strip()
                path, ty = rust.stdout.readline(1024).decode("ascii").strip().split("\t")
                if not signature.endswith("(Byte[])") or signature in result:
                    sys.exit(f"Review scalar array signature {signature}")
                count = 1 + 18 * 256 + 7 * 4
                if signature == "Char To_Char(Byte[])":
                    count += 1024 * (1024 + 256)
                width = 17 if "To_Decimal_BigEndian" in signature else 9
                if width == 17:
                    count += 6 * 65536
                digest = hashlib.sha256()
                for start in range(0, count, 65536):
                    size = min(count - start, 65536) * width
                    a, b = net.stdout.read(size), rust.stdout.read(size)
                    if len(a) != size or len(b) != size:
                        sys.exit(f"Truncated stream for {signature} at {start}")
                    if a != b:
                        j = next(i for i, (x, y) in enumerate(zip(a, b)) if x != y) // width
                        part = slice(width * j, width * (j + 1))
                        sys.exit(f"{signature} case {start+j}, .NET {a[part].hex()}, Rust {b[part].hex()}")
                    if not start:
                        null = {1: "null", 2: "IndexOutOfRangeException", 3: "NullReferenceException",
                                4: "ArgumentNullException"}[a[0]]
                    digest.update(a)
                result[signature] = [path, ty, str(count), digest.hexdigest(), null]
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                sys.exit("Unexpected scalar input data or exit code")
        finally:
            for child in (net, rust):
                if child.poll() is None:
                    child.kill()
    if len(result) != 42 or sum(int(x[2]) for x in result.values()) != 2291906:
        sys.exit("Review scalar reader coverage")
    print(f"Verified {len(result)} byte array readers across {sum(int(x[2]) for x in result.values())} cases")
    return result


def compare_floats(oracle, executable, *prefix):
    """Include the nullable encoder, decoded IEEE bits and non-finite exceptions."""
    integer = runpy.run_path(str(Path(__file__).with_name("float_reference.py")))
    result = {}
    with subprocess.Popen(["dotnet", str(oracle), "float-fields"], stdout=subprocess.PIPE) as net, \
            subprocess.Popen([*prefix, str(executable)], stdout=subprocess.PIPE) as rust:
        try:
            for label, count, width in (("f32", 65536, 9), ("f64", 524288, 18),
                                        ("ties32", 2330, 13), ("ties64", 9640, 26),
                                        ("raw32", 6080, 8), ("raw64", 588854, 17)):
                records = integer["reference"](label)
                digest = hashlib.sha256()
                for start in range(0, count, 65536):
                    size = min(count - start, 65536) * width
                    a, b = net.stdout.read(size), rust.stdout.read(size)
                    if len(a) != size or len(b) != size:
                        sys.exit(f"Truncated {label} stream at {start}")
                    if a != b:
                        j = next(i for i, (x, y) in enumerate(zip(a, b)) if x != y) // width
                        part = slice(width * j, width * (j + 1))
                        sys.exit(f"{label} case {start+j}, .NET {a[part].hex()}, Rust {b[part].hex()}")
                    integer["verify"](a, records, label, start, width)
                    digest.update(a)
                if next(records, None) is not None:
                    sys.exit(f"Unexpected integer reference tail for {label}")
                result[label] = [str(count), digest.hexdigest()]
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                sys.exit("Unexpected floating point data or exit code")
        finally:
            for child in (net, rust):
                if child.poll() is None:
                    child.kill()
    print("Verified .NET, Rust and integer reference for 65536 single and 524288 double inputs, 11970 rounding cases and 594934 raw fields")
    return result


if __name__ == "__main__":
    if sys.argv[1] == "--floats":
        compare_floats(Path(sys.argv[2]), sys.argv[3], *sys.argv[4:])
        sys.exit(0)
    for method, row in compare_arrays(Path(sys.argv[1]), sys.argv[2], *sys.argv[3:]).items():
        print(method, *row, sep="\t")
