"""Runtime evidence for the 18 transaction and 28 nested scan overloads."""
import collections
import hashlib
import itertools
from pathlib import Path
from subprocess import check_call, check_output
import sys
import uuid


def check_empty_bounds(rows):
    # The fixture has 17 nonempty keys. 1.149 accepts a zero-length start,
    # including on a missing table and for both nested and ordinary scans.
    if any(b"!" in row for row in rows):
        sys.exit("Unexpected exception in boundary scans")
    cases = [row for row in rows if row.startswith((b"F-", b"B-", b"empty-", b"missing-", b"keys-"))]
    actual = dict(row.split(b" ", 1) for row in cases)
    if len(cases) != 524 or len(actual) != 524:
        sys.exit("Missing or repeated empty boundary result")
    keys = b"abcdefghijklmnopq"
    for suffix in (b"included", b"excluded", b"included-child", b"excluded-child"):
        if actual.get(b"F-" + suffix) != keys or actual.get(b"B-" + suffix) != b"":
            sys.exit(f"Review empty start bound: {suffix}")
    for name in (b"empty", b"missing", b"keys"):
        expected = (keys, keys[1:], b"", keys[:14]) if name == b"keys" else (b"",) * 4
        if tuple(actual.get(name + op) for op in (b"-s", b"-f", b"-b", b"-l")) != expected:
            sys.exit(f"Review empty start for table {name}")
    # Include the variants with leading rows, prefixes and skip counts.
    digest = hashlib.sha256(b"\n".join(cases)).hexdigest()
    if digest != "458be7b603921174414c735f61073f8ceb4e3865170827fdd4423ca6f5966086":
        sys.exit(f"Review empty boundaries on 1.149: {digest}")


def compare(root: Path, oracle: Path, release: Path):
    run = root / ".artifacts" / "visibility" / str(uuid.uuid4())
    run.mkdir(parents=True)
    for test in ("visibility","boundaries","scan_timing"):
        exe=run/(test+".exe" if sys.platform=="win32" else test)
        check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={release/'libdbreeze.rlib'}",
                    "-L", f"dependency={release/'deps'}", "-o", str(exe), str(root/f"tools/{test}.rs")],cwd=root)
    observed = {}
    for case, count in (("visibility",6240),("visibility-flags",780),("merge-width",44),("boundaries",7692),("scan-timing",320)):
        program = "visibility" if case in ("merge-width", "visibility-flags") else case.replace("-", "_")
        exe=run/(program+".exe" if sys.platform=="win32" else program)
        for mode in ("memory","disk","mixed","remote"):
            a,b = (("memory","memory") if mode=="memory" else
                   (str(run/f"{case}-net"),str(run/f"{case}-rust")))
            if mode in ("mixed","remote"):
                a,b=(f"{mode}={run}/{case}-{mode}-{impl}" for impl in ("net","rust"))
            net = check_output(["dotnet", str(oracle),case,a],cwd=root).splitlines()
            rust = check_output([str(exe),b]+{"merge-width":["width"],"visibility-flags":["flags"]}.get(case,[]),cwd=root).splitlines()
            if len(net)!=count or len(rust)!=count:
                sys.exit(f"Review {case} {mode} row counts {len(net)}, {len(rust)}")
            for i,(ref,row) in enumerate(zip(net,rust)):
                if ref!=row:
                    sys.exit(f"{case} {mode} mismatch at {i+1}: {ref!r} vs {row!r}")
            if case == "boundaries":
                check_empty_bounds(net)
            if case in observed and observed[case]!=net:
                sys.exit(f"{case} differs across storage modes")
            observed[case]=net
    groups=collections.defaultdict(dict)
    for row in observed["visibility"]:
        phase, role, bits, scoped, layer, method, values = row.decode("ascii").split(" ",6)
        group=("0" if scoped=="0" else "1") if layer=="child" else "*"
        key=(layer,method,group)
        sample=(phase,role,bits,scoped)
        if not values or sample in groups[key]:
            sys.exit(f"Empty or duplicate scan {row!r}")
        groups[key][sample]=row
    result={}
    for key,cases in groups.items():
        scopes = {"*":"01","0":"0","1":"12"}[key[-1]]
        phases = ("base","pending","rolled","pending2","committed")
        expected=list(itertools.product(phases,("owner","reader"),"01234567",scopes))
        if set(cases)!=set(expected):
            sys.exit(f"Missing scan combinations {key}")
        stream=b"".join(cases[s]+b"\n" for s in expected)
        result[key]=[str(len(cases)),hashlib.sha256(stream).hexdigest()]
    if len(result)!=46:
        sys.exit(f"Unexpected scan signatures {list(result)}")
    print("Verified 46 scan overloads, 6240 visibility, 44 merge, 7692 boundary and 320 timing outcomes each in memory, on disk, mixed and remote")
    flags = observed["visibility-flags"]
    if len(set(flags))!=len(flags) or sum(b" initial " in row for row in flags)!=12:
        sys.exit("Review visibility state transitions")
    print("Verified 780 flag combinations and defaults per storage mode")
    return result,[str(len(flags)),hashlib.sha256(b"".join(row+b"\n" for row in flags)).hexdigest()]
