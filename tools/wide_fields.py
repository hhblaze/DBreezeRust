"""Reference calls carry their own MethodInfo. Validate the order independently."""
import hashlib
import subprocess
import sys


def compare(oracle, executable, *prefix):
    result = {}
    with subprocess.Popen(["dotnet", str(oracle), "wide-fields"], stdout=subprocess.PIPE) as net, \
            subprocess.Popen([*prefix, str(executable)], stdout=subprocess.PIPE) as rust:
        try:
            def group(label, count, size, nullable, paths):
                signatures = [net.stdout.readline(1024).decode("ascii").strip() for _ in paths]
                if not all(signatures):
                    sys.exit(f"Truncated signature {label}")
                digest = hashlib.sha256()
                for start in range(0, count, 32768):
                    leading = nullable if start == 0 else 0
                    length = min(count - start, 32768) * size + leading
                    a, b = net.stdout.read(length), rust.stdout.read(length)
                    if len(a) != length or len(b) != length:
                        sys.exit(f"Truncated {label} at {start}")
                    if a != b:
                        j = next(i for i, (x, y) in enumerate(zip(a, b)) if x != y)
                        case = (j - leading) // size
                        part = slice(0, leading) if case < 0 else slice(leading+case*size, leading+(case+1)*size)
                        sys.exit(f"{label} case {start+case}, .NET {a[part].hex()}, Rust {b[part].hex()}")
                    digest.update(a)
                for idx, (signature, path) in enumerate(zip(signatures, paths)):
                    if signature in result:
                        sys.exit(f"Duplicate overload {signature}")
                    result[signature] = [path, label, str(count + int(idx == 1)), digest.hexdigest()]
                return signatures

            big = ["data_types::Encode::encode"]*2 + ["utils::FromDbBytes::from_db_bytes"]*2
            little = ["utils::LittleEndian::to_db_le"]*2 + ["utils::LittleEndian::from_db_le"]*2
            byte = "utils::BytesProcessing::"
            for w in (4, 8):
                for endian in ("Big", "Little"):
                    for sign in ("Int", "UInt"):
                        t = sign + str(8*w)
                        label = t + "-" + endian
                        signatures = group(label, w * (32768 + 512), 2*w+17, w+1, big if endian=="Big" else little)
                        if not all(t in s and endian + "Endian" in s for s in signatures) or \
                                any(("Nullable" in s) != (idx % 2 == 1) for idx, s in enumerate(signatures)):
                            sys.exit(f"Unexpected {label} overload {signatures}")
            dates = group("DateTime", 266248, 49, 9, big + [byte+"encode_legacy_date", byte+"decode_legacy_date"])
            if not all("DateTime" in s for s in dates) or not all("zCompatibility" in s for s in dates[-2:]):
                sys.exit(f"Unexpected date overload {dates}")
            group("Dynamic", 33667, 8, 0, [byte+"dynamic_u64"])
            if rust.stdout.read(1) or net.stdout.read(1) or net.wait() or rust.wait():
                sys.exit("Unexpected wide field data or exit code")
        finally:
            for child in (net, rust):
                if child.poll() is None:
                    child.kill()
    count = sum(int(row[2]) for row in result.values())
    if len(result) != 39 or count != 8020924:
        sys.exit(f"Review field coverage {len(result)} {count}")
    print(f"Verified 39 wide field overloads in {count} calls")
    return result


if __name__ == "__main__":
    compare(*sys.argv[1:])
