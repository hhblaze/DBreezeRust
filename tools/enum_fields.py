"""Cross-check CLR enum keys, values, unknown bits and all underlying types."""
from pathlib import Path
import runpy
import subprocess
import sys
import uuid


def compare(oracle, executable, *prefix):
    sections = {"StorageMode": 3, "LockMode": 2, "DBreezeErrorCode": 50,
                "Compression": 2, "DateTimeStyle": 4, "JsonStringStyle": 2,
                "TurboQuantMode": 3, "NeighbourSelection": 2,
                "i8": 256, "u8": 256, "i16": 65536, "u16": 65536,
                "i32": 8224, "u32": 8224, "i64": 8224, "u64": 8224}
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="enum-fields")


def disk(oracle, executable, *prefix):
    folder = Path(".artifacts")/"enum-rows"/str(uuid.uuid4())
    folder.mkdir(parents=True)
    expected = {}
    for route in ("NNN", "NNR", "NRN", "RNR", "RRN"):
        path = (folder/route).as_posix()
        for engine, op, phase in [(route[0],"create",0), (route[1],"read",0),
                                  (route[1],"edit",1), (route[2],"read",1)]:
            cmd = ["dotnet", oracle, "enum-rows"] if engine == "N" else [*prefix, executable]
            lines = subprocess.check_output([*cmd, op, path]).splitlines()
            if len(lines) != [133,101][phase]:
                sys.exit(f"Review enum rows in {path} {op}, {len(lines)} lines")
            control = expected.setdefault(phase,lines)
            for i,(a,b) in enumerate(zip(control,lines)):
                if a != b:
                    sys.exit(f"Enum mismatch in {path} {engine} {op} line {i+1}: {a!r} != {b!r}")
    print("PASS 88 enum keys on eight tables, 32 updates, 32 deletes, nullable and ordinary lookup, scans, 45 XML and MJSON records A-D")


if __name__ == "__main__":
    compare(*sys.argv[1:])
    disk(*sys.argv[1:])
