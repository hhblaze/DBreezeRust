"""Compare Scheme operations in memory, on disk and via RemoteInstance."""
from pathlib import Path
import runpy
import sys


def check_names(label, records):
    if label.endswith("-delete"):
        records = list(records)
        # After the 32 seed names, each name has two deletes and six reads.
        for start, expected in ((256, b'!User table "" delete failed!'), (264, b'=')):
            if any(records[i][2:] != expected for i in (start, start + 7)):
                sys.exit(f"Review null or empty delete in {label} at {start}")
        return
    if not label.endswith("-utf16"):
        return
    items = [r[2:].decode("utf8") for r in records]
    for start in (0, 15):
        if items[start:start + 5] != ["!EncoderFallbackException"] * 5:
            sys.exit(f"Review malformed name lookup or rename in {label} at {start}")
        if not items[start + 5].startswith("!"):
            sys.exit(f"Invalid delete succeeded in {label} at {start}")
        for pos, name in enumerate(("guard/\ufffd", "guard/\U00010400", "guard/other")):
            offset = start + 6 + 3 * pos
            if (items[offset:offset + 2] != ["=1", "=" + name]
                    or not items[offset + 2].startswith("=") or items[offset + 2] == "="):
                sys.exit(f"Protected table missing in {label} at {offset}")


def compare(oracle, executable, *prefix):
    sections = {"null": 1}
    for mode in ("memory", "disk", "remote"):
        sections[mode+"-constructor"] = 4 if mode == "disk" else 16
        sections[mode+"-lookup"] = 61 * 3
        sections[mode+"-validation"] = 61 * 3
        sections[mode+"-rename"] = 17 * 10
        sections[mode+"-delete"] = (61 + 17) * 8
        sections[mode+"-utf16"] = 2 * (3 + 3 + 3 * 3)
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="scheme-cases",
                           min_tag=0, validate=check_names)


if __name__ == "__main__":
    compare(*sys.argv[1:])
