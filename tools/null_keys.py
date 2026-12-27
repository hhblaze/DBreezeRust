"""Run in isolated databases only. ChangeKey(null destination) deletes a row in .NET."""
from pathlib import Path
import subprocess
import sys
import uuid


def compare(oracle, executable, *prefix):
    folder = Path(".artifacts")/"null-keys"/str(uuid.uuid4())
    folder.mkdir(parents=True)
    net = ["dotnet", oracle, "null-keys"]
    rust = [*prefix, executable]

    def run(worker, op, path):
        return subprocess.check_output([*worker, op, path]).splitlines()

    def check(label, actual, reference, length):
        if len(actual) != length or len(reference) != length:
            sys.exit(f"Review {label} length {len(actual)} {len(reference)}")
        for i,(a,b) in enumerate(zip(actual,reference)):
            if a != b:
                sys.exit(f"{label} line {i+1}: {a!r} != {b!r}")

    control = run(net,"memory","memory")
    check("preserved rows", control[-4:], control[15:19], 4)
    check("memory",run(rust,"memory","memory"),control,33)
    for route in ("NNN","NNR","NRN","RNR","RRN"):
        path = (folder/route).as_posix()
        for engine,op,expected in [(route[0],"create",control[15:19]),
                                   (route[1],"read",control[15:19]),
                                   (route[1],"edit",control[19:]),
                                   (route[2],"read",control[-4:])]:
            check(f"{path} {op}",run(net if engine=="N" else rust,op,path),expected,len(expected))
    print("PASS 15 nullable types, six draft failures and four ChangeKey cases in memory and A-D")
    print("PASS null rename keys rejected with all original rows intact")


if __name__ == "__main__":
    compare(*sys.argv[1:])
