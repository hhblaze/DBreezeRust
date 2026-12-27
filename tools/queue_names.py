"""V2-002 maintenance and retry, including both directions of queue recovery."""
from itertools import product
from pathlib import Path
import subprocess
import sys

OPERATIONS = ("remove", "rename", "clear", "recreate", "reuse",
              "move-reuse", "replace", "restore", "file")
USER = "4:03=0A141E,0A=1516,14=1718191A,63=010203"


def expected(op, queued, step):
    before = step == "before"
    if queued and before:
        return "before 2 refused 8000000101"
    rows = USER
    if op in ("remove", "rename"):
        rows = "-"
    if op in ("clear", "recreate"):
        rows = "0:"
    moved = "8000000100/07" if op in ("rename", "move-reuse") else "-"
    return f"{step} {int(before)} {rows} {moved}"


def legacy(programs, root):
    for writer, cipher in product(programs, ("plain", "encrypted")):
        home = str(root / f"legacy-{writer}-{cipher}")
        other = "rust" if writer == "net" else "net"

        def run(engine, mode, word="seed"):
            args = programs[engine] + ["legacy-" + mode, word, "queue", cipher, home]
            return subprocess.check_output(args, timeout=50, encoding="utf-8").splitlines()

        if run(writer, "seed"):
            raise RuntimeError(f"Unexpected output seeding {home}")
        original = run("rust", "raw")
        if len(original) != 7 or any(not row.startswith(f"{(1 << 63) + n:016X}=")
                                     for n, row in enumerate(original, 1)):
            raise RuntimeError(f"Unexpected legacy queue in {home}: {original}")
        # Preserve mixed, missing, mismatched and short-slot rows byte-for-byte.
        # Acknowledge the already indexed local ID and process unrelated new work.
        for engine, word in ((other, "green"), (writer, "blue"), (other, "violet")):
            result = run(engine, "visit", word)
            remaining = run("rust", "raw")
            if result != [f"legacy 6 {word} {USER} -"] or remaining != original[:6]:
                raise RuntimeError(f"Legacy queue changed in {home} on {engine}: {result} {remaining}")
        print(f"PASS legacy {writer} {cipher}, 3 alternating opens, 6 unchanged queue rows")


def main(assembly, exe, folder, *options):
    programs = {"net": ["dotnet", assembly, "--wabi-queue"], "rust": [exe]}
    root = Path(folder).resolve()
    legacy(programs, root)
    if options == ("--legacy-only",):
        return
    if options:
        raise ValueError(options)
    counts = dict(live=0, exit=0, refused=0, observations=0)
    with (root / "queue-names.log").open("x", encoding="utf-8") as log:
        for writer, cipher, op, timing, mode in product(
                programs, ("plain", "encrypted"), OPERATIONS, ("sync", "queue"), ("live", "exit")):
            queued = timing == "queue"
            if mode == "exit" and not queued:
                continue
            other = "rust" if writer == "net" else "net"
            label = "-".join((writer, cipher, op, timing, mode))
            home = str(root / label)
            before = expected(op, queued, "before")
            after = expected(op, queued, "after")

            def run(engine, action, *lines):
                args = programs[engine] + [action, op, timing, cipher, home]
                result = subprocess.run(args, timeout=50, stdout=subprocess.PIPE,
                                        stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
                actual = result.stdout.splitlines()
                print(label, engine, action, result.returncode, *actual, file=log, flush=True)
                if result.returncode != (86 if action == "exit" else 0) or actual != list(lines):
                    raise RuntimeError(f"{label} {engine}/{action}: expected {lines}, "
                                       f"got {result.returncode} {actual}")
                counts["observations"] += len(actual)

            if mode == "live":
                run(writer, mode, before, after)
            else:
                run(writer, mode, before)
            # In exit mode the first opener does actual recovery. Do not open
            # with the original writer until the other engine has drained it.
            run(other, "retry" if mode == "exit" else "read", after)
            run(writer, "read", after)
            counts["refused"] += int(queued)
            counts[mode] += 1
    print("PASS V2-002 queue protection, retry and reopening", counts)


if __name__ == "__main__":
    main(*sys.argv[1:])
