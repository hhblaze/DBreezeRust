"""Compare raw UTF-16 Biser JSON output by public writer overload."""
from pathlib import Path
import runpy
import subprocess
import sys


def compare(oracle, executable, *prefix):
    subprocess.run(["dotnet", str(oracle), "json-writes-check"], check=True, timeout=60)
    sections = {}
    for kind in "Boolean Byte Char DateTime Decimal Double Guid Int16 Int32 Int64 SByte Single UInt16 UInt32 UInt64 TimeSpan String ByteArray".split():
        for nullable in ([""] if kind in {"TimeSpan", "String", "ByteArray"} else ["", "-nullable"]):
            for variant in ["-property", "-item"]:
                sections[kind+nullable+variant] = 24 + 320 + 4096
    for kind in ("Object", "Actions", "Members", "List", "Dictionary"):
        for variant in ["-property", "-item"]:
            sections[kind+variant] = 24 + 320 + 4096
    for name in "settings-ctor date-format json-style writer-ctor writer-object json-interface get-json get-style".split():
        sections[name] = 24 + 320 + 4096
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="json-writes", min_tag=0)


if __name__ == "__main__":
    compare(*sys.argv[1:])
