"""Cross-check CLR resource read semantics and files in all four directions."""
from itertools import zip_longest
from pathlib import Path
import subprocess
import sys
import uuid

import reference_samples


def same(label, reference, actual):
    for i, (a, b) in enumerate(zip_longest(reference, actual)):
        if a != b:
            sys.exit(f"Review resources {label} {i}, .NET {a!r}, Rust {b!r}")


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "resource-cases"], timeout=120).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=360).splitlines()
    net.extend(subprocess.check_output(["dotnet", str(oracle), "resource-cases", "live"], timeout=180).splitlines())
    rust.extend(subprocess.check_output([*prefix, str(executable), "live"], timeout=600).splitlines())
    return reference_samples.check_samples("resource", net, rust)


def disk(oracle, executable, *prefix):
    folder = Path(".artifacts")/"resource-cases"/str(uuid.uuid4())
    folder.mkdir(parents=True)
    net = subprocess.check_output(["dotnet", oracle, "resource-cases", "clr", (folder/"net").as_posix()], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, executable, "clr", (folder/"rust").as_posix()], timeout=600).splitlines()
    same("disk", net, rust)
    if len(net) != 732:
        sys.exit("Review number of resource observations on disk")
    print("PASS 732 resource observations on disk")
    net = subprocess.check_output(["dotnet", oracle, "resource-cases", "live", (folder/"live-net").as_posix()], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, executable, "live", (folder/"live-rust").as_posix()], timeout=600).splitlines()
    same("live disk", net, rust)
    if len(net) != 20:
        sys.exit("Review disk branch cases")
    print("PASS 20 live resource scans on disk")
    reference = []
    for route in ("NNN", "NRN", "RNR", "RRN", "NNR"):
        path = (folder/route).as_posix()
        phases = [(route[0],"create"),(route[1],"read"),(route[1],"edit"),(route[2],"read")]
        for i, (engine, phase) in enumerate(phases):
            cmd = ["dotnet", oracle, "resource-cases"] if engine == "N" else [*prefix, executable]
            lines = subprocess.check_output([*cmd, phase, path], timeout=360).splitlines()
            if len(lines) != 36:
                sys.exit(f"Review resource table {route}/{phase} in {path}")
            if route == "NNN":
                reference.append(lines)
            else:
                same(f"{path}/{phase}", reference[i], lines)
    print("PASS 32 resource settings, 576 comparisons in A-D including reads before and after edits")


if __name__ == "__main__":
    compare(*sys.argv[1:])
    disk(*sys.argv[1:])
