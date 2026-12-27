"""Windows offline registration tests for tools/audit-144.ps1. Synthetic files only."""
import os
import shutil
from pathlib import Path


ALT = "зал-ƛ-ᾀ"
SCHEMA = "_DBreezeSchema"
JOURNAL = "_DBreezeTranJrnl"
QUEUE = "_DBreezeTextIndexer"
RESOURCES = "_DBreezeResources"
ORIGINAL = "71 91 150000"
CHANGED = "92 91 150000"


def snapshot(root):
    return {p.relative_to(root): (p.stat().st_ino, p.stat().st_mtime_ns, p.read_bytes())
            for p in root.rglob("*") if p.is_file()}


def verify(work, rust, current, run, require, *, links=False):
    root = work / "closed"
    root.mkdir()
    engines = current, rust

    def call(engine, db, op, source=None, expect="ok"):
        observed = run(work, engine, "closed", db, op, source or db)
        if expect is not None:
            require(observed == expect, (engine, db, op, source, expect, observed))
        return observed

    count = 0

    def reject(db, op, source=None):
        nonlocal count
        before = snapshot(db)
        for engine in engines:
            call(engine, db, op, source, "rejected")
            after = snapshot(db)
            require(before == after, (engine, op, db, "changed files",
                    [p for p in before.keys() | after.keys() if before.get(p) != after.get(p)]))
        count += 1

    def capture(db):
        before = snapshot(db)
        refs = []
        for engine in engines:
            refs.append(bytes.fromhex(call(engine, db, "capture", expect=None)))
            require(before == snapshot(db), (engine, "capture changed closed files"))
        require(refs[0] == refs[1] and len(refs[0]) == 33 and refs[0][0] == 1, refs)
        return refs[0]

    def copy(source, target):
        shutil.copytree(source, target)
        return target

    def members(db):
        files = sorted(p for p in db.rglob("*") if p.is_file())
        require(len(files) == 21, files)
        return files

    def roundtrip(source, target, writer, reader):
        before = snapshot(source)
        call(reader, target, "read", expect=ORIGINAL)
        call(reader, target, "edit")
        call(writer, target, "read", expect=CHANGED)
        require(before == snapshot(source), ("copy wrote back", source))

    legacy = root / "legacy"
    call(current, legacy, "seed")
    saved = root / "held"
    if links:
        # A third party's name is outside both compared roots. A source
        # capture may read through it. The destination must be independent.
        original = capture(legacy)
        for path in members(legacy):
            os.link(path, saved)
            reject(legacy, "register")
            require(capture(legacy) == original, path)
            saved.unlink()
        target = copy(legacy, root / "link-copy")
        files = members(target)
        (target / "snapshot").write_bytes(original)
        for path in files:
            os.link(path, saved)
            reject(target, "move", legacy)
            reject(target, "copy", legacy)
            saved.unlink()
            path.rename(saved)
            os.link(legacy / path.relative_to(target), path)
            reject(target, "copy", legacy)
            path.unlink()
            saved.rename(path)
        call(rust, target, "copy", legacy)
        roundtrip(legacy, target, rust, current)
        print(f"PASS {count} offline hard link rejections per engine, 21 shared source captures and independent edit")
        return

    reject(root / "absent", "register")
    reject(root / "absent", "wrong")
    require(not (root / "absent").exists(), "created missing folder")
    reject(legacy, "create")
    reject(legacy, "unregister")
    reject(legacy, "replace")
    for creator, peer in (engines, engines[::-1]):
        db = root / ("new-" + creator.stem)
        call(creator, db, "create")
        require(len(snapshot(db)) == 6, "provisioning must not start resources or queue")
        capture(db)
        reject(db, "create")
        reject(db, "register")
        call(peer, db, "seed")
        call(creator, db, "read", expect=ORIGINAL)
        reject(db, "to-memory")
        reject(db, "to-disk")
        call(creator, db, "unregister")
        call(peer, db, "legacy", expect=ORIGINAL)
        call(peer, db, "register")
        call(creator, db, "read", expect=ORIGINAL)
        for registered, source in enumerate([legacy, db]):
            key = f"{creator.stem}-{registered}"
            before = snapshot(source)
            token = capture(source)
            for op in ("copy", "move", "replace") if registered else ("copy", "move"):
                target = copy(source, root / (op + "-" + key))
                if op != "copy":
                    source.rename(saved)
                    if op == "move":
                        (target / "snapshot").write_bytes(token)
                call(creator, target, op, source)
                if op != "copy":
                    require(not source.exists(), "recreated original folder")
                    saved.rename(source)
                require(snapshot(source) == before, "source changed during registration")
                roundtrip(source, target, creator, peer)
    print("PASS both provisioning orders, independent closed copies and moves, 10 cross-engine edits")

    for file in members(legacy):
        file.rename(saved)
        reject(legacy, "register")
        saved.rename(file)
        if file.suffix == ".rhp":
            saved.write_bytes(file.read_bytes())
            for pointer in [b"1234", ((1 << 63) + 1).to_bytes(8, "big")]:
                file.write_bytes(pointer)
                reject(legacy, "register")
            saved.replace(file)
        if file.suffix == "":
            file.rename(saved)
            file.write_bytes(bytes(63))
            reject(legacy, "register")
            saved.replace(file)
    pending = copy(legacy, root / "pending")
    run(work, rust, "placement", pending, "decide")
    reject(pending, "register")
    reject(pending, "capture")
    for name in (SCHEMA, JOURNAL):
        (legacy / "db" / (name + ".rol")).write_bytes(bytes(131072))
        (legacy / "db" / (name + ".rhp")).write_bytes((1 << 63).to_bytes(8, "big"))
    token = capture(legacy)
    original = snapshot(legacy)
    target = copy(legacy, root / "damaged")
    files = members(target)
    reject(target, "shared", legacy)
    for wrong in [b"", b"\x02" + token[1:], token[:-1], token+b"\0", token[:-1]+bytes([token[-1]^1])]:
        (target / "snapshot").write_bytes(wrong)
        reject(target, "move", legacy)
    (target / "snapshot").write_bytes(token)
    for file in files:
        file.rename(saved)
        old = saved.read_bytes()
        file.write_bytes(old[:-1] + bytes([old[-1]^1]) if old else b"x")
        reject(target, "copy", legacy)
        if file.name == SCHEMA:
            for attempt in range(2):
                reject(target, "move", legacy)
            print("PASS V1-001 twice, both engines rejected an incomplete schema node, unchanged files")
        else:
            reject(target, "move", legacy)
        saved.replace(file)
    for name in (RESOURCES, QUEUE):
        group = [(target / "db" / name).with_suffix(ext) for ext in ["", ".rol", ".rhp"]]
        for i, file in enumerate(group):
            file.rename(saved.with_suffix("." + str(i)))
        reject(target, "copy", legacy)
        reject(target, "move", legacy)
        for i, file in enumerate(group):
            saved.with_suffix("." + str(i)).rename(file)
    require(snapshot(legacy) == original, "offline checks changed original")
    call(rust, target, "move", legacy)
    call(current, target, "read", expect=ORIGINAL)
    print(f"PASS {count} offline rejections per engine with unchanged bytes, IDs and write times")
    backups(work, rust, current, run, require)


