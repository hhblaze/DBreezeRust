"""Cross-check synchronous and deferred WABI edits across transaction boundaries."""
from collections import Counter
from hashlib import sha256
from pathlib import Path
import subprocess
import sys
from uuid import uuid4


CURRENT = Path(__file__).resolve().parents[1] / ".artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"


def check_reference(oracle, history):
    # ReferenceIdentity verifies the embedded SHA-256 before printing this line.
    identity = subprocess.check_output(["dotnet", str(oracle), "reference"], timeout=30)
    version, _, build = identity.split()
    expected = b"1.143.2026.1203" if history else b"1.149.2026.1227"
    if (version, build) != (expected, b"release"):
        raise ValueError(("WABI reference", identity))
    if history:
        check_reference(CURRENT, False)


def validate_hits(name, line):
    """Model the final set of documents for each exact word, independent of posting order."""
    _, seeded, *steps = map(int, name[1:])
    words = {1: {"alpha", "red"}, 3: {"green"}} if seeded else {}

    def edit(op):
        if op == 0:
            words[1] = {"blue"}
        elif op == 1:
            words.setdefault(1, set()).add("blue")
        elif op == 2:
            words.get(1, set()).discard("red")
        elif op == 3:
            words.pop(1, None)
        elif op == 4:
            words[2] = {"green"}
        elif op == 6:
            words[2] = {"blue"}
        elif op == 7:
            words.setdefault(1, set()).add("alpha")
        elif op == 8:
            words[1] = {"red", "alpha"}
        elif op == 9:
            words[3] = {"red"}
        elif op != 5:
            raise ValueError(("WABI unknown operation", name))

    if name.startswith("w"):
        undo, first, second = steps
        if not undo:
            edit(first)
        edit(second)
    else:
        _, _, op, next_id = steps
        edit(0 if op == 4 else op)
        if next_id == 3:
            edit(8)
        elif next_id != 4:
            words[1 if next_id == 5 else next_id] = {"green"}

    hits = line.decode("ascii").split()[-1]
    expected = [[f"{doc:02X}" for doc in sorted(words) if word in words[doc]]
                for word in ("alpha", "red", "blue", "green")]
    actual = [sorted(group.split(",")) if group else [] for group in hits[1:-1].split("/")]
    if not hits.startswith("[") or not hits.endswith("]") or actual != expected:
        raise ValueError(("WABI exact hits", name, expected, hits))


def exercise(oracle, executable, prefix, disk, mode, names, phases, history):
    net = ["dotnet", str(oracle), "text-" + mode]
    current = ["dotnet", str(CURRENT), "text-" + mode] if history else net
    rust = [*prefix, str(executable), mode]

    def run(command, action, *path):
        lines = subprocess.check_output([*command, action, *path], timeout=300).splitlines()
        expected = {(name, phase) for name in names
                    for phase in (("fresh",) if action == "read" else phases)}
        records = {}
        for line in lines:
            fields = line.decode("ascii").split()
            name, phase = fields[:2]
            if phase in ("queued0", "queued1", "queued2"):
                phase = "queued"
            key = name, phase
            if key not in expected or key in records or len(fields) != 17 or b"Exception" in line:
                raise ValueError(("WABI cycle row", key, line[:120]))
            records[key] = line
        if records.keys() != expected:
            raise ValueError(("WABI cycle coverage", action, len(records)))
        return records

    def check(label, expected, actual):
        if expected != actual:
            for key, line in expected.items():
                other = actual.get(key, b"")
                if other != line:
                    raise ValueError(("WABI cycle difference", label, key,
                                      [(i, a[:80], b[:80]) for i, (a, b) in
                                       enumerate(zip(line.split(), other.split())) if a != b][:3]))
            raise ValueError(("extra WABI cycle results", label))

    reference = run(net, "write")
    native = run(rust, "write")
    if history:
        check("memory replay 1.143", reference, run(rust, "replay"))
    check("memory 1.149", run(current, "write") if history else reference, native)
    for name in names:
        validate_hits(name, native[name, "fresh"])
    print(f"PASS WABI {mode} {len(reference)} states across {len(names)} tables in MEMORY")
    if disk:
        folder = Path(".artifacts") / ("text-" + mode) / uuid4().hex
        writers = [("current", current, "write", native), ("native", rust, "write", native)]
        if history:
            writers.extend([("net", net, "write", reference), ("replay", rust, "replay", reference)])
        for writer, command, action, expected in writers:
            db = (folder / writer).as_posix()
            check(writer, expected, run(command, action, db))
            fresh = {k: v for k, v in expected.items() if k[1] == "fresh"}
            reader_net = current if writer in ("current", "native") else net
            for reader, program in (("net", reader_net), ("rust", rust)):
                check((writer, reader), fresh, run(program, "read", db))
            print(f"PASS WABI {mode} {writer} {len(expected)} states in DISK, {len(fresh)} tables both readers")
    differences = Counter(phase for (name, phase), value in reference.items()
                          if native[name, phase] != value)
    return reference, native, differences


