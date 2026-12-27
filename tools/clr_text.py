"""Cross-check CLR wrappers before encoding, on disk and after decoding."""
from pathlib import Path
import runpy
import sys


def compare(oracle, executable, *prefix):
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    groups = {}
    for typ in ("DbAscii", "DbUTF8", "DbUnicode"):
        groups[typ+"Bytes"] = 3 * (2+256+65536+2*19**3)
        groups[typ+"Text"] = 3 * (2+65536+12**3)
    groups["Char"] = 1 + 8*65536
    return compare_records(oracle, executable, *prefix, sections=groups, command="clr-text")


if __name__ == "__main__":
    compare(*sys.argv[1:])
