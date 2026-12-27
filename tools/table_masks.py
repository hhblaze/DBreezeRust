"""Cross-check DbUserTables validation, intersection order and error outcomes."""
from pathlib import Path
import runpy
import sys


def check_names(label, records):
    if label != "name":
        return
    # The first block covers all single UTF-16 code units. After null
    # come five malformed samples, then a valid supplementary character.
    for i, record in enumerate(records):
        if 0xd800 <= i < 0xe000 or 65537 <= i < 65542:
            if record != b"\x01\x00\x05":
                sys.exit(f"Review malformed table name at {i}")
        if i in (0xfffd, 65542) and record != b"\x01\x00\x01":
            sys.exit(f"Review valid table name at {i}")


def compare(oracle, executable, *prefix):
    samples = 14 + sum(6**width for width in range(5))
    lists = 5 + len(range(0, samples, 4))
    sections = {"name": 65536 + samples, "pattern": 65536 + samples,
                "pair": samples**2, "contains": lists * samples, "lists": lists**2}
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="table-patterns",
                           min_tag=0, validate=check_names)


if __name__ == "__main__":
    compare(*sys.argv[1:])
