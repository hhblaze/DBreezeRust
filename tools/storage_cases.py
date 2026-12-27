"""Cross-check 1.149 raw storage views, buffer ownership and commit phases."""
import subprocess
import sys

import reference_samples


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "storage-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=240).splitlines()
    return check_samples(net, rust)


def check_samples(net, rust):
    return reference_samples.check_samples("storage", net, rust)


if __name__ == "__main__":
    compare(*sys.argv[1:])