def mixed(oracle, executable, *prefix, disk=True, history=False):
    # 0..3 perform two edits in one commit, 4 commits the first edit and
    # 5 rolls it back. Next=4 leaves the second commit empty. Next=5
    # rolls back a previously unknown ID and then edits the first ID.
    names = [f"m{cipher}{seed}{first}{second}{op}{next_id}"
             for cipher in range(2) for seed in range(2)
             for first in range(2) for second in range(2)
             for op in range(6) for next_id in range(1, 6)
             if not (next_id == 4 and (op < 4 or second) or next_id == 5 and op != 5)]
    phases = ("draft", "queued", "fresh")
    reference, native, differences = exercise(oracle, executable, prefix, disk, "mixed", names, phases, history)
    if history and differences != {"draft": 68, "queued": 160, "fresh": 170}:
        raise ValueError(("WABI ordinary queue", differences))
    for enc in "01":
        for case, before, after in (("00101", b"[///01]", b"[///]"),
                                    ("01001", b"[///01]", b"[///]"),
                                    ("11054", b"[01/01//03]", b"[///03]")):
            name = "m" + enc + case
            checks = [(native, b"queued1" if case == "00101" else b"queued0", before)]
            if history:
                checks.append((reference, b"queued1", after))
            for data, queued, hits in checks:
                ready = data[name, "queued"].split()
                staged = b"[///]" if data is native and case == "00101" else before
                if ready[1] != queued or ready[-1] != staged or data[name, "fresh"].split()[-1] != hits:
                    raise ValueError(("WABI missing marker", name))
        combined = "m" + enc + "01141"
        if (reference[combined, "queued"].split()[1] != b"queued2" or
                reference[combined, "fresh"].split()[-1] != b"[///01]"):
            raise ValueError(("WABI merged jobs", combined))
        if history:
            empty = reference["m" + enc + "01054", "fresh"].split()
            if empty[8] != b"0011101" or empty[13] != b"[]":
                raise ValueError(("WABI detached queue", empty[:9]))
        else:
            empty = native["m" + enc + "01054", "fresh"].split()
            if empty[8] != b"0000000" or empty[13] != b"[]":
                raise ValueError(("WABI residual state after rollback", empty[:9]))
    if history:
        print("KNOWN FAILURE .NET 1.143 can erase words after mixed edits or Rollback followed by an empty Commit")
    return {"mixed-" + op: [reference[name, phase] for name in names if int(name[5]) == index
                            for phase in phases]
            for index, op in enumerate(("insert", "append", "remove", "clear", "commit", "rollback"))}


