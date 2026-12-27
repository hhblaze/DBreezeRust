"""Cross-check CLR JSON values, errors and the next boolean after each call."""
from pathlib import Path
import runpy
import subprocess
import sys


def calendar(oracle, executable, *prefix):
    # Machine-local dates and endpoint offsets must not enter the stable
    # hashes. Pass only the reference calendar and the raw inputs to Rust.
    check = subprocess.run(["dotnet", str(oracle), "json-reads-check"], check=True,
                           timeout=60, stdout=subprocess.PIPE)
    lines = check.stdout.decode("ascii").splitlines()
    while lines and lines[0].startswith("PASS "):
        print(lines.pop(0))
    header = lines.pop(0).split()
    if len(header) != 4 or header[0] != "calendar" or len(lines) != 2378:
        sys.exit(f"Review JSON calendar header {header} and record count {len(lines)}")
    cases = [line.split("\t", 1) for line in lines]
    actual = subprocess.run([*prefix, str(executable), *header], check=True, timeout=60,
                            input="".join(text+"\n" for text, _ in cases).encode("ascii"),
                            stdout=subprocess.PIPE).stdout.decode("ascii").splitlines()
    if len(actual) != len(cases):
        sys.exit("Truncated JSON calendar results")
    for i, ((text, expected), value) in enumerate(zip(cases,actual)):
        if expected != value:
            sys.exit(f"JSON calendar {i} {text!r}, .NET {expected}, Rust {value}")
    print(f"Verified {len(cases)} local JSON calendar reads")


def compare(oracle, executable, *prefix):
    calendar(oracle, executable, *prefix)
    sections = {}
    count = 24 + 320 + 4096
    raw = 52
    more = {"DateTime": 27, "TimeSpan": 38, "Guid": 11, "Decimal": 40, "Single": 40, "Double": 40}
    for kind in "Boolean Byte Char DateTime Decimal Double Guid Int16 Int32 Int64 SByte Single UInt16 UInt32 UInt64 TimeSpan String ByteArray".split():
        for nullable in ([""] if kind in {"TimeSpan", "String", "ByteArray"} else ["", "-nullable"]):
            sections[kind+nullable] = count + raw + more.get(kind, 0)
    for name in ("constructor", "check-null", "skip-value"):
        sections[name] = count + raw
    sections["list"] = sections["dictionary"] = count
    sections["dictionary-keys"] = 161240
    sections["duration"] = 10514
    sections["dates"] = sections["dates-nullable"] = 3406
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="json-reads", min_tag=0)


if __name__ == "__main__":
    compare(*sys.argv[1:])
