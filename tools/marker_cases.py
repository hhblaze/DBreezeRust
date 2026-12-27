"""Run one .NET process per initial state and one independent Rust registry per state."""
from collections import defaultdict
import hashlib
import subprocess
import sys


def compare(oracle, executable, *prefix):
    names = """TYPE_SBYTE TYPE_SBYTE_NULL TYPE_BYTE TYPE_BYTE_NULL TYPE_SHORT
               TYPE_SHORT_NULL TYPE_USHORT TYPE_USHORT_NULL TYPE_INT TYPE_INT_NULL
               TYPE_UINT TYPE_UINT_NULL TYPE_LONG TYPE_LONG_NULL TYPE_ULONG
               TYPE_ULONG_NULL TYPE_BOOL TYPE_BOOL_NULL TYPE_CHAR TYPE_CHAR_NULL
               TYPE_DATETIME TYPE_DATETIME_NULL TYPE_DECIMAL TYPE_DECIMAL_NULL TYPE_FLOAT
               TYPE_FLOAT_NULL TYPE_DOUBLE TYPE_DOUBLE_NULL TYPE_GUID TYPE_STRING
               TYPE_BYTE_ARRAY TYPE_DB_ASCII TYPE_DB_UNICODE TYPE_DB_UTF8 TYPE_OBJECT""".split()
    variants = ["normal", "duplicate", "swap", "nullable", "custom", "identities", "handlers", "boxing"]
    modes = names + variants
    rust = iter(subprocess.check_output([*prefix, str(executable), *modes], timeout=180).splitlines())
    blocks = defaultdict(list)
    for mode in modes:
        net = subprocess.check_output(["dotnet", str(oracle), "markers", mode], timeout=30).splitlines()
        expected = {"identities": 13, "handlers": 3*8*(1+11*16), "boxing": 8*9}.get(mode, 4*(35+3)+2)
        if len(net) != expected:
            sys.exit(f"Review marker state {mode}, {len(net)} samples")
        for i, line in enumerate(net):
            actual = next(rust, None)
            if actual != line or not line.startswith(mode.encode()+b" "):
                sys.exit(f"Review marker {mode} #{i}, .NET {line!r}, Rust {actual!r}")
            blocks[mode].append(line)
    if next(rust, None) is not None or len(blocks) != 43:
        sys.exit("Unexpected type marker coverage")
    print(f"Verified {sum(map(len, blocks.values()))} type marker samples in {len(blocks)} states")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


if __name__ == "__main__":
    compare(*sys.argv[1:])
