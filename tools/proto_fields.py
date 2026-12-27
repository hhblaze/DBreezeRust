"""Cross-check Biser collection bytes and partial results after failures."""
from pathlib import Path
import runpy
import sys


def compare(oracle, executable, *prefix):
    sections = {}
    for kind in ("list", "uint", "blobs", "sets"):
        encoded = 265 if kind == "list" else 530
        sections[kind+"-write"] = encoded
        sections[kind+"-read"] = 2+256+65536+3*(26+encoded)
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="proto-fields", min_tag=-1)


if __name__ == "__main__":
    compare(*sys.argv[1:])
