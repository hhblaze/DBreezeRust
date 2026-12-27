"""Reproduce the Windows DBreeze 1.149 comparison on isolated synthetic files."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess


ROOT = Path(__file__).resolve().parents[1]
ARTIFACTS = ROOT / ".artifacts"
CURRENT = ARTIFACTS / "oracle-1.149/bin/Oracle/release/Oracle.dll"
HISTORY = [
    ARTIFACTS / "oracle/bin/Oracle/release/Oracle.dll",
    ARTIFACTS / "oracle-1.138/bin/Oracle/release/Oracle.dll",
]


def require(condition, detail):
    if not condition:
        raise RuntimeError(detail)


def validate_recheck(report, ids, boundaries, version="1.145"):
    """Keep the original scope. Only the current run may contain pending checks."""
    heading = f"| Карточки | Статус | Проверка на {version} |"
    require(report.count(heading) == 1, f"Missing or duplicate {version} results table")
    table = report.split(heading)[1].split("\n## ", 1)[0].strip().splitlines()
    require(table and table[0] == "| --- | --- | --- |", f"Invalid {version} table header")
    seen = set()
    scenarios = 0
    for line in table[1:]:
        parts = [part.strip() for part in line.split("|")]
        require(len(parts) == 5 and not parts[0] and not parts[-1], (f"Invalid {version} row", line))
        numbers, status, evidence = parts[1:4]
        require(numbers and re.search(r"\[[^]]+\]\([^)]+\)", evidence),
                (f"Missing {version} numbers or evidence link", line))
        for number in numbers.split():
            require(number in ids and number not in seen, (f"Unknown or duplicate {version} card", number))
            expected = {"Граница"} if number in boundaries else {"Сценарий"}
            if version == "1.147" and number not in boundaries:
                expected.add("Ожидает")
            require(status in expected, (f"Unexpected {version} status", number, status, expected))
            scenarios += status == "Сценарий"
            seen.add(number)
    require(seen == set(ids), (f"Missing {version} cards", sorted(set(ids) - seen)))
    return scenarios, len(boundaries)


def card_summary(okf=ROOT / "_docs/okf", emit=print):
    """Validate the saved ledger without rebuilding either runtime."""
    def card_ids(name):
        markdown = (okf / name).read_text(encoding="utf-8")
        return re.findall(r"^\| \[([\d.]+) ", markdown, re.M)

    ids = card_ids("net8-audit-rust-matrix.md")
    require(len(ids) == len(set(ids)) == 193, "Expected 193 distinct .NET audit cards")
    require(ids == card_ids("net8-audit-rust-scope.md"), "Audit scope differs from matrix")
    report = (okf / "porting-results-1.144.md").read_text(encoding="utf-8")
    rows = report.split("## ", 1)[0].split("| № | Состояние | Свидетельство |")
    require(len(rows) == 2, "Missing 1.144 results table")
    counts = {"Проверено": 0, "Граница": 0, "Частично": 0}
    seen = set()
    boundaries = set()
    for line in rows[1].splitlines():
        if not line.strip() or line.startswith("| ---"):
            continue
        parts = [part.strip() for part in line.split("|")]
        require(len(parts) == 5 and not parts[0] and not parts[4], ("Invalid audit row", line))
        number, status, evidence = parts[1:4]
        require(number in ids and number not in seen, ("Unknown or duplicate audit card", number))
        require(status in counts and evidence, ("Missing audit status or evidence", number))
        seen.add(number)
        counts[status] += 1
        if status == "Граница":
            boundaries.add(number)
    require(seen == set(ids), ("Missing audit cards", sorted(set(ids) - seen)))
    emit(f"1.144 cards={len(ids)} verified={counts['Проверено']} boundary={counts['Граница']} "
         f"partial={counts['Частично']} unreviewed={len(ids) - len(seen)}")
    current = (okf / "porting-results-1.145.md").read_text(encoding="utf-8")
    scenarios, boundary = validate_recheck(current, set(ids), boundaries)
    emit(f"1.145 cards={len(ids)} scenarios={scenarios} boundary={boundary} unlisted=0")
    current = (okf / "porting-results-1.146.md").read_text(encoding="utf-8")
    scenarios, boundary = validate_recheck(current, set(ids), boundaries, "1.146")
    emit(f"1.146 cards={len(ids)} scenarios={scenarios} boundary={boundary} unlisted=0")
    current = (okf / "porting-results-1.147.md").read_text(encoding="utf-8")
    scenarios, boundary = validate_recheck(current, set(ids), boundaries, "1.147")
    pending = len(ids) - scenarios - boundary
    emit(f"1.147 cards={len(ids)} scenarios={scenarios} boundary={boundary} "
         f"pending={pending} unlisted=0")
    return scenarios, boundary, pending


def run(work, engine, *args):
    cmd = ["dotnet", engine] if engine.suffix == ".dll" else [engine]
    return subprocess.check_output(
        [*cmd, *args], cwd=work, timeout=60, encoding="utf-8"
    ).strip()


def references(work, history):
    manifest = None
    for engine in [CURRENT, *(HISTORY if history else [])]:
        version, digest, kind = run(work, engine, "reference").split()
        require(kind == "release", f"Not a release reference: {engine}")
        source = engine.with_name("DBreeze.dll")
        require(hashlib.sha256(source.read_bytes()).hexdigest().upper() == digest, version)
        api = work / f"{version}.tsv"
        run(work, engine, "api", api)
        rows = api.read_bytes().splitlines()
        require(len(rows) > 0, f"Empty API for {version}")
        if engine == CURRENT:
            require(version == "1.149.2026.1227" and
                    digest == "1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A",
                    f"Wrong acceptance reference: {version} {digest}")
            manifest = rows
        elif engine == HISTORY[0]:
            require(rows == manifest, "Public API changed between 1.143 and 1.149")
        print(f"PASS {version} {digest} API={len(rows)}")

    # The bytes must be checked even when the version matches and the
    # process supplies the replacement hash used by historical hook runners.
    original = CURRENT.with_name("DBreeze.dll").read_bytes()
    variants = [(CURRENT, original + b"\0")]
    if history:
        # A newer version satisfies .NET's minimum requested assembly
        # version, so the 1.143 probe must exercise the explicit guard.
        variants.append((HISTORY[0], original))
    for i, (probe, data) in enumerate(variants):
        negative = work / f"wrong-reference-{i}"
        negative.mkdir()
        for file in probe.parent.glob("Oracle.*"):
            shutil.copyfile(file, negative / file.name)
        dll = negative / "DBreeze.dll"
        dll.write_bytes(data)
        wrong_hash = hashlib.sha256(data).hexdigest().upper()
        attempt = subprocess.run(
            ["dotnet", negative / "Oracle.dll", "reference"], cwd=negative,
            capture_output=True, timeout=30,
            env=dict(os.environ, DBREEZE_REFERENCE_SHA256=wrong_hash),
        )
        require(attempt.returncode and b"Unexpected assembly" in attempt.stderr
                and wrong_hash.encode() in attempt.stderr, attempt.stderr)
    print(f"PASS rejected {len(variants)} incorrect references")


def occupied_numbers(work, rust):
    count = 0
    for creator, retry in [(CURRENT, rust), (rust, CURRENT)]:
        for suffix in ["", ".rol", ".rhp"]:
            for kind in ["empty", "data", "directory"]:
                folder = work / f"collision-{count}"
                folder.mkdir()
                path = folder / ("10000001" + suffix)
                data = b"unrelated database" if kind == "data" else b""
                if kind == "directory":
                    path.mkdir()
                else:
                    path.write_bytes(data)
                for engine, stage in [(creator, "reject"), (retry, "retry"), (creator, "read")]:
                    run(work, engine, "schema-create", folder, stage)
                    require(list(folder.glob("10000001*")) == [path], (path, stage))
                    if kind == "directory":
                        require(path.is_dir() and not list(path.iterdir()), path)
                    else:
                        require(path.read_bytes() == data, path)
                count += 1
    print(f"PASS {count} occupied file-number exchanges")


def placement(work, rust):
    folder = work / "placement"
    folder.mkdir()
    name = run(work, CURRENT, "placement", folder, "create")
    require(name.isdecimal(), name)
    data = folder / "db" / name
    log, marker = data.with_suffix(".rol"), data.with_suffix(".rhp")
    original = data.read_bytes()
    pos = original.index(bytes.fromhex("8000000180000048")) + 7

    def snapshot(root):
        return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}

    def expect(engine, action, result, root=folder):
        actual = run(work, engine, "placement", root, action)
        require(actual == result, (engine, action, actual, result))

    # A new home with the same files and the same relative layout is not
    # the registered database. Neither client may attempt journal recovery.
    moved = work / "placement-copy"
    shutil.copytree(folder, moved)
    for engine in [CURRENT, rust]:
        for action in ["reject-default", "reject-order", "reject-memory", "reject-remote",
                       "reject-copy"]:
            root = moved if action == "reject-copy" else folder
            before = snapshot(root)
            expect(engine, action, "rejected", root)
            require(before == snapshot(root), ("changed files", engine, action))
        expect(engine, "read", "72")
        expect(engine, "shared", "72")
    print("PASS registered placement, 10 rejections without file changes")

    def pointer(n):
        return ((1 << 63) + n).to_bytes(8, "big")

    def undo(at, value):
        return b"\x01" + at.to_bytes(5, "big") + len(value).to_bytes(4, "big") + value

    first = undo(pos, b"G")
    second = undo(pos - 1, b"\x00F")
    entries = first + second
    end = pointer(len(entries))
    cases = [(end[:n], entries) for n in range(1, 8)]
    cases += [(end, entries[:n]) for n in range(len(entries))]
    cases += [(pointer(-1), entries), (pointer(len(first)+1), entries),
              (end, first + b"\x02" + second[1:]),
              (end, first + undo(len(original)-1, b"ab"))]
    for n, (header, payload) in enumerate(cases):
        marker.write_bytes(header)
        log.write_bytes(payload)
        for engine in [CURRENT, rust]:
            expect(engine, "reject-undo", "rejected")
            require((data.read_bytes(), marker.read_bytes(), log.read_bytes())
                    == (original, header, payload), ("partial undo", engine, n))
    print(f"PASS {len(cases)} incomplete or invalid rollback sets rejected by both engines")

    for writer, reader in [(CURRENT, rust), (rust, CURRENT)]:
        for suffix in [b"", b"tail"]:
            data.write_bytes(original)
            marker.write_bytes(end + suffix)
            log.write_bytes(entries + b"ignored tail")
            expect(writer, "read", "71")
            expect(reader, "read", "71")
            require(marker.read_bytes()[:8] == pointer(0), "Active rollback pointer")
    expect(rust, "change", "71")
    expect(CURRENT, "changed", "73")
    print("PASS reverse overlapping rollback in both directions and registered Rust commit")


def rename_source(work, rust):
    """A rejected rename must not recover or initialize the source."""
    def pointer(n):
        return ((1 << 63) + n).to_bytes(8, "big")

    def record(at, payload):
        return b"\x01" + at.to_bytes(5, "big") + len(payload).to_bytes(4, "big") + payload

    def snapshot(files):
        return {p.name: (p.read_bytes(), p.stat().st_ino, p.stat().st_mtime_ns)
                for p in files if p.is_file() and not p.name.startswith("_DBreezeTranJrnl")}

    count = 0
    for mode in ("plain", "strict"):
        for writer, reader in [(rust, CURRENT), (CURRENT, rust)]:
            root = work / f"rename-{mode}-{writer.stem}"
            root.mkdir()
            (root / "зал-ƛ-ᾀ").mkdir()

            def invoke(engine, op):
                return run(work, engine, "placement", root, f"rename-{op}-{mode}")

            home = root / "db"
            src = home / invoke(CURRENT, "seed")
            files = [src, src.with_suffix(".rol"), src.with_suffix(".rhp")]
            image = src.read_bytes()
            undo = record(0, image[:64])
            broken = b"\x00\x07" + image[2:]
            cases = [
                (None, b"", b""), (image, None, b""), (image, b"", None),
                (image[:63], b"", b""), (bytes(64), b"", b""),
                (b"\x02" + image[1:], b"", b""), (broken, b"", b""),
                (image[:15] + b"!" + image[16:], b"", b""),
                (image, undo, pointer(-1)), (image, undo, pointer(0) + b"x"),
                (image, undo, pointer(0)[:7]), (image, undo[:-1], pointer(len(undo))),
                (image, undo, pointer(len(undo) - 1)), (broken, undo, pointer(0)),
            ]
            for first in (0, 63, len(image) - 6):
                cases.append((image[:2] + first.to_bytes(5, "big") + image[7:], b"", b""))
            for tail in (b"\x02", record(len(image), b"x")):
                cases.append((broken, undo + tail, pointer(len(undo + tail))))
            for i, contents in enumerate(cases):
                for path, data in zip(files, contents):
                    if data is None:
                        path.unlink()
                    else:
                        path.write_bytes(data)
                before = snapshot(home.iterdir())
                require(invoke(writer, "try") == "rejected", (root, i, "accepted invalid source"))
                require(before == snapshot(home.iterdir()), (root, i, "mutated rejected files"))
                count += 1
            # A second overlapping record must not override the original root.
            entries = undo + record(1, b"\x07")
            files[1].write_bytes(entries + b"ignored")
            files[2].write_bytes(pointer(len(entries)))
            before = snapshot(files)
            require(invoke(writer, "try") == "ok", root)
            require(before == snapshot(files), ("rename applied rollback", root))
            require([p for p in home.iterdir() if p.name.isdecimal()] == [src], root)
            require(invoke(reader, "read") == "71", root)
            require(files[2].read_bytes() == pointer(0), root)
    print(f"PASS {count} rejected rename sources, 4 untouched active rollbacks recovered by the other engine")


def donor_exchange(work, rust):
    run(work, CURRENT, "restore-names", work / "restore-names")
    output = run(work, CURRENT, "restore-sources", work / "restore-sources")
    if output:
        print(output)
    print("PASS 1.149 RestoreSourceTests and RestorePathTests (hard links require a separate check)")
    for i, (writer, reader) in enumerate([(rust, CURRENT), (CURRENT, rust)]):
        for stage in ("donor-move", "donor-reuse"):
            root = work / f"{stage}-{i}"
            root.mkdir()
            def action(engine, op):
                return run(work, engine, "placement", root, op)
            action(CURRENT, "create")
            alt = root / "зал-ƛ-ᾀ"
            original, = [p for p in alt.iterdir() if p.name.isdecimal()]
            require(action(writer, stage) == original.name, "changed donor number")
            for engine in (reader, writer):
                require(action(engine, "donor-read") == "2 91 92 35", ("bad destination", root))
                expected = "98" if stage == "donor-reuse" else "table missing"
                require(action(engine, "strict-cold") == expected, ("donor after restart", root))
                for suffix in ("", ".rol", ".rhp"):
                    require(original.with_suffix(suffix).exists() == (stage == "donor-reuse"), original)
    print("PASS 1.149 RestoreNameTests and 4 registered transfers with independent logging, retry and donor reuse")


def transfer_exchange(work, rust, *, links=False, crashes=False, clean_writer=False):
    """Compare the live file, the archive command bytes and both restorers."""
    engines = [rust, CURRENT]
    zero = (1 << 63).to_bytes(8, "big")

    def group(number, donor, image):
        def command(key, kind, value=b"", at=0):
            payload = int(key).to_bytes(8, "big") + bytes([kind])
            if kind <= 2:
                payload += ((1 << 63) + at).to_bytes(8, "big") + value
            return len(payload).to_bytes(4, "big") + payload
        out = b"".join(command(number, k) for k in (3, 4, 5))
        out += b"".join(command(number, 0, image[i:i+65536], i) for i in range(0, len(image), 65536))
        out += command(number, 2, zero)
        if donor:
            out += b"".join(command(donor, k) for k in (3, 4, 5))
            out += command(donor, 0, bytes(64)) + command(donor, 2, zero) + command(donor, 5)
        return out

    def archive(root):
        return b"".join(p.read_bytes() for p in sorted((root / "archive").glob("*.ibp")))

    def action(engine, root, phase):
        return run(work, engine, "transfer", root, phase)

    seed = work / "transfer-seed"
    seed.mkdir()
    number, donor = action(CURRENT, seed, "seed").split()
    original = (seed / "db" / donor).read_bytes()
    initial = archive(seed)
    require(len(original) > 131072 and initial, seed)
    points = ["copy.created", "copy.flushed", "archive.chunk", "archive.prepared",
              "before-replace", "archive.before-finalize", "archive.completed", "replaced",
              "before-cleanup", "source-removed", "helper-removed", "cleaned"]
    cases = points if crashes else (["table", "file", "", ".rol", ".rhp"] if links
                                    else ["table", "file", "table-undo", "file-undo"])
    for writer, reader in (engines, engines[::-1]):
        if not (crashes or links):
            for step, expected in (("log-start", "Started 41"), ("log-rollback", "Started 71"), ("log-done", "Done 71")):
                root = work / f"{writer.stem}-{step}"
                shutil.copytree(seed, root)
                action(writer, root, step)
                require(action(reader, root, "log-read") == expected, (root, expected))
        for i, case in enumerate(cases):
            root = work / f"transfer-{writer.stem}-{i}"
            shutil.copytree(seed, root)
            dest, stage = [root / "db" / key for key in (number, donor)]
            external = root / "external"
            internal = case.startswith("table") and not crashes
            src = stage if internal else external
            if links and case in ("", ".rol", ".rhp"):
                alias = dest.with_suffix(case)
                os.link(alias, external)
                before = alias.read_bytes()
                action(writer, root, "collision")
                require(os.path.samefile(alias, external) and before == alias.read_bytes(), root)
                continue
            if links:
                os.link(stage, root / "retained" if internal else src)
            elif not internal:
                src.write_bytes(original)
            if crashes or case.endswith("-undo"):
                undo = b"\x01" + bytes(8) + b"\x40" + original[:64]
                src.write_bytes(bytes(64) + original[64:])
                src.with_suffix(".rol").write_bytes(undo)
                src.with_suffix(".rhp").write_bytes(((1 << 63) + len(undo)).to_bytes(8, "big"))
            before = [(p.stat().st_ino, p.read_bytes()) for p in (dest.with_suffix(".rol"), dest.with_suffix(".rhp"))]
            if crashes:
                cmd = [writer]
                env = os.environ.copy()
                key = "DBREEZE_CRASH_AT"
                if writer == CURRENT:
                    hook = ARTIFACTS / "hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll"
                    cmd = ["dotnet", hook]
                    key = "DBREEZE_NET_CRASH_AT"
                    env["DBREEZE_REFERENCE_SHA256"] = hashlib.sha256(hook.with_name("DBreeze.dll").read_bytes()).hexdigest().upper()
                env[key] = "restore." + case
                mode = "clean-file" if clean_writer else "file"
                child = subprocess.run([*cmd, "transfer", root, mode], cwd=work, env=env, timeout=60)
                require(child.returncode == 86, ("missed crash", case, root, child.returncode))
                expected = "41" if i < points.index("archive.before-finalize") else "71"
                require(action(reader, root, "read") == expected, (case, root))
                require(action(writer, root, "read") == expected, (case, root))
                incomplete = points.index("archive.chunk") <= i < points.index("archive.completed")
                if incomplete:
                    suffix = archive(root)[len(initial):]
                    # The .NET engine may first publish an empty system
                    # journal. Skip only complete frames up to the group.
                    offset = 0
                    while offset + 4 <= len(suffix):
                        size = int.from_bytes(suffix[offset:offset+4], "big")
                        if size == 0:
                            break
                        require(9 <= size <= len(suffix) - offset - 4, (root, size))
                        offset += size + 4
                    require(suffix[offset:offset+13] == bytes(4) + int(number).to_bytes(8, "big") + bytes([3]),
                            ("prefix", root, case))
                    for engine in engines:
                        cmd = ["dotnet", engine] if engine == CURRENT else [engine]
                        attempt = subprocess.run([*cmd, "restore", root / engine.stem, root / "archive"],
                                                 cwd=work, capture_output=True, timeout=30)
                        require(attempt.returncode != 0, ("accepted incomplete backup", root, case, engine))
                else:
                    (root / "restored").mkdir()
                    run(work, reader, "restore", root / "restored/db", root / "archive")
                    require(action(writer, root / "restored", "read") == expected, ("backup", root, case))
                if expected == "41":
                    # The target is unchanged. Retry only after inspecting it,
                    # using a fresh archive directory outside the failed chain.
                    (root / "archive").rename(root / "previous-archive")
                    action(reader, root, "file")
                    require(action(writer, root, "read") == "71", ("retry", root, case))
                else:
                    action(reader, root, "edit")
                    require(action(writer, root, "read") == "92", ("edit", root, case))
                continue
            action(writer, root, "table" if internal else "file")
            require(dest.read_bytes() == original and not src.exists(), ("image", root))
            for j, suffix in enumerate([".rol", ".rhp"]):
                p = dest.with_suffix(suffix)
                require(p.stat().st_ino == before[j][0] and p.read_bytes() == (before[j][1] if j else b""), p)
            expected = group(number, donor if internal else None, original)
            require(archive(root)[len(initial):].count(expected) == 1, ("archive bytes", root))
            action(reader, root, "edit")
            require(action(writer, root, "read") == "92", root)
            if links:
                require((root / "retained" if internal else stage).read_bytes() == original, ("alias", root))
            for engine in engines:
                restored = root / engine.stem
                restored.mkdir()
                run(work, engine, "restore", restored / "db", root / "archive")
                require(action(reader, restored, "read") == "71", ("backup", root))
                require((restored / "db" / number).read_bytes() == original, ("restored image", root))
                for suffix in ("", ".rol", ".rhp"):
                    require((restored / "db" / (donor + suffix)).exists() != internal, ("donor", root))
    print(f"PASS {len(cases)*2} transfer cases, links={links}, crashes={crashes}, cross-engine verification")


def internal_transfer_recovery(work, rust, *, clean_writer=False):
    """Crash while consuming a cold internal donor with a pending rollback."""
    hook = ARTIFACTS / "hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll"
    seed = work / "cold-seed"
    seed.mkdir()
    target, donor = run(work, CURRENT, "transfer", seed, "seed").split()
    source = seed / "db" / donor
    before = source.read_bytes()
    require(len(before) > 131072, seed)
    undo = b"\x01" + bytes(8) + b"\x40" + before[:64]
    source.write_bytes(bytes(64) + before[64:])
    source.with_suffix(".rol").write_bytes(undo)
    marker = ((1 << 63) + len(undo)).to_bytes(8, "big")
    source.with_suffix(".rhp").write_bytes(marker)
    phases = ("recovery", "archive.chunk", "archive.prepared", "before-replace",
              "archive.before-finalize", "archive.completed", "replaced", "before-cleanup",
              "helper-removed", "cleaned")
    for engine, reader in ((rust, CURRENT), (CURRENT, rust)):
        env = os.environ.copy()
        if engine == CURRENT:
            cmd = ["dotnet", hook]
            key = "DBREEZE_NET_CRASH_AT"
            flush = "recovery.data.flushed"
            env["DBREEZE_REFERENCE_SHA256"] = hashlib.sha256(
                hook.with_name("DBreeze.dll").read_bytes()).hexdigest().upper()
        else:
            cmd = [rust]
            key = "DBREEZE_CRASH_AT"
            flush = "restore-synced"
        for i, phase in enumerate(phases):
            root = work / f"cold-{engine.stem}-{i}"
            shutil.copytree(seed, root)
            stage = root / "db" / donor
            env[key] = flush if phase == "recovery" else "restore." + phase
            mode = "clean-table" if clean_writer else "table"
            child = subprocess.run([*cmd, "transfer", root, mode], cwd=work, env=env, timeout=60)
            require(child.returncode == 86, ("missed internal crash", phase, root, child.returncode))
            moved = i >= phases.index("archive.before-finalize")
            require(stage.exists() != moved, ("donor lifetime", root, phase))
            require((root / "db" / (target if moved else donor)).read_bytes() == before,
                    ("incomplete committed image", root, phase))
            helper = stage.with_suffix(".rhp")
            if i < phases.index("helper-removed"):
                expected = marker if phase == "recovery" else (1 << 63).to_bytes(8, "big")
                require(helper.read_bytes() == expected, ("donor marker", root, phase))
            else:
                require(not helper.exists(), ("unexpected donor marker", root, phase))
            state = "71 150000 -1 0" if moved else "41 0 71 150000"
            # Each runtime must be able to recover the original crash image on its own.
            copy = work / f"cold-local-{engine.stem}-{i}"
            shutil.copytree(root, copy)
            for first, second, path in ((reader, engine, root), (engine, reader, copy)):
                require(run(work, first, "transfer", path, "read-pair") == state, (path, phase, first))
                if moved:
                    run(work, first, "transfer", path, "reuse")
                result = "71 150000 93 0" if moved else state
                require(run(work, second, "transfer", path, "read-pair") == result, (path, phase, second))
    print(f"PASS {2*len(phases)} internal donor crashes, independent opens, marker order and donor reuse")


def registered_recovery(work, rust):
    hook = ARTIFACTS / "hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll"
    env = os.environ.copy()
    env["DBREEZE_REFERENCE_SHA256"] = hashlib.sha256(hook.with_name("DBreeze.dll").read_bytes()).hexdigest().upper()
    points = [("marker", "storage.active-marker.flushed"), ("data", "storage.data.flushed")]
    points += [(p, p) for p in ("journal.empty-root.committed", "journal.tail.trimmed",
                                  "journal.rollback.trimmed", "journal.helper.trimmed")]
    zero = (1 << 63).to_bytes(8, "big")

    def members(path):
        return [path, path.with_suffix(".rol"), path.with_suffix(".rhp")]

    def ids(paths):
        return [p.stat().st_ino for p in paths]

    for i, (writer, reader) in enumerate([(rust, CURRENT), (CURRENT, rust)]):
        def action(engine, op):
            return run(work, engine, "placement", root, op)

        for j, pair in enumerate(points):
            root = work / f"cut-{i}-{j}"
            root.mkdir()
            main = root / "db" / action(CURRENT, "create")
            journal = members(main.parent / "_DBreezeTranJrnl")
            files = journal + members(main)
            action(rust, "decide")
            main.with_suffix(".rhp").write_bytes(((1 << 63) + 1).to_bytes(8, "big"))
            before = ids(files)
            cmd = ["dotnet", hook] if writer == CURRENT else [writer]
            var = "DBREEZE_NET_CRASH_AT" if writer == CURRENT else "DBREEZE_CRASH_AT"
            child = subprocess.run([*cmd, "placement", root, "strict-orders"], cwd=work, timeout=30,
                                   env={**env, var: pair[i]})
            require(child.returncode == 86, ("missed crash", root, pair[i], child.returncode))
            require(ids(files) == before and main.with_suffix(".rhp").read_bytes() == zero, ("before restart", root))
            if j >= 2:
                require(journal[0].read_bytes()[:64] == bytes(64), ("empty root", root))
            for engine in (reader, writer):
                require(action(engine, "strict-orders") == "72", ("recovery", root, engine))
                require(action(engine, "strict-cold") == "91", ("other table", root, engine))
                require(ids(files) == before, ("replaced files", root))
            require(action(rust, "change") == "72" and action(CURRENT, "changed") == "73",
                    ("post-recovery commit", root))
        print(f"PASS {len(points)} journal reset crashes in {writer.stem}, peer recovery, original file IDs and subsequent commit")

        root = work / f"trim-{i}"
        root.mkdir()
        main = root / "db" / action(CURRENT, "create")
        journal = members(main.parent / "_DBreezeTranJrnl")
        logs = [p.with_suffix(".rol") for p in [main.parent / "_DBreezeSchema", main, journal[0]]]
        before = ids(journal + logs)
        for length in (131071, 131072):
            for log in logs:
                log.write_bytes(b"X"*length)
                log.with_suffix(".rhp").write_bytes(zero)
            action(writer, "reject-order")
            require(all(p.stat().st_size == length for p in logs), "log cleaned before placement check")
            require(action(writer, "strict-orders") == "72", "failed to open with retained logs")
            expected = length if length < 131072 else 0
            require([p.stat().st_size for p in logs] == [expected]*3, ("log threshold", root, logs))
            require(ids(journal + logs) == before, ("log identity", root))
        for length in (10*1024*1024, 10*1024*1024+1):
            with journal[0].open("r+b") as output:
                output.truncate(length)
            require(action(writer, "strict-orders") == "72", "journal threshold")
            require(journal[0].stat().st_size == (length if length == 10*1024*1024 else 64), root)
            require(ids(journal + logs) == before, "journal identity")
        require([p.read_bytes() for p in journal] == [bytes(64), b"", b""], "journal reset")
        require(action(reader, "strict-orders") == "72", "reopen compacted journal")
        print(f"PASS {writer.stem} registered rollback and journal thresholds, rejected rule order and peer reopen")


def pinned_files(work, rust, *, links_only=False):
    """Same volume, same absolute path, same bytes. Only the identity changes."""
    root = work / "pinned"
    root.mkdir()
    home = root / "db"
    engines = (CURRENT, rust)

    def call(engine, action):
        return run(work, engine, "placement", root, action)

    def capture(engine):
        refs = [bytes.fromhex(line) for line in call(engine, "pin-capture").splitlines()]
        require([len(b) for b in refs] == [57, 105, 177, 321], "pin layout")
        require([b[0] for b in refs] == [1, 2, 3, 4], "pin version")
        return refs

    def snapshot():
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.read_bytes())
                for p in root.rglob("*") if p.is_file() and p != approved}

    def reject(ids):
        approved.write_bytes(ids)
        before = snapshot()
        for engine in engines:
            require(call(engine, "pin-reject") == "rejected", (engine, case))
            require(before == snapshot(), (engine, case, "mutated rejected files"))

    approved = root / "approved"
    main = home / call(CURRENT, "create")
    cold, = [p for p in (root / "зал-ƛ-ᾀ").iterdir() if p.name.isdecimal()]
    saved = root / "saved"
    refs = capture(CURRENT)
    require(refs == capture(rust), "Windows approval bytes")
    all_files = [home / "_DBreezeSchema", main, cold, home / "_DBreezeTranJrnl",
                 home / "_DBreezeTextIndexer", home / "_DBreezeResources"]
    checks = 0
    for i, path in enumerate(all_files):
        for ext in ("", ".rol", ".rhp"):
            file = path.with_suffix(ext)
            case = "pin", file
            if links_only:
                os.link(file, saved)
                reject(refs[-1])
                saved.unlink()
                checks += 1
                continue
            file.rename(saved)
            shutil.copyfile(saved, file)
            require(file.stat().st_ino != saved.stat().st_ino, case)
            for ids in refs:
                minimum = (2 if ext else 1) if i < 3 else (3 if i == 3 else 4)
                if ids[0] >= minimum:
                    reject(ids)
                else:
                    approved.write_bytes(ids)
                    for engine in engines:
                        require(call(engine, "pin-read") == "72 91", (engine, case, ids[0]))
                checks += 1
            saved.replace(file)
    if links_only:
        print(f"PASS {checks} pinned hard links rejected per engine before recovery")
        return
    case = "invalid reference"
    for ids in [b"", b"\x05" + refs[3][1:], *(b[:-1] for b in refs),
                *(b + b"\0" for b in refs), *(b[:-1] + bytes([b[-1] ^ 1]) for b in refs)]:
        reject(ids)
    print(f"PASS four identical Windows approvals, {checks} substitution and 14 malformed reference checks per engine")

    for ids in refs[:2]:
        approved.write_bytes(ids)
        for phase in ("new", "late"):
            for member in range(1 if ids[0] == 1 else 3):
                for engine in engines:
                    case = f"pin-{phase}-{member}"
                    require(call(engine, case) == "6 rejected, restored", (engine, case))
        require(capture(rust) == refs, "regained original files")
    print("PASS 48 late rejections per engine, same-session retry and pinned rename of new tables")

    for writer, reader in (engines, engines[::-1]):
        call(rust, "decide-queue")
        # A committed participant and torn queue helper need the decision.
        # A copied journal, queue or resources set must not consume it.
        pointer = main.with_suffix(".rhp")
        queue = all_files[4].with_suffix(".rhp")
        pointer.write_bytes(((1 << 63) + 1).to_bytes(8, "big"))
        queue.write_bytes(b"XXX")
        for path in all_files[3:]:
            for ext in ("", ".rol", ".rhp"):
                file = path.with_suffix(ext)
                case = "pending", file
                file.rename(saved)
                shutil.copyfile(saved, file)
                reject(refs[2 if path == all_files[3] else 3])
                saved.replace(file)
        approved.write_bytes(refs[3])
        require(call(writer, "pin-read") == "72 91", "pinned queue recovery")
        for file in (pointer, queue):
            require(file.read_bytes() == (1 << 63).to_bytes(8, "big"), file)
        require(call(reader, "pin-read") == "72 91", "pinned reopen after queue recovery")
        require(capture(reader) == refs, "changed IDs after pinned recovery")
    print("PASS 18 pinned rejections per engine with pending decision and both directions of recovery")

    for writer, reader in (engines, engines[::-1]):
        root = work / ("changes-" + writer.stem)
        root.mkdir()
        approved = root / "approved"
        call(CURRENT, "create")
        ids = capture(reader)[3]
        for op, values in [("add", "72 91"), ("recreate", "83 91"), ("restore", "91 94")]:
            case = writer, op
            approved.write_bytes(ids)
            updated = bytes.fromhex(call(writer, "pin-" + op))
            require(updated != ids, ("pin did not change", case))
            reject(ids)
            approved.write_bytes(updated)
            require(call(reader, "pin-read") == values, case)
            require(capture(reader) == capture(writer), case)
            ids = updated
    print("PASS pinned Unicode create, recreation, donor transfer and reuse in both directions")


def registered_files(work, rust, *, links_only=False):
    """Damage only fresh synthetic sets. Keep file IDs, timestamps and bytes on refusal."""
    root = work / "strict"
    root.mkdir()
    home = root / "db"
    alt = root / "зал-ƛ-ᾀ"
    def call(engine, action):
        return run(work, engine, "placement", root, action)

    def snapshot():
        return {p.relative_to(root): (p.stat().st_ino, p.stat().st_mtime_ns, p.read_bytes())
                for p in root.rglob("*") if p.is_file()}

    checks = 0
    def verify(expected, table="orders"):
        nonlocal checks
        before = snapshot()
        for engine in (CURRENT, rust):
            output = call(engine, "strict-" + table)
            require(output == expected, (engine, table, case, expected, output))
            after = snapshot()
            require(after == before, (engine, case, "unexpected file changes",
                    [p for p in before.keys() | after.keys() if before.get(p) != after.get(p)]))
        checks += 1

    case = "absent database"
    verify("open missing")
    require(not home.exists(), "created missing main folder")
    registered_root = root
    root = work / "strict-unregistered"
    root.mkdir()
    run(work, CURRENT, "schema-utf16", root, "main", "seed")
    case = "unregistered legacy schema"
    verify("open invalid")
    (root / "db/_DBreezeTranJrnl").rename(root / "detached")
    case = "require registration before journal"
    verify("open invalid")
    root = registered_root
    main = home / call(CURRENT, "create")
    cold, = [p for p in alt.iterdir() if p.name.isdecimal()]
    queue = home / "_DBreezeTextIndexer"
    resources = home / "_DBreezeResources"
    schema = home / "_DBreezeSchema"
    journal = home / "_DBreezeTranJrnl"
    case = "normal registered read"
    verify("72")
    verify("91", "cold")
    verify("absent", "cache")
    verify("absent", "unknown")
    saved = root / "detached"
    alt.rename(saved)
    case = "absent alternative folder"
    verify("72")
    verify("table missing", "cold")
    require(not alt.exists(), "created missing alternative folder")
    saved.rename(alt)

    def members(path):
        return [path, path.with_suffix(".rol"), path.with_suffix(".rhp")]

    if links_only:
        for path in (schema, journal, resources, queue, main, cold):
            for file in members(path):
                case = "shared", file
                os.link(file, saved)
                phase = "table" if path in (main, cold) else "open"
                verify(phase + " invalid", "cold" if path == cold else "orders")
                saved.unlink()
        print("PASS 18 shared files per engine, unchanged bytes, IDs and write times")
        return
    for path in (schema, journal, resources, queue, main, cold):
        table = "cold" if path == cold else "orders"
        phase = "table" if path in (main, cold) else "open"
        for file in members(path):
            case = "missing", file
            file.rename(saved)
            verify(phase + " missing", table)
            saved.rename(file)
        for length in (0, 63):
            case = "short root", path, length
            path.rename(saved)
            path.write_bytes(bytes(length))
            verify(phase + " invalid", table)
            path.unlink()
            saved.rename(path)
    for path in (main, cold):
        case = "missing whole table", path
        for i, file in enumerate(members(path)):
            file.rename(saved.with_suffix(f".{i}"))
        verify("table missing", "cold" if path == cold else "orders")
        for i, file in enumerate(members(path)):
            saved.with_suffix(f".{i}").rename(file)
    print(f"PASS {checks} registered open and lazy table checks per engine, unchanged bytes, IDs and write times")

    # A new registered database can have no files at all for either auxiliary.
    for engine, reader in [(CURRENT, rust), (rust, CURRENT)]:
        for path in (resources, queue):
            for file in members(path):
                file.unlink()
        require(call(engine, "strict-orders") == "72", "first registered auxiliary open")
        for path in (queue, resources):
            require([p.stat().st_size for p in members(path)] == [64, 0, 0], path)
        require(call(reader, "strict-cold") == "91", "cross-read new auxiliary files")
    print("PASS first-use queue and resources in both directions")

    # Reject torn uncommitted helpers before the user decision is consumed.
    # Only an explicit queue decision authorizes clearing its torn pointer.
    for writer, reader in [(rust, CURRENT), (CURRENT, rust)]:
        call(rust, "decide")
        pointer = main.with_suffix(".rhp")
        pointer.write_bytes(((1 << 63) + 1).to_bytes(8, "big"))
        for path in [resources, queue]:
            helper = path.with_suffix(".rhp")
            for length in range(1, 8):
                case = "incomplete auxiliary marker", path, length
                helper.write_bytes(b"X"*length)
                verify("open invalid")
            helper.write_bytes(b"")
        call(rust, "decide-queue")
        queue.with_suffix(".rhp").write_bytes(b"XXX")
        require(call(writer, "strict-orders") == "72", "committed queue recovery")
        for file in [pointer, queue.with_suffix(".rhp")]:
            require(file.read_bytes() == (1 << 63).to_bytes(8, "big"), file)
        require(call(reader, "strict-orders") == "72", "reopen after committed queue recovery")
    print("PASS 28 torn auxiliary markers per engine, recovery of a committed queue in both directions")


def working_directory(work, rust):
    run(work, CURRENT, "configuration-lifetime", work / "configuration")
    rules = run(work, CURRENT, "location-rules", work / "net-rules").splitlines()
    actual = run(work, rust, "location-rules", work / "rust-rules").splitlines()
    require(len(rules) == len(actual) == 48, (rules, actual))
    for expected, observed in zip(rules, actual):
        require(expected == observed, (expected, observed))
    print("PASS 48 startup and live placement rules with retry and table numbers")
    run(work, CURRENT, "table-numbers", work / "numbers")
    for mode in ["disk", "memory", "remote"]:
        for i, (writer, reader) in enumerate([(rust, CURRENT), (CURRENT, rust)]):
            root = work / f"cwd-{mode}-{i}"
            (root / "first").mkdir(parents=True)
            traps = []
            for name in ["base", "alt", "later", "wrong"]:
                trap = root / "second" / name
                trap.mkdir(parents=True)
                for n in range(10000001, 10000005):
                    file = trap / str(n)
                    file.write_bytes(b"untouched")
                    traps.append(file)
            for engine, stage in [(writer, "write"), (reader, "read")]:
                if mode == "memory" and stage == "read":
                    continue  # no persistent schema for a MEMORY engine
                rows = run(work, engine, "working-directory", root, mode, stage).splitlines()
                base = "abs/base" if mode == "disk" else "base"
                expected = [f"заказы-甲 10000001 {base}/10000001 21",
                            "local 10000002 abs/alt/10000002 22",
                            "late 10000003 abs/later/10000003 23",
                            "ram 10000004 MEMORY " + ("24" if stage == "write" else "0")]
                require(rows == expected, (mode, engine, stage, rows))
                require(sorted(traps) == sorted(p for p in (root/"second").rglob("*") if p.is_file())
                        and all(p.read_bytes() == b"untouched" for p in traps), "Changed unrelated files")
            for subdir, number in [("alt", "10000002"), ("later", "10000003")]:
                require((root / "first" / subdir / number).is_file(), (root, subdir, number))
    print("PASS 40 path and number observations, 96 unrelated files, both writers and readers")


def schema_names(work, rust, history):
    def files(root):
        return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}

    cases = [(origin, "seed", writer) for origin in (rust, CURRENT) for writer in (rust, CURRENT)]
    if history:
        cases.extend((old, part, rust) for old in HISTORY for part in ("high", "low"))
    for location in ("main", "alt"):
        for i, (origin, seed, writer) in enumerate(cases):
            root = work / f"names-{location}-{i}"
            root.mkdir()
            def step(engine, stage):
                return run(work, engine, "schema-utf16", root, location, stage)
            step(origin, seed)
            # On startup 1.144 recycles an empty journal left over from
            # Rust's three-table commit. Isolate that from the refused calls.
            seeded = files(root)
            step(CURRENT, "open")
            before = files(root)
            stable = lambda snapshot: {p: b for p, b in snapshot.items() if p.stem != "_DBreezeTranJrnl"}
            require(len(before) >= 12 and stable(before) == stable(seeded), ("unexpected startup change", root))
            for engine in (rust, CURRENT):
                step(engine, "reject")
                require(files(root) == before, ("files changed after invalid name", root, engine))
            for engine, stage in [(writer, "edit"), (CURRENT if writer == rust else rust, "read")]:
                values = step(engine, stage).splitlines()
                require(values == ["71", "31", "55", "99"], (root, engine, stage, values))
    print(f"PASS {2*len(cases)} UTF-16 schema exchanges, unchanged files after rejected deletes and renames")


def transport(work, rust, history):
    def run_step(engine, action, expected):
        got = run(work, engine, "transport", root, action)
        require(got == expected, (engine, root, action, got, expected))

    def files(server):
        return {p.relative_to(server): hashlib.sha256(p.read_bytes()).digest()
                for p in server.rglob("*") if p.is_file()}

    for i, (writer, peer) in enumerate([(rust, CURRENT), (CURRENT, rust)]):
        root = work / f"transport-{i}"
        run_step(peer, "seed", "11 12\n21 22")
        before = files(root / "B")
        require(len(before) >= 15, "Missing server B files")
        run_step(writer, "commit", "0 0 101 102")
        run_step(writer, "schema", "0 0 101 102")
        run_step(rust, "prepare", "")
        run_step(writer, "recover", "0 2 101 102")
        require(before == files(root / "B"), "Second server changed")
        for reader in [peer, writer]:
            run_step(reader, "read", "101 102\n21 22")
    if history:
        for i, engine in enumerate(HISTORY):
            root = work / f"split-{i}"
            run_step(engine, "seed", "11 12\n21 22")
            run_step(engine, "commit", "split")
            run_step(rust, "read", "101 12\n21 102")
    print("PASS transport changes at commit, schema and recovery, both cross-server reopens")


def remote(work, rust):
    fixture = ROOT / "tests/fixtures/remote-schema-1.144.txt"
    expected = fixture.read_text(encoding="utf-8").splitlines()
    require(len(expected) == 7, "Incomplete remote comparison")
    for line in expected:
        op = line.split()[0]
        observed = run(work, CURRENT, "schema-remote", work / op, op)
        require(observed == line, (op, line, observed))
    print("PASS 7 remote schema traces, including lost Close replies")

    engines = {"rust": rust, "net": CURRENT}
    for writer, engine in engines.items():
        root = work / writer
        run(work, engine, "schema-backup", root)
        folders = {"server": root / "server/db"}
        for reader, restorer in engines.items():
            path = root / reader
            run(work, restorer, "restore", path, root / "archive")
            folders[reader] = path
        for source, folder in folders.items():
            for number in [10000001, 10000002, 10000003]:
                for suffix in ["", ".rol", ".rhp"]:
                    path = folder / f"{number}{suffix}"
                    keep = source == "server" or number == 10000001
                    require(path.is_file() if keep else not path.exists(), (path, keep))
            for verifier in engines.values():
                run(work, verifier, "schema-verify", folder)
    print("PASS 2 servers and 4 restored databases, 12 reads, 54 file checks")


def journal_upper(work):
    pairs = run(work, CURRENT, "journal-upper").splitlines()
    digest = hashlib.sha256()
    for pair in pairs:
        source, target = pair.split()
        for scalar in (source, target):
            digest.update(int(scalar, 16).to_bytes(4, "big"))
    expected = (ARTIFACTS.parent / "tests/journal-upper.txt").read_text().strip()
    require(f"{len(pairs)} {digest.hexdigest()}" == expected, "Invariant casing changed")
    print(f"PASS journal path uppercase, 1112064 scalars, {len(pairs)} changes")


def journal_groups(work, rust, history):
    observed = run(work, rust, "--ownership").splitlines()
    expected = run(work, CURRENT, "journal-ownership").splitlines()
    require(len(expected) == 40 and observed == expected,
            ("Journal ownership", len(expected), len(observed),
             [(n, r) for n, r in zip(expected, observed) if n != r][:8]))
    require(sum(line.startswith("live-failure ") and line.endswith("ok 0  True ok ok")
                for line in observed) == 12, observed[-12:])
    print("PASS 28 journal configuration changes and 12 remote constructors without a second Open")
    actual = run(work, rust, "--groups").splitlines()
    current = run(work, CURRENT, "journal-groups").splitlines()
    require(len(current) == 52 and current == actual,
            ("Journal groups", len(current), len(actual),
             [(n, r) for n, r in zip(current, actual) if n != r][:8]))
    require("retry ok 12 True" in current and "closed ObjectDisposedException" in current, current[-7:])
    require(run(work, CURRENT, "journal-overlap") == "overlap ok InvalidOperationException 1",
            "Concurrent FinishTransaction")
    if history:
        old = run(work, HISTORY[0], "journal-groups").splitlines()
        require("retry ok 22 True" in old and "closed ok" in old, old[-7:])
        require(run(work, HISTORY[0], "journal-overlap") == "overlap ok ok 2",
                "Historical concurrent FinishTransaction")
    print("PASS 52 journal group results and concurrent FinishTransaction")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("work", type=Path, nargs="?")
    parser.add_argument("--summary", action="store_true", help="check the saved OKF ledger only")
    parser.add_argument("--history", action="store_true")
    parser.add_argument("--registered-crashes", action="store_true")
    parser.add_argument("--pinned", action="store_true")
    parser.add_argument("--closed", action="store_true")
    parser.add_argument("--opening", action="store_true")
    parser.add_argument("--opening-links", action="store_true")
    parser.add_argument("--closed-links", action="store_true")
    parser.add_argument("--transfer-crashes", action="store_true")
    parser.add_argument("--registered-links", action="store_true",
                        help="test Windows hard links on a fresh fixture with an existing probe")
    args = parser.parse_args()
    card_summary()
    if args.summary:
        raise SystemExit(0)
    if args.work is None:
        parser.error("work directory required for executable checks")
    folder = args.work.resolve(strict=True)
    require(folder.parent == (ARTIFACTS / "audit-144").resolve(), folder)
    if args.opening or args.opening_links:
        import uuid
        import table_opening
        fresh = folder / str(uuid.uuid4())
        fresh.mkdir()
        probe = folder / "schema_exchange.exe"
        if args.opening_links:
            table_opening.linked_logs(fresh, probe, CURRENT, run, require)
        else:
            table_opening.memory_files(fresh, probe, CURRENT, run, require)
            result = run(fresh, CURRENT, "restore-table", fresh / "restore-table")
            if result:
                print(result)
            print("PASS DBreeze 1.149 RestoreTableTests release")
            table_opening.donor_exchange(fresh, probe, CURRENT, run, require)
            table_opening.verify(fresh, probe, CURRENT, run, require)
        raise SystemExit(0)
    if args.closed or args.closed_links:
        import uuid
        import closed_placement
        fresh = folder / str(uuid.uuid4())
        fresh.mkdir()
        closed_placement.verify(fresh, folder / "schema_exchange.exe", CURRENT, run, require, links=args.closed_links)
        raise SystemExit(0)
    if args.registered_crashes:
        registered_recovery(folder, folder / "schema_exchange.exe")
        raise SystemExit(0)
    if args.transfer_crashes:
        for clean_writer in (False, True):
            root = folder / ("clean-writer" if clean_writer else "unopened")
            root.mkdir()
            print(f"Transfer recovery with {root.name} destination")
            transfer_exchange(root, folder / "schema_exchange.exe", crashes=True, clean_writer=clean_writer)
            internal_transfer_recovery(root, folder / "schema_exchange.exe", clean_writer=clean_writer)
        raise SystemExit(0)
    if args.registered_links or args.pinned:
        import uuid
        fresh = folder / str(uuid.uuid4())
        fresh.mkdir()
        pinned_files(fresh, folder / "schema_exchange.exe", links_only=args.registered_links)
        if args.pinned:
            raise SystemExit(0)
        registered_files(fresh, folder / "schema_exchange.exe", links_only=True)
        transfer_exchange(fresh, folder / "schema_exchange.exe", links=True)
        raise SystemExit(0)
    references(folder, args.history)
    journal_upper(folder)
    journal_groups(folder, folder / "journal_cases.exe", args.history)
    working_directory(folder, folder / "schema_exchange.exe")
    schema_names(folder, folder / "schema_exchange.exe", args.history)
    donor_exchange(folder, folder / "schema_exchange.exe")
    import table_opening
    table_opening.memory_files(folder, folder / "schema_exchange.exe", CURRENT, run, require)
    table_opening.donor_exchange(folder, folder / "schema_exchange.exe", CURRENT, run, require)
    table_opening.verify(folder, folder / "schema_exchange.exe", CURRENT, run, require)
    rename_source(folder, folder / "schema_exchange.exe")
    transfer_exchange(folder, folder / "schema_exchange.exe")
    transport(folder, folder / "schema_exchange.exe", args.history)
    placement(folder, folder / "schema_exchange.exe")
    registered_files(folder, folder / "schema_exchange.exe")
    pinned_files(folder, folder / "schema_exchange.exe")
    import closed_placement
    closed_placement.verify(folder, folder / "schema_exchange.exe", CURRENT, run, require)
    remote(folder, folder / "schema_exchange.exe")
    occupied_numbers(folder, folder / "schema_exchange.exe")
