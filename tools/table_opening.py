"""Donor checks and ordinary opening of named local tables, cards 3.1–3.10."""
from itertools import product
import shutil


def pointer(n):
    return (n ^ (1 << 63)).to_bytes(8, "big")


def record(at, value):
    return b"\1" + at.to_bytes(5, "big") + len(value).to_bytes(4, "big") + value


def fixtures(image):
    # None means absent. b"" means an existing file of length zero.
    undo = record(0, bytes(64))
    for main, log, marker in product((None, b""), (None, b"", undo), (None, b"", pointer(0))):
        yield (main, log, marker), (bytes(64), log or b"", marker or b""), "empty"
    for main in (None, b""):
        for n in (1, 4, 7):
            mark = pointer(0)[:n]
            yield (main, undo, mark), (bytes(64), undo, mark), "empty"
        yield (main, None, pointer(74)), (bytes(64), b"", pointer(0)), "empty"
        yield (main, b"", bytes(8)), (bytes(64), b"", pointer(0)), "empty"
        yield (main, undo, bytes(8)), (bytes(64), undo, pointer(0)), "empty"
        yield (main, bytes(10), pointer(10)), (bytes(64), bytes(10), pointer(10)), "rejected"
        for size in (131071, 131072):
            log = bytes(size)
            expected = log if size < 131072 else b""
            yield (main, log, pointer(0)), (bytes(64), expected, pointer(0)), "empty"
        yield (main, bytes(131072), None), (bytes(64), bytes(131072), b""), "empty"
        # Restore a complete record and root into the newly created file.
        # The earliest image wins if two entries cover the same address.
        for log in (record(0, image), record(64, image[64:]) + record(0, image[:64]),
                    record(0, image) + record(0, bytes(64))):
            yield (main, log + b"tail", pointer(len(log))), (image, log + b"tail", pointer(0)), "restored"
    # A previous opener may already have created a blank root or applied
    # the last record before shutdown. The marker is still active.
    log = record(64, image[64:]) + record(0, image[:64])
    for main in (bytes(64), image[:64]):
        yield (main, log, pointer(len(log))), (image, log, pointer(0)), "restored"


def prepare(root, seed, number, data):
    root.mkdir()
    names = [number + ext for ext in ("", ".rol", ".rhp")]
    for item in seed.iterdir():
        if item.is_file() and item.name not in names:
            shutil.copyfile(item, root / item.name)
    for name, value in zip(names, data):
        if value is not None:
            (root / name).write_bytes(value)


def contents(folder, number):
    return tuple((folder / (number + suffix)).read_bytes() for suffix in ("", ".rol", ".rhp"))


def memory_files(work, rust, dll, run, require):
    """Run each engine in a private process. Both exercise relative paths."""
    result = run(work, dll, "memory-files")
    require(result == "PASS 1.149 TablePlacementTests", result)
    run(work, rust, "memory-files", work / "memory-files")
    print("PASS 1.149 TablePlacementTests and Rust MEMORY isolation with locked numeric files")


def donor_exchange(work, rust, dll, run, require):
    """Check donor preflight without opening the missing table as a reader."""
    total = 0

    def snapshot(directory):
        return {p.name: (p.stat().st_ino, p.read_bytes()) for p in directory.iterdir()
                if p.is_file() and (p.stem.isdecimal() or p.name == "_DBreezeSchema")}

    for i, creator in enumerate((dll, rust)):
        seed = work / f"empty-seed-{i}"
        seed.mkdir()
        target, donor = run(work, creator, "table-opening", seed, "seed-empty").split()
        require(target.isdecimal() and donor.isdecimal() and target != donor, (target, donor))
        require((seed / donor).stat().st_size >= 64, seed)
        absent = work / f"absent-seed-{i}"
        absent.mkdir()
        single = run(work, creator, "table-opening", absent, "seed")
        for j, writer in enumerate((dll, rust)):
            batch = work / f"donors-{i}-{j}"
            batch.mkdir()
            shutil.copytree(absent, batch / "absent")
            shutil.copytree(seed, batch / "valid")
            copies = contents(seed, donor)
            for name, data in (("lost", None), ("zero", b"")):
                prepare(batch / name, seed, donor, (data, *copies[1:]))
            before = {name: snapshot(batch / name) for name in ("absent", "lost", "zero")}
            expected = [f"missing absent {single} 1 71 -", f"missing lost {target} 1 71 -",
                        f"replaced valid {target} 1 - 82", f"missing zero {target} 1 71 -"]
            actual = run(work, writer, "table-opening", batch, "replace").splitlines()
            require(actual == expected, (batch, writer, actual, expected))
            for name, files in before.items():
                require(snapshot(batch / name) == files, ("changed rejected source or target", batch, name))
            require(not any(p.stem == donor for p in (batch / "valid").iterdir()), batch)
            for reader in (rust, dll):
                actual = run(work, reader, "table-opening", batch, "verify").splitlines()
                require(actual == [line.split(" ", 1)[1] for line in expected], (batch, reader, actual))
            total += len(expected)
    print(f"PASS {total} donor outcomes A-D, unmodified rejected files, writes after valid empty "
          "replacement and rollback, both readers")


