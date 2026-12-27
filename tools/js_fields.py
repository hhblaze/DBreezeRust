"""Cross-check Biser JSAdd and JSGet fields, nulls and cursor movement."""
from pathlib import Path
import runpy
import sys


def compare(oracle, executable, *prefix):
    count = 13 + 320 + 8192
    sections = {}
    write = {"Object": 1, "ByteArray": 2, "String": 10, "DateTime": 24}
    for name in "Int32 UInt32 Int64 UInt64 Boolean Single Double Decimal Object ByteArray String DateTime".split():
        sections[name+"-write"] = count + write.get(name, 0)
    read = {"Double": 7, "ByteArray": 8, "Date": 31, "String": 9}
    for name in "Long Bool Double ByteArray Date String".split():
        sections[name+"-read"] = count + 258 + read.get(name, 0)
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="js-fields", min_tag=0)


if __name__ == "__main__":
    compare(*sys.argv[1:])
