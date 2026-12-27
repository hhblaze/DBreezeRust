"""Cross-check decimal encoding thresholds, valid values and raw fields."""
from pathlib import Path
import runpy
import sys
import subprocess
import uuid


def compare(oracle, executable, *prefix):
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    values = (43*65+96*3)*58 + 32768
    raw = 1+33+256 + 6*65536
    groups = {"thresholds": 29, "decimal-write": 1+2*values,
              "decimal-read": raw, "decimal-null": raw}
    return compare_records(oracle, executable, *prefix, sections=groups, command="decimal-fields")


def disk(oracle, executable, *prefix):
    folder = Path(".artifacts")/"decimal-keys"/str(uuid.uuid4())
    folder.mkdir(parents=True)
    expected = {}
    for route in ("NNN", "NNR", "NRN", "RNR", "RRN"):
        path = (folder/route).as_posix()
        for engine, op, phase in [(route[0],"create",0), (route[1],"read",0),
                                  (route[1],"edit",1), (route[2],"read",1)]:
            cmd = ["dotnet", oracle, "decimal-keys"] if engine == "N" else [*prefix, executable]
            lines = subprocess.check_output([*cmd, op, path]).splitlines()
            if len(lines) != [1569,1221][phase] or lines[:3] != [
                    b"prior 9999999999999960065 raw=71 typed=missing", b"forward 2,1", b"inclusive 0"]:
                sys.exit(f"Review decimal observations in {path} {op}, {len(lines)} lines, {lines[:3]}")
            control = expected.setdefault(phase,lines)
            for i, (a,b) in enumerate(zip(control,lines)):
                if a != b:
                    sys.exit(f"Decimal mismatch in {path} {engine} {op} line {i+1}: {a!r} != {b!r}")
    print("PASS 522 decimal keys, raw and typed scans, point lookups, 174 changes and 174 deletions A-D")
    print("KNOWN .NET order inversion across scales and noncanonical 0.40.0 key readable by raw bytes")


if __name__ == "__main__":
    compare(*sys.argv[1:])
    disk(*sys.argv[1:])