def boundary(oracle, executable, *prefix, disk=True, history=False):
    """Compare duplicate IDs within one batch and on opposite sides of its limit."""
    check_reference(oracle, history)
    programs = {"current": ["dotnet", str(CURRENT if history else oracle), "text-boundary"],
                "native": [*prefix, str(executable), "boundary"]}
    if history:
        programs["net"] = ["dotnet", str(oracle), "text-boundary"]
        programs["replay"] = [*prefix, str(executable), "boundary"]
    folder = Path(".artifacts") / "text-boundary" / uuid4().hex

    def run(engine, action, encrypted, *path):
        mode = "replay-" + action if engine == "replay" else action
        result = subprocess.run([*programs[engine], mode, encrypted, *path],
                                stdout=subprocess.PIPE, timeout=90)
        if result.returncode != (86 if action == "exit" else 0):
            raise ValueError(("WABI queue process", engine, mode, result.returncode))
        lines = result.stdout.splitlines()
        phases = []
        if action != "read":
            phases.append(b"queued12")
        if action != "exit":
            phases.append(b"fresh")
        expected = [(name, phase) for phase in phases for name in (b"left", b"middle", b"right")]
        if ([tuple(row.split()[:2]) for row in lines] != expected or
                any(len(row.split()) != 17 or b"Exception" in row for row in lines)):
            raise ValueError(("WABI queue state", engine, mode, lines[:1]))
        return lines

    records = []
    for cipher in "01":
        current = run("current", "write", cipher)
        native = run("native", "write", cipher)
        if current != native:
            raise ValueError(("WABI queue 1.149", cipher))
        net = run("net", "write", cipher) if history else current
        checks = [(native, b"[///01]")]
        if history:
            if run("replay", "write", cipher) != net:
                raise ValueError(("WABI queue replay", cipher))
            if net[:3] != native[:3]:
                raise ValueError(("WABI queued bytes", cipher))
            checks.append((net, b"[///]"))
        for rows, middle in checks:
            if [r.split()[-1] for r in rows[3:]] != [b"[///01]", middle, b"[///01]"]:
                raise ValueError(("WABI boundary hits", cipher))
        records.extend(net)
        if not disk:
            continue
        for writer in programs:
            for worker in programs:
                db = (folder / (cipher + "-" + writer + "-" + worker)).as_posix()
                before = native if writer in ("current", "native") else net
                # Both writers persist every job. Only the worker decides
                # how to handle a marker consumed by the previous batch.
                after = native if worker in ("current", "native") else net
                if run(writer, "exit", cipher, db) != before[:3]:
                    raise ValueError(("WABI pending at exit", writer, worker, cipher))
                for reader in (worker, "native" if worker in ("net", "current") else "current"):
                    if run(reader, "read", cipher, db) != after[3:]:
                        raise ValueError(("WABI queue reopen", writer, worker, reader, cipher))
        print(f"PASS WABI queue boundary {len(programs)**2} writer/worker routes with process exit, encryption={cipher}")
    if history:
        print("KNOWN FAILURE .NET 1.143 loses words for deferred writes 10 and 11, retains 9/10 and 11/12")
    return {"mixed-boundary": records}


def compare(oracle, executable, *prefix, disk=True, history=False):
    check_reference(oracle, history)
    names = [f"w{cipher}{seed}{undo}{first}{second}"
             for cipher in range(2) for seed in range(2) for undo in range(2)
             for first in range(4) for second in range(10)]
    phases = ("before", "draft", "done", "fresh")
    reference, native, differences = exercise(oracle, executable, prefix, disk, "cycles", names, phases, history)
    if history:
        if differences != {"draft": 78, "done": 226, "fresh": 226}:
            raise ValueError(("WABI ordinary writer", differences))
        # A query on the union of the four words can hide incorrect references.
        # Require the exact hits for alpha, red, blue and green separately.
        for enc in "01":
            for case, clr, ordinary in (("1008", b"[//01/03]", b"[01/01//03]"),
                                        ("1038", b"[///03]", b"[01/01//03]"),
                                        ("0104", b"[///]", b"[///02]"),
                                        ("0006", b"[//02/]", b"[//02,01/]")):
                key = ("w" + enc + case, "fresh")
                if reference[key].split()[-1] != clr or native[key].split()[-1] != ordinary:
                    raise ValueError(("WABI exact search", key))
            detached = reference["w" + enc + "0104", "fresh"].split()
            if detached[4:9] != [b"0", b"0", b"0", b"5", b"0001101"] or detached[-2] == b"[]":
                raise ValueError(("WABI detached index", detached[:9]))
        print("KNOWN FAILURE .NET 1.143 reused handler can retain deleted terms or publish an index without IDs")
    cycles = {"cycle-" + op: [reference[name, phase] for name in names if int(name[4]) == index
                              for phase in phases]
              for index, op in enumerate(("insert", "append", "remove", "clear"))}
    cycles.update(mixed(oracle, executable, *prefix, disk=disk, history=history))
    cycles.update(boundary(oracle, executable, *prefix, disk=disk, history=history))
    return cycles


if __name__ == "__main__":
    args = sys.argv[1:]
    history = args[:1] == ["--history"]
    if history:
        args.pop(0)
    if args[:1] == ["--boundary"]:
        results = boundary(*args[1:], history=history)
    else:
        results = compare(*args, history=history)
    observations = {group: (str(len(records)), sha256(b"\n".join(records)).hexdigest())
                    for group, records in results.items()}
    for group, values in observations.items():
        print(group, *values)
    if not history and args[:1] != ["--boundary"]:
        from api_evidence import check
        check("edit", observations, cycles_only=True)
