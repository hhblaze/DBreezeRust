"""Isolated Windows diagnostic for WABI inserts across RemoveAllKeys.

Require identical outcomes and reopened data for all writers and readers.
"""
from pathlib import Path
import subprocess
import sys


def expected(case):
    seed, recreate, again, rollback, committed = (bool(case & bit) for bit in (1, 2, 4, 8, 16))
    # A prior commit releases the handler. Bit 8 selects a new transaction
    # instead of an explicit rollback in this control group.
    rollback = rollback and not committed
    deferred = bool(case & 32)
    clear = "ok" if committed else "InvalidOperationException"
    result = "rollback ok" if rollback else "commit ok"
    red = int(not committed and seed)
    green = int(not committed and not rollback)
    blue = int(again and not rollback)
    count = red + green + blue
    root = 64 if count else 0
    rows = 8 if count else 0
    if deferred:
        result += f" queued={int(not rollback)}"
    return (f"{case} {clear} {result}", f"{case} {rows} {count} {count} {red} {green} {blue} {root}")


def run(command, path, expected_rows):
    actual = subprocess.check_output([*command, path], timeout=120, encoding="utf-8").splitlines()
    if len(actual) != len(expected_rows):
        raise SystemExit(f"Unexpected result count for {command} in {path}: {len(actual)}")
    for row, expected_row in zip(actual, expected_rows):
        if row != expected_row:
            raise SystemExit(f"Review WABI clear in {path}: expected {expected_row!r}, got {row!r}")
    return actual


def compare(oracle, executable, folder):
    net = ["dotnet", oracle, "text-draft-clear"]
    rust = [executable, "draft-clear"]
    folder = Path(folder)
    results, data = zip(*(expected(i) for i in range(48)))
    for writer, cmd in (("dotnet", net + ["write"]), ("net8", rust + ["net8"]),
                        ("buffered", rust + ["write"])):
        path = folder / writer
        path.mkdir()
        run(cmd, path, results)
        run(net + ["read"], path, data)
        run(rust + ["read"], path, data)
        print(f"PASS WABI clear {writer}: 32 clear refusals, 16 commits after refusal, 16 rollbacks, 16 controls")
    print("PASS all writers and both readers matched on 144 filesets.")
    for label, writer, worker in (("NRN", net, rust), ("RNR", rust, net)):
        path = folder / label
        path.mkdir()
        for case in range(32, 36):
            stopped = subprocess.run([*writer, f"exit-{case}", path], timeout=60,
                                     stdout=subprocess.PIPE, encoding="utf-8")
            if stopped.returncode != 86 or stopped.stdout.splitlines() != [f"{case} InvalidOperationException commit ok queued=1"]:
                raise SystemExit(f"Unexpected pre-worker exit {label} {case}: {stopped}")
            data = [expected(case)[1]]
            run([*worker, f"resume-{case}"], path, data)
            run([*writer, f"resume-{case}"], path, data)
            run([*worker, f"extend-{case}"], path, [f"{case} extended"])
            updated = [f"{case} 8 1 1 0 0 1 64"]
            run([*writer, f"resume-{case}"], path, updated)
            run([*worker, f"resume-{case}"], path, updated)
        print(f"PASS WABI {label}: 4 restarts, 4 protected documents, 4 clears and inserts and both readers")


if __name__ == "__main__":
    compare(*sys.argv[1:])
