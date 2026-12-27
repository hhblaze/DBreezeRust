"""Cross-check object[] conversion, component errors and null wrapper keys."""
from pathlib import Path
import runpy
import sys
import subprocess
import uuid


def compare(oracle, executable, *prefix):
    n = 56
    pairs = 2*n*n
    # Result and callback trace for each extra call, including failures.
    custom = 2*(14+14**3+33+6*5)
    index = pairs+n+1024+custom+2*14
    sections = {"parts": pairs+n+2+custom, "receiver": pairs+n*2+custom,
                "byte": index, "int": index+8}
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    return compare_records(oracle, executable, *prefix, sections=sections, command="boxed-fields", min_tag=-8)


def disk(oracle, executable, *prefix):
    folder = Path(".artifacts")/"boxed-rows"/str(uuid.uuid4())
    folder.mkdir(parents=True)
    fixed = ["018000002A","028000002A","03","040780088000002A"]
    keys = [fixed+["05788000002A","076F6C64","08A502800000018000002A","09","0A7FFFFFFFFFFFFFFDA502"],
            fixed+["06798000002A","07","08800000018000002A","09","0A8000000000000003A502"]]
    for route in ("NNN", "NNR", "NRN", "RNR", "RRN"):
        path = (folder/route).as_posix()
        for engine, op, phase in [(route[0],"create",0), (route[1],"read",0),
                                  (route[1],"edit",1), (route[2],"read",1)]:
            cmd = ["dotnet", oracle, "boxed-rows"] if engine == "N" else [*prefix, executable]
            lines = subprocess.check_output([*cmd, op, path]).splitlines()
            entity = ["create","edit"][phase]
            if lines != [f"{key} {entity}".encode("ascii") for key in keys[phase]]:
                sys.exit(f"Review wrapper index in {path} {op}, {lines}")
    print("PASS null and empty wrapper keys, secondary index removal and custom serializers and lookup through all nine keys A-D")


if __name__ == "__main__":
    compare(*sys.argv[1:])
    disk(*sys.argv[1:])
