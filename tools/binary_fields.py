"""Cross-check binary Biser scalar bytes, error classes and cursor movement."""
from pathlib import Path
import runpy
import sys


def compare(oracle, executable, *prefix):
    count = 512 + 320 + 16384
    raw = 2+256+65536+32
    sections = {}

    def add(name, n):
        if n:
            sections[name+"-write"] = n
        sections[name+"-read"] = n + raw

    for name in "Bool Byte SByte Short UShort Int UInt Long ULong Float Double DateTime Decimal Guid Char".split():
        add(name, count)
        add(name+"-nullable", count+1)
    add("String", count+1)
    add("ByteArray", count+1)
    add("CheckNull", 0)
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="binary-fields", min_tag=0)


if __name__ == "__main__":
    compare(*sys.argv[1:])
