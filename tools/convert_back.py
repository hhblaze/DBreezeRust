"""Cross-check CLR markers and values returned by ConvertBack."""
from pathlib import Path
import runpy
import sys
import subprocess
import uuid


def compare(oracle, executable, *prefix):
    pairs = "sbyte byte short ushort int uint long ulong bool char datetime decimal float double"
    markers = [key+suffix for key in pairs.split() for suffix in ("", "_null")]
    markers += "guid string byte_array db_ascii db_unicode db_utf8 object".split()
    sections = {"TYPE_"+key.upper(): 10245 for key in markers}
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="convert-back")


def disk(oracle, executable, *prefix):
    folder = Path(".artifacts")/"convert-rows"/str(uuid.uuid4())
    folder.mkdir(parents=True)
    expected = {}
    for route in ("NNN", "NNR", "NRN", "RNR", "RRN"):
        path = (folder/route).as_posix()
        for engine, op, phase in [(route[0],"create",0), (route[1],"read",0),
                                  (route[1],"edit",1), (route[2],"read",1)]:
            cmd = ["dotnet", oracle, "convert-rows"] if engine == "N" else [*prefix, executable]
            lines = subprocess.check_output([*cmd, op, path]).splitlines()
            if len(lines) != 2388 or lines[:1194] != lines[1194:] or lines[-4:] != [
                b"single 1 0000803F 05000000", b"double 1 FFFFFFFFFFFFEF7F 06000000",
                b"ascii 1 3F003F00 07000000", b"absent 0 -1 -1"]:
                sys.exit(f"Review CLR rows in {path} {op}, {len(lines)} lines, {lines[-4:]}")
            control = expected.setdefault(phase,lines)
            for i, (a,b) in enumerate(zip(control,lines)):
                if a != b:
                    sys.exit(f"CLR mismatch in {path} {engine} {op} line {i+1}: {a!r} != {b!r}")
    print("PASS 2388 CLR row results before and after updates A-D, regular and nested, lazy and eager")


if __name__ == "__main__":
    compare(*sys.argv[1:])
    disk(*sys.argv[1:])