def linked_logs(work, rust, dll, run, require):
    """Exercise link replacement only on fresh synthetic files."""
    import os
    result = run(work, dll, "restore-paths", work / "linked-paths")
    require("SKIP" not in result, result)
    for i, reader in enumerate((dll, rust)):
        batch = work / f"link-batch-{i}"
        seed = batch / "linked"
        seed.mkdir(parents=True)
        number = run(work, reader, "table-opening", seed, "seed")
        log = seed / (number + ".rol")
        alias = work / f"original-{i}"
        original = b"q" * 131072
        log.write_bytes(original)
        (seed / (number + ".rhp")).write_bytes(pointer(0))
        os.link(log, alias)
        require(run(work, reader, "table-opening", batch, "open") == f"linked {number} 1 71 -", batch)
        require(not log.samefile(alias) and log.stat().st_size == 0 and alias.read_bytes() == original, log)
    print("PASS 1.149 RestorePathTests with hard links, separate recycled logs and untouched aliases")


def verify(work, rust, dll, run, require):
    root = work / "ordinary-open"
    root.mkdir()
    total, exchanged = 0, 0
    for i, creator in enumerate((dll, rust)):
        seed = root / f"seed-{i}"
        seed.mkdir()
        number = run(work, creator, "table-opening", seed, "seed")
        require(number.isdecimal(), number)
        image = (seed / number).read_bytes()
        scenarios = {f"case-{n:03}": case for n, case in enumerate(fixtures(image))}
        for j, engine in enumerate((dll, rust)):
            reader = (rust, dll)[j]
            batch = root / f"cases-{i}-{j}"
            batch.mkdir()
            for name, (start, _, _) in scenarios.items():
                prepare(batch / name, seed, number, start)
            got = run(work, engine, "table-opening", batch, "open").splitlines()
            require(len(got) == len(scenarios), ("open count", batch, got))
            expected = []
            reread = []
            mismatches = []
            for (name, (_, files, state)), line in zip(scenarios.items(), got):
                before = {"empty": "0 - -", "restored": "1 71 -", "rejected": "rejected"}[state]
                if state != "rejected":
                    reread.append(f"{name} {number} {before}")
                # V1-004. Both engines must expose restored rows on this first open.
                found = contents(batch / name, number)
                if line != f"{name} {number} {before}" or found != files:
                    mismatches.append((name, state, line, [len(b) for b in found],
                                       [k for k in range(3) if files[k] != found[k]]))
                total += 1
                if state != "rejected":
                    after = "1 - 82" if state == "empty" else "2 71 82"
                    expected.append(f"{name} {number} {after}")
            require(not mismatches, (batch, engine, len(mismatches), mismatches[:10]))
            # Put accepted cases in fresh directories. Preserve all first-open
            # evidence, including the rejected files, for comparison.
            reopened = root / f"reopen-{i}-{j}"
            reopened.mkdir()
            for name, (_, _, state) in scenarios.items():
                if state != "rejected":
                    shutil.copytree(batch / name, reopened / name)
            for runtime in (engine, reader):
                got = run(work, runtime, "table-opening", reopened, "verify").splitlines()
                require(got == reread, ("reread", reopened, runtime, got[:4], reread[:4]))
            for runtime, phase in ((reader, "append"), (engine, "verify")):
                got = run(work, runtime, "table-opening", reopened, phase).splitlines()
                require(got == expected, (phase, reopened, runtime, got[:4], expected[:4]))
            exchanged += len(expected)
    print(f"PASS {total} ordinary local opens with exact data, rollback, marker and table ID, "
          f"{exchanged} cross-engine writes and reopens")
