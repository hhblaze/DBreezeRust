"""Compare straight UTF-16 code units, encoded bytes, null and exceptions."""
import hashlib
import subprocess
import sys


def compare(oracle, executable, *prefix):
    sections = {"encode": 401028, "decode": 1402824, "format": 209236, "separator": 131624,
                "parse": 16410, "column": 197084, "read": 131096, "replace": 10504}
    return compare_records(oracle, executable, *prefix, sections=sections, command="text-fields")


def compare_records(oracle, executable, *prefix, sections, command, min_tag=-6, validate=None):
    results = {}
    # Hash only the bytes actually compared with the selected reference.
    with subprocess.Popen(["dotnet", str(oracle), command], stdout=subprocess.PIPE) as net, \
            subprocess.Popen([*prefix, str(executable)], stdout=subprocess.PIPE) as rust:
        try:
            def read(stream, label, count):
                parts = stream.readline(1024).decode("ascii").strip().split("\t")
                if len(parts) != 3 or parts[:2] != [label, str(count)]:
                    sys.exit(f"Review block header {parts}, expected {label} {count}")
                size = int(parts[2])
                if size > 1 << 24 or size < 2 * count:
                    sys.exit(f"Invalid block size in {label}")
                data = stream.read(size)
                if len(data) != size:
                    sys.exit(f"Truncated {label} after {len(data)} bytes")
                return data

            def records(data):
                i = 0
                while i < len(data):
                    length = int.from_bytes(data[i:i+2], "little", signed=True)
                    if length < min_tag:
                        sys.exit(f"Invalid record tag {length}")
                    n = 2 + max(0, length)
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
                if validate is not None:
                    validate(label, records(a))
                results[label] = (str(count), hashlib.sha256(a).hexdigest())
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                sys.exit("Unexpected text field data or exit code")
        finally:
            for child in (net, rust):
                if child.poll() is None:
                    child.kill()
    print(f"Verified {sum(sections.values())} {command} records across {len(sections)} blocks")
    return results


if __name__ == "__main__":
    compare(*sys.argv[1:])
