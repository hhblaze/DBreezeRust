"""Cross-check CLR lock transitions and the named stopwatch registry."""
import subprocess
import sys

import reference_samples


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "sync-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=240).splitlines()
    return reference_samples.check_samples("sync", net, rust)


if __name__ == "__main__":
    compare(*sys.argv[1:])
