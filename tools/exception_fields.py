"""Cross-check CLR exception constructors, factory overloads and original causes."""
from pathlib import Path
import runpy
import sys


def compare(oracle, executable, *prefix):
    sections = {"db": 1, "table": 1, "db-message": 65542, "table-message": 65542,
                "db-inner": 131084, "table-inner": 131084, "cause": 9849,
                "code": 54, "code-inner": 10273, "code-message": 77983}
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="exception-fields")


if __name__ == "__main__":
    compare(*sys.argv[1:])