def backups(work, rust, current, run, require):
    root = work / "closed-backups"
    root.mkdir()
    run(work, current, "backup-actions", root / "reference")
    control = root / "paths/second/dest"
    control.mkdir(parents=True)
    for name in (SCHEMA, JOURNAL, QUEUE, RESOURCES, "10000001", "10000002"):
        for ext in ("", ".rol", ".rhp"):
            (control / (name + ext)).write_bytes(b"untouched")
    before = snapshot(control)
    run(work, rust, "backup-actions", root / "paths")
    require(before == snapshot(control), "changed backup destination")
    print("PASS 1.149 BackupActionTests, working directory, reentry and 18 unrelated destination files")
    engines = current, rust

    def call(engine, db, op, source=None, expect="ok"):
        observed = run(work, engine, "closed", db, op, source or db)
        require(observed == expect, (engine, db, op, source, expect, observed))

    def size(db):
        return sum(f.stat().st_size for f in (db / "archive").glob("dbreeze_ibp_*"))

    for writer, reader in (engines, engines[::-1]):
        base = root / writer.stem
        db = base / "source"
        call(reader, db, "ibp-seed")
        for op, value in [("register", ORIGINAL), ("edit", CHANGED),
                          ("replace", CHANGED), ("unregister", CHANGED)]:
            previous = db
            if op == "replace":
                db = base / "moved"
                previous.rename(db)
            initial = size(db)
            call(writer, db, "ibp-" + op, previous)
            require(size(db) > initial > 0, ("archive did not grow", writer, op))
            after = snapshot(db)
            restored = []
            for restorer in engines:
                target = base / (op + "-" + restorer.stem)
                target.mkdir()
                run(work, restorer, "restore", target / "db", db / "archive")
                files = {path: meta[2] for path, meta in snapshot(target).items()}
                restored.append(files)
                require(files[Path("db") / SCHEMA] == (db / "db" / SCHEMA).read_bytes(),
                        ("archive missed a registration", writer, op, restorer))
                if op != "unregister":
                    call(reader, target, "flat-legacy", expect="rejected")
                    call(reader, target, "flat-replace", db)
                    call(writer, target, "flat-read", expect=value)
                else:
                    call(reader, target, "flat-legacy", expect=value)
                require(snapshot(db) == after, ("restored DB used live files", op))
            require(restored[0] == restored[1], ("restored bytes or names differ", writer, op))
    print("PASS 16 restores after registration, edits, placement replacement and removal with exact schema bytes")
