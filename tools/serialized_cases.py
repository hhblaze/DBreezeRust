"""Cross-check wrapper construction, UTF-8 bytes, defaults and decoding with the current DLL."""
from collections import Counter
import hashlib
from itertools import zip_longest
import subprocess
import sys
from reference_samples import check_digests


def compare(oracle, executable, *prefix):
    expected = {"json-string": 65549, "xml-string": 65549, "json-load": 300,
                "xml-load": 300, "json-value": 198, "xml-value": 198, "json-direct": 6, "xml-content": 5408}
    counts = Counter()
    digests = {key: hashlib.sha256() for key in expected}
    net = subprocess.check_output(["dotnet", str(oracle), "serialized-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=600).splitlines()
    for i, (left, right) in enumerate(zip_longest(net, rust)):
        if left != right:
            sys.exit(f"Review serialized case {i}, .NET {left!r}, Rust {right!r}")
        key = left.partition(b" ")[0].decode("ascii")
        counts[key] += 1
        digests[key].update(left + b"\n")
    if counts != expected:
        sys.exit(f"Review serialized data coverage {counts}")
    return check_digests("serialized", {
        key: (str(count), digests[key].hexdigest()) for key, count in counts.items()
    })


if __name__ == "__main__":
    compare(*sys.argv[1:])
