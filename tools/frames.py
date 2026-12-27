"""Cross-check Biser constructors, nested writers and bounded collection readers."""
from pathlib import Path
import runpy
import subprocess
import sys


def compare(oracle, executable, *prefix):
    subprocess.run(["dotnet", str(oracle), "frames-guard"], check=True, timeout=60)
    sections = {
        "encoder-ctor": 4096,
        "object-ctor": 4097,
        "add-object": 4096,
        "binary-interface": 4096,
        "js-interface": 4096,
        "encode": 4096,
        "decoder-ctor": 4096 + 258,
        "collection-write": 263 + 256 + 1,
    }
    for kind in ("iter", "list", "set", "map"):
        sections["collection-"+kind] = 2 * 263
    sections["collection-list"] += 256 + 262
    sections["collection-iter"] += 262
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="frames", min_tag=0)


if __name__ == "__main__":
    compare(*sys.argv[1:])
