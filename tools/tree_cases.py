"""Compare DataAsTree writes, lazy content, name lookups and recovery after edits."""
import subprocess
import sys

from reference_samples import check_samples


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "tree-cases"], timeout=360).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=480).splitlines()
    return check_samples("tree", net, rust)


if __name__ == "__main__":
    compare(*sys.argv[1:])
