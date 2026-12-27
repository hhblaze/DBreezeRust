"""Compare regular and nested mutations, row visibility and late reads."""
from collections import defaultdict
import hashlib
from itertools import product, zip_longest
from pathlib import Path
from random import Random
import subprocess
import sys
from uuid import uuid4


def split_sequences():
    # Key order matters. Include terminal links, prefix collisions,
    # reopened branches, power-of-two growth and big-endian integers.
    yield from (
        "0102 0103",
        "0102 0103 0104",
        "0102 0103 02",
        "01 0102 0103 0201 0202",
        "01 0102 0103 0201 0202 0104",
        "0101 0201 0102 0202 0103 0203",
        "80000001 80000002 80000003",
        "80000001 80000002 80000003 80000100 80000101",
        "0000 0001 00 01 02",
        "0101 0102 01",
        "01 01aa",
        "0100 01",
        "02 01 0101 0102",
        "02 0103 0102 0101",
        "0101 0102 0100 0200 0201 0103 0104 02 0202",
        "80000000 80000100 80000200 80000001 80000101",
        "ffff01 ffff02 ffffffff ffff ffff03",
    )
    rng = Random(50351)
    for t in range(500):
        n = rng.randrange(2, 40)
        width = (2, 3, 4, 8, 32)[t % 5]
        keys = {}
        while len(keys) < n:
            key = bytes(rng.randrange(width) for _ in range(rng.randrange(1, 10)))
            keys[key.hex()] = None
        yield " ".join(keys)
    # A branch can hold more records than the labels of its root node.
    # Exercise both contiguous and alternating top-level labels.
    for n in (257, 258, 512, 1024, 4096, 4097, 5000):
        keys = [i.to_bytes(2, "big") for i in range(n)]
        yield " ".join(key.hex() for key in keys)
        # At 5,000 alternating keys the reserve fixture exceeds the
        # Oracle's 262,144-byte guard for the offset-1 length field.
        if n <= 4097:
            yield " ".join(key[::-1].hex() for key in keys)


def check_restore_lifetimes(lines):
    """Check each known reference outcome independently of the mutation map."""
    fixture_path = Path(__file__).resolve().parents[1] / "tests" / "restore-0111.hex"
    corrupt, stale = fixture_path.read_bytes().splitlines()
    expected = []
    for phase, count, rows, fixture in (
        (b"kept", b"2", b"2=22,4=44", stale),
        (b"before", b"2", b"4=44", corrupt),
        (b"after", b"3", b"2=22,3=33,4=44", None),
    ):
        for finish in (b"commit", b"rollback", b"dispose"):
            expected.append((b" ".join((b"restore-life", phase, finish, count, rows)), fixture))
    if len(lines) != len(expected):
        sys.exit(f"Review restore lifetime sample count {len(lines)}")
    for line, (prefix, fixture) in zip(lines, expected):
        row, _, raw = line.rpartition(b" ")
        if row != prefix or (fixture is not None and raw != fixture):
            sys.exit(f"Review restore lifetime {prefix!r}, got {line!r}")
        if fixture is None and len(bytes.fromhex(raw.decode("ascii"))) != 207:
            sys.exit(f"Review reopened restore control {line!r}")
    print("Verified 9 .NET restore lifetimes including 6 exact damaged files and 3 controls")
    print("KNOWN FAILURE .NET idle close before replacement leaves Count 2 and one reachable row")


def check_slots(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-slots"], timeout=120).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--slots"], timeout=180).splitlines()
    cases = [(append, n) for append in (False, True)
             for n in (0, 1, 2, 3, 4, 5, 8, 9, 16, 17, 32, 33, 64, 65, 128, 129, 255, 256)]
    if len(net) != len(cases) or len(rust) != len(cases):
        sys.exit(f"Review reservation cases {len(net)} {len(rust)}")
    for (append, n), a, b in zip(cases, net, rust):
        if a != b or not a.startswith(f"slots {append} {n} ".encode()):
            sys.exit(f"Review node reservation {append} {n} .NET={len(a)} Rust={len(b)}")
        raw = bytes.fromhex(a.split()[-1].decode("ascii"))
        start = int.from_bytes(raw[2:7], "big")
        length = int.from_bytes(raw[start:start+2], "big")
        slots = n if append else 1 << (max(n, 1)-1).bit_length()
        if (length != 5 + slots*7 or start + length + 2 != len(raw)
                or any(raw[start + 7 + n*7:]) or int.from_bytes(raw[7:15], "big") != max(n, 1)):
            sys.exit(f"Review node length at {start}, {length} bytes for {slots} slots")
    print(f"Verified {len(cases)} complete disk files with 0-256 children and both overwrite modes")


RESTORE_GROUPS = {"restore-parallel":24, "restore-input":26, "main-restore":60, "restore-check":24,
                  "restore-ended":24, "restore-probe":24, "restore-view":48, "write-restore":24,
                  "restore-life":9, "restore-replay":14, "restore-path":10, "restore-reverse":10}
RESTORE_TOTAL = sum(RESTORE_GROUPS.values())
RESTORE_IMAGES = sum(RESTORE_GROUPS[g] for g in ("restore-life", "restore-path", "restore-reverse"))
RESTORE_REGULAR = RESTORE_TOTAL - RESTORE_IMAGES
BRANCH_COUNT = 28
WIDTH_COUNT = 72
LIVE_COUNT = 63
RESTORE_COUNTS = 28


def check_restore_reads(oracle, executable, prefix, net, replay):
    """Cross-read complete images and check the physical order independently."""
    def images(lines):
        return lines[:9] + lines[9+RESTORE_REGULAR:]

    def model(group, mode, flag):
        if group == b"restore-life":
            keys = [f"8000000{i}".encode() for i in range(1, 6)]
            values = [f"800000{i*11:02X}".encode() for i in range(1, 6)]
            order = {b"kept":[2,4], b"before":[4], b"after":[2,3,4]}[mode]
            count, found = (3 if mode == b"after" else 2), order
        else:
            keys = [bytes([i]).rjust(int(mode), b"\0").hex().upper().encode() for i in range(1, 6)]
            values = [f"{i:02X}".encode() for i in range(1, 6)]
            extra = [6] if flag == b"1" else []
            order = ([4,3,5] if group == b"restore-reverse" else [3,4,5]) + extra
            count, found = len(order), [5] + extra
        keys.append(b"C8")
        values.append(b"C8")
        pairs = [b"x"+key+b"=x"+val for key, val in zip(keys, values)]
        hits = [pair if i in found else b"_" for i, pair in enumerate(pairs, 1)]
        return keys, count, hits, [pairs[i-1] for i in order]

    cases = [model(*line.split()[:3]) for line in images(net)]
    return cross_reads(oracle, executable, prefix, images(net), images(replay), cases)


def cross_reads(oracle, executable, prefix, net, replay, cases):
    if len(net) != len(cases) or len(replay) != len(cases):
        sys.exit(f"Review replacement images .NET={len(net)} Rust={len(replay)}")

    def read(command, lines):
        data = b"".join(b" ".join([line.split()[-1], *keys]) + b"\n"
                        for line, (keys, _, _, _) in zip(lines, cases))
        return subprocess.check_output(command, input=data, timeout=120).splitlines()

    clr = read(["dotnet", str(oracle), "mutation-restore-reads"], replay)
    rust = read([*prefix, str(executable), "--restore-reads"], net)
    if len(clr) != len(cases) or len(rust) != len(cases):
        sys.exit(f"Review replacement reads .NET={len(clr)} Rust={len(rust)}")
    for i, (_, count, hits, rows) in enumerate(cases):
        expected = b" ".join((f"restore-read {i} {count}".encode(), b",".join(hits),
                              b",".join(rows), b",".join(reversed(rows)), rows[0], rows[-1]))
        if clr[i] != expected or rust[i] != expected:
            sys.exit(f"Review {expected!r}, .NET {clr[i]!r}, Rust {rust[i]!r}")
    print(f"Verified {len(clr)} cross-reads in each direction including point lookups, both scans, Min, Max and Count")
    return clr


def check_restore_branches(oracle, executable, prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-restore-branches"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--restore-branches"], timeout=360).splitlines()
    # The second branch was populated last. A write visiting branch 10
    # switches the cached suffix, even if the existing value was skipped.
    cached = {"none":20, "read":20, "skip":10, "update":10, "partial":10, "twice":20, "rollback":None}
    edits = [(width, edit, branch) for width in (2, 8) for edit in cached for branch in (10, 20)]
    if len(net) != BRANCH_COUNT or len(rust) != BRANCH_COUNT or len(edits) != BRANCH_COUNT:
        sys.exit(f"Review replacement branches .NET={len(net)} Rust={len(rust)}")
    cases = []
    for a, b, (width, edit, branch) in zip(net, rust, edits):
        labels = [(first,last) for first in (10,20) for last in range(1,6)]
        rows = [(f,k) for f,k in labels if k in (3,4) or (f,k)==(branch,5)]
        found = [(f,k) for f,k in rows if k==5 or f!=branch or branch!=cached[edit]]
        def display(entries):
            return ",".join(f"{f}.{k}={k}" for f,k in entries)
        expected = f"restore-branches {width} {edit} {branch} 5 {display(found)} {display(rows)} "
        if a != b or not a.startswith(expected.encode()):
            sys.exit(f"Review {expected}, .NET {a!r}, Rust {b!r}")
        keys = {(f,k):f"{f:02X}{k:0{(width-1)*2}X}".encode() for f,k in labels}
        pairs = {(f,k):b"x"+key+f"=x{k:02X}".encode() for (f,k), key in keys.items()}
        hits = [pairs[tag] if tag in found else b"_" for tag in labels]
        cases.append((list(keys.values()), 5, hits, [pairs[tag] for tag in rows]))
    print(f"Verified {len(net)} replacement files after two-branch edits and rollback")
    return net, cross_reads(oracle, executable, prefix, net, rust, cases)


def width_cases():
    for depth in (0, 1, 7, 31):
        for before, after in ((0, 5), (5, 0), (2, 6)):
            for reverse in (0, 1):
                for mode in ("once", "same", "next"):
                    yield depth, before, after, reverse, mode


def width_model(depth, before, after, reverse, mode):
    def key(n, suffix):
        raw = bytes(depth) + bytes([n]) + bytes([n+32])*suffix
        return raw.hex().upper().encode()
    # Probe both widths, including the old edge labels and the intermediate
    # file. The physical leaf addresses identify the first two records.
    labels = (10, 20) if reverse else (1, 2)
    keys = [key(n, k) for k in (before, after) for n in (*labels, 3, 4, 5, 9)]
    last = key(5, after)
    row = b"x"+last+b"=x05"
    hits = [row if candidate == last else b"_" for candidate in keys]
    rows = [b"x"+key(n, after)+b"=x"+f"{n:02X}".encode()*(7-after)
            for n in ((4, 3) if reverse else (3, 4))]
    return keys, 3, hits, [row]+rows if reverse else rows+[row]


def check_restore_widths(oracle, executable, prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-restore-widths"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--restore-widths"], timeout=360).splitlines()
    cases = list(width_cases())
    if len(net) != WIDTH_COUNT or len(rust) != WIDTH_COUNT or len(cases) != WIDTH_COUNT:
        sys.exit(f"Review replacement widths .NET={len(net)} Rust={len(rust)}")
    for a, b, (depth, before, after, reverse, mode) in zip(net, rust, cases):
        counts = {"once":"2", "same":"2,2", "next":"2,1,2,2"}[mode]
        expected = f"restore-widths {depth} {before} {after} {reverse} {mode} {counts} "
        if a != b or not a.startswith(expected.encode()):
            sys.exit(f"Review {expected}, .NET {a[:80]!r}, Rust {b[:80]!r}")
    print(f"Verified {len(net)} complete replacement images and counts with different key widths")
    return net, cross_reads(oracle, executable, prefix, net, rust, [width_model(*case) for case in cases])


def check_restore_live(oracle, executable, prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-restore-live"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--restore-live"], timeout=360).splitlines()
    edits = ("update", "insert", "delete", "partial", "clear", "skip", "missing")
    cases = [(name, edit, end) for name in ("other", "t", "donor") for edit in edits
             for end in ("commit", "rollback", "close")]
    if len(net) != LIVE_COUNT or len(rust) != LIVE_COUNT or len(cases) != LIVE_COUNT:
        sys.exit(f"Review pending edits .NET={len(net)} Rust={len(rust)}")
    for a, b, (name, edit, end) in zip(net, rust, cases):
        dirty = edit not in ("skip", "missing")
        count = {"insert":3, "delete":1, "clear":0}.get(edit, 2) if name == "t" else 2
        finish, close, reason = ("-" if end == "close" else "ok"), "ok", "-"
        if name == "donor" and dirty:
            if end == "close":
                close = "TableNotOperableException"
            else:
                finish = "Exception" if end == "commit" else "TableNotOperableException"
                reason = f"TransactionsCoordinator.{end.title()} tablesForTransaction.Count > 1"
        target = f"{count}:" if name == "t" and dirty and end == "commit" else "2:3=33,4=44"
        other = "1:7=77"
        if name == "other" and end == "commit" and dirty:
            other = {"update":"1:7=99", "partial":"1:7=99", "insert":"2:5=55,7=77",
                     "delete":"0:", "clear":"0:"}[edit]
        expected = f"restore-live {name} {edit} {end} {count} {finish} {close} {reason} {target} {other} "
        if a != b or not a.startswith(expected.encode()):
            sys.exit(f"Review {expected}, .NET {a[:110]!r}, Rust {b[:110]!r}")
        data = bytes.fromhex(a.split()[-1].decode("ascii"))
        if int.from_bytes(data[7:15], "big") != int(target.partition(":")[0]):
            sys.exit(f"Review saved count {expected}")
        if (name, edit, end) == ("t", "insert", "commit"):
            root = int.from_bytes(data[2:7], "big")
            # The source record buffer was lost. Edge 5 references the
            # node just written in its place, after the two older leaves.
            if data[root+21:root+23] != bytes([5,1]) or data[root+23:root+28] != data[2:7]:
                sys.exit("Review dangling record after replacement with a pending insert")
    print(f"Verified {len(net)} replacements with pending edits, including commit, rollback and disposal")
    return net


def check_restore_counts(oracle, executable, prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-restore-counts"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--restore-counts"], timeout=360).splitlines()
    expected = []
    for size in (1, 17):
        for edit in ("update", "insert", "delete", "partial", "clear", "skip", "missing"):
            final = 2 if edit in ("skip", "missing") else 1
            overlap = size == 1 and edit in ("update", "partial", "delete", "clear")
            pending = {"insert":3, "delete":1, "clear":0}.get(edit, 2)
            first, retry = ("overlap", 1) if overlap else (str(pending), pending)
            for end in ("rollback", "close"):
                after = final if end == "rollback" else "-"
                expected.append(f"restore-counts {size} {edit} {end} {first} {retry} {after} {final} stale".encode())
    if len(expected) != RESTORE_COUNTS:
        sys.exit("Review replacement count coverage")
    for a, b, line in zip_longest(net, rust, expected):
        if a != line or b != line:
            sys.exit(f"Review {line!r}, .NET {a!r}, Rust {b!r}")
    print(f"Verified {len(expected)} replacement count retries and synchronized reads")
    return net


def restore_blocks(net, regular, oracle, executable, *prefix):
    check_restore_lifetimes(net[:9])
    current = Path(__file__).resolve().parents[1] / ".artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
    expected = subprocess.check_output(["dotnet", str(current), "restore-current"], timeout=180).splitlines()
    if len(expected) != RESTORE_REGULAR:
        sys.exit(f"Review 1.149 restore trace length {len(expected)}")
    for i, (a, b) in enumerate(zip_longest(expected, regular)):
        if a != b:
            sys.exit(f"Review restore {i}, .NET 1.149 {a!r}, Rust {b!r}")
    print(f"Verified {len(expected)} current restore results against 1.149")
    replay = subprocess.check_output([*prefix, str(executable), "--restore-replay"], timeout=360).splitlines()
    for i, (a, b) in enumerate(zip_longest(net, replay)):
        if a != b:
            sys.exit(f"Review restore replay {i}, .NET {a!r}, Rust {b!r}")
    # Preserve the original grouping and digests for the 1.143 API catalog.
    # The additional guards below also require successful post-restore writes.
    differences = {
        b"restore-input d 8 ok True True True":b"restore-input d 8 FileNotFoundException True False True",
        b"missing-donor 0 False":b"missing-donor 1 True",
    }
    for source in range(2):
        for old in range(2):
            for end in range(3):
                label=f"main-restore 0{source}{old}{end} reopen "
                lost="2 _ 22 _ 44 False" if old else "1 _ _ _ 44 False"
                differences[(label+lost).encode()]=(label+"3 _ 22 33 44 False").encode()
    blocks = defaultdict(list)
    blocks["restore-life"] = net[:9]
    paths = net[9+RESTORE_REGULAR:]
    cases = [(group, n, e) for group in ("restore-path", "restore-reverse")
             for n in (1, 2, 4, 8, 32) for e in (0, 1)]
    if len(paths) != len(cases):
        sys.exit(f"Review replacement path count {len(paths)}")
    for line, (group, width, extra) in zip(paths, cases):
        if not line.startswith(f"{group} {width} {extra} ".encode()):
            sys.exit(f"Review {group} {width} {extra}")
        data = bytes.fromhex(line.split()[-1].decode("ascii"))
        addr = int.from_bytes(data[2:7], "big")
        for _ in range(width - 1):
            addr = int.from_bytes(data[addr+9:addr+14], "big")
        if data[addr+7:addr+22:7] != bytes([1, 2, 5]):
            sys.exit(f"Review stale leaf labels {width} {extra}")
        blocks[group].append(line)
    for i, (a, b) in enumerate(zip_longest(net[9:9+RESTORE_REGULAR], regular)):
        if a in differences:
            if differences[a] != b:
                sys.exit(f"Review protected restore {i}, .NET 1.143 {a!r}, Rust {b!r}")
            del differences[a]
            blocks["restore-replay"].append(a)
        else:
            blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name:len(lines) for name, lines in blocks.items()}
    if differences or counts != RESTORE_GROUPS:
        sys.exit(f"Review restore groups {counts}, missing protected cases {differences}")
    print(f"Verified {len(replay)} restore results including {RESTORE_IMAGES} complete files and 14 protected differences")
    blocks["restore-read"] = check_restore_reads(oracle, executable, prefix, net, replay)
    blocks["restore-branches"], blocks["restore-branch-read"] = check_restore_branches(oracle, executable, prefix)
    blocks["restore-widths"], blocks["restore-width-read"] = check_restore_widths(oracle, executable, prefix)
    blocks["restore-live"] = check_restore_live(oracle, executable, prefix)
    blocks["restore-counts"] = check_restore_counts(oracle, executable, prefix)
    return blocks


def restore_states():
    # An internal transfer can coexist with a disjoint transaction.
    # Only an explicit commit publishes that transaction's own edit.
    for exists, peer, finish in product(range(2), range(4), range(3)):
        during = 71 if peer else 70
        saved = 71 if peer == 1 else 70
        yield f"restore-parallel {exists}{peer}{finish} ok {during} {saved} 2 _ 22 33 _"
    disk = ("ArgumentNullException", "ArgumentNullException", "ArgumentNullException",
            "FileNotFoundException", "ArgumentException", "ArgumentNullException",
            "DBreezeException", "ArgumentException", "FileNotFoundException")
    for medium in "mdr":
        for variant, error in enumerate(disk):
            if medium != "d" and variant:
                error = "NotSupportedException"
            exists = variant in (4, 7, 8)
            yield f"restore-input {medium} {variant} {error} {exists} False True"
        if medium == "d":
            yield "missing-donor 1 True"
    # Restore consumes the source file immediately. Rollback or disposal
    # cannot undo the transfer, and a later write must preserve both rows.
    for restart, internal, exists, finish in product(range(2), range(2), range(2), range(3)):
        label = f"{restart}{internal}{exists}{finish}"
        end = "drop" if finish == 2 else "ok"
        yield f"main-restore {label} result ok False True {bool(internal)}"
        yield f"restore-view {label} local 2 _ 22 33 _"
        yield f"restore-check {label} 2"
        yield f"restore-probe {label} ok True"
        yield f"main-restore {label} end {end} True"
        yield f"restore-ended {label} 2 _ 22 33 _"
        yield f"restore-view {label} next 2 _ 22 33 _"
        yield f"write-restore {label} ok True"
        yield f"main-restore {label} reopen 3 _ 22 33 44 False"


def compare_current_restore(oracle, executable, *prefix):
    check_current_reference(oracle)
    check_slots(oracle, executable, *prefix)
    net = subprocess.check_output(["dotnet", str(oracle), "restore-current"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--restore"], timeout=360).splitlines()
    check_current_restore(net, rust)


def check_current_restore(net, rust):
    for i, (expected, a, b) in enumerate(zip_longest(restore_states(), net, rust)):
        if not expected or a != expected.encode() or b != a:
            sys.exit(f"Review restore {i}, expected {expected!r}, .NET {a!r}, Rust {b!r}")
    if len(net) != 268:
        sys.exit(f"Review restore count {len(net)}")
    print("Verified 268 restore states on 1.149 including 24 writes and reopens")


def compare_restore(oracle, executable, *prefix):
    check_slots(oracle, executable, *prefix)
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-restore"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--restore"], timeout=360).splitlines()
    blocks = restore_blocks(net, rust, oracle, executable, *prefix)
    return {name: (str(len(lines)), hashlib.sha256(b"\n".join(lines)).hexdigest())
            for name, lines in blocks.items()}


def check_prefix_chain(line, child, terminal, depth):
    """Decode an archived 1.143 root image. Current SelectDirect rejects this offset."""
    header = line.split()
    fixed = 16*depth + (82 if terminal else 90) + (89 if child else 0)
    units = (fixed + 4096)//65537 + 1
    target = units * 65537
    if len(header) != 7 or header[4] != b"hit" or len(header[5]) != 1+2*units or header[6][:1] != b"x":
        sys.exit(f"Review prefix header {line[:48]!r}")
    raw = bytes.fromhex(header[6][1:].decode("ascii"))
    if len(raw) != units * 65536:
        sys.exit(f"Review prefix value length {len(raw)}")
    start = 9+units
    first = 139 if child else 64
    second = first + 7 + depth + (not terminal) + target - fixed
    address = second + 7 + depth + 1 + 3
    def ptr(n):
        return n.to_bytes(5, "big")
    node = (b"\x00\x0c"+ptr(first) if terminal else b"\x00\x13"+ptr(0)+b"\x01\x01"+ptr(first))
    node += b"\x02\x01"+ptr(second)
    at = address-start
    if raw[at-3:at+len(node)] != b"\x03\x04\x05"+node:
        sys.exit(f"Review deepest node at {address} {line[:32]!r}")
    # The outermost node has only its first nine bytes in the probe.
    # For nested tables the complete child root precedes that node.
    for level in range(depth-1, -1 if child else 0, -1):
        previous = address
        address += len(node)
        label = (level*13+(level >> 10)) & 255
        node = b"\x00\x0c"+ptr(0)+bytes([label,0])+ptr(previous)
        at = address-start
        if raw[at:at+14] != node:
            sys.exit(f"Review node at level {level} {line[:32]!r}")
    if address+len(node) != target or raw[-9:] != b"\x00\x0c"+ptr(0)+(b"\x80\x01" if child else b"\0\0"):
        sys.exit(f"Review root offset {target} {line[:32]!r}")


def compare_prefixes(oracle, executable, *prefix):
    check_current_reference(oracle)
    blocks = defaultdict(list)
    for depth in (4095, 4096, 8192, 32768, 65534):
        net = subprocess.check_output(["dotnet", str(oracle), "mutation-prefixes", str(depth)], timeout=120).splitlines()
        rust = subprocess.check_output([*prefix, str(executable), "--prefixes", str(depth)], timeout=240).splitlines()
        cases = [(group, end, offset) for group in ("main-prefix","child-prefix")
                 for end in (1,0) for offset in (0,2,4,5,6)]
        if len(net) != len(cases) or len(rust) != len(cases):
            sys.exit(f"Review prefix samples {depth}, .NET {len(net)} Rust {len(rust)}")
        for a,b,(group,terminal,offset) in zip(net,rust,cases):
            label = f"{group} {depth} {terminal} {offset} "
            if not a.startswith(label.encode()) or a != b:
                pos = next((i for i,(x,y) in enumerate(zip_longest(a,b)) if x!=y), 0)
                sys.exit(f"Review {label}at {pos}, .NET {a[pos:pos+24]!r} Rust {b[pos:pos+24]!r}")
            if a != label.encode() + b"miss":
                sys.exit(f"Review service offset {a[:80]!r}")
            blocks[group].append(a)
    print("Verified 100 rejected offsets and 40 real links with prefixes up to 65534 bytes")
    return blocks


def compare_removals(oracle, executable, *prefix):
    check_current_reference(oracle)
    blocks = defaultdict(list)
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-runs"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--runs"], timeout=480).splitlines()
    labels = [f"{table}-runs {kind} {count} {offset} ".encode()
              for table in ("main", "child") for kind in ("pairs", "clear")
              for count in (255, 256, 257, 511, 512, 513, 1024, 1025, 2049)
              for offset in (0, 1, 4, 5, 6)]
    if len(net) != len(labels) or len(rust) != len(labels):
        sys.exit(f"Review removal samples .NET {len(net)} Rust {len(rust)}")
    for label, a, b in zip(labels, net, rust):
        if not a.startswith(label) or a != b:
            i = next((i for i, (x, y) in enumerate(zip_longest(a, b)) if x != y), 0)
            sys.exit(f"Review {label!r} byte {i}, .NET {a[i:i+48]!r}, Rust {b[i:i+48]!r}")
        if a != label + b"miss":
            sys.exit(f"Review service offset {a[:80]!r}")
        blocks[label.split()[0].decode("ascii")].append(a)

    # In 1.149 a complete key cannot make a truncated value readable,
    # regardless of reservation, actual write, commit or release.
    cases = []
    for medium in ("m", "d", "r"):
        for kind in ("none", "other", "exact", "mask", "write", "wildwrite"):
            for commit in (False, True):
                for phase in ("before", "reserved", "draft", "finished", "empty", "released"):
                    result = "InvalidOperationException"
                    cases.append(f"main-reservation {medium} {kind} {commit} {phase} {result}".encode())
    for command in (["dotnet", str(oracle), "mutation-reservations"], [*prefix, str(executable), "--reservations"]):
        folder = f".artifacts/direct-reservations-{uuid4().hex}"
        rows = subprocess.check_output([*command, folder], timeout=120).splitlines()
        for expected, line in zip_longest(cases, rows):
            if expected != line:
                sys.exit(f"Review {command[-1]} in {folder}, got {line!r}, expected {expected!r}")
    blocks["main-reservation"] = cases
    print(f"Verified {len(labels)} SelectDirect removal results and {len(cases)} reservation results")
    return blocks


def check_sibling_image(payload, tables, label):
    """Read an archived 1.143 image. New tests use indexed rows and real links."""
    # Offset 1 decodes a protocol-1 record with an empty key. Its value
    # exposes the file from byte 12, including the parent's only edge.
    def require(ok):
        if not ok:
            sys.exit(f"Review sibling directory {label!r}")

    require(payload.startswith(b"hit x x"))
    data = bytes(12) + bytes.fromhex(payload[7:].decode("ascii"))

    def number(at, size):
        require(0 <= at and at + size <= len(data))
        return int.from_bytes(data[at:at+size], "big")

    edge = b"\x00\x0c" + bytes(5) + b"\x80\x01"
    require(data.count(edge) == 1)
    outer = data.index(edge)
    parent = number(outer + 9, 5)
    require(64 <= parent < len(data) and data[parent] in (0, 1) and number(parent + 1, 2) == 4)
    start = parent + (15 if data[parent] else 11)
    high = max(tables)
    require(number(start - 4, 4) == 1 << 31 and number(parent + 3, 4) == (high + 1) * 64)
    if high > 255:
        # A low slot followed by a high slot saves the parent node at
        # 152. Offset 1 therefore declares exactly 152 << 8 bytes even
        # if the file extends past the returned slice.
        end = 350 + 64 * (high - 1)
        require(outer == 152 and start == 181 and len(data) == min(end, 12 + (152 << 8)))
        require(number(start + 2, 5) == end - 28 and number(start + 7, 8) == 1)
        upper = start + high * 64
        require(not any(data[start+64:upper]))
        if upper < len(data):
            require(number(upper + 2, 5) == end - 14 and number(upper + 7, 8) == 1)
        if end > len(data):
            return end - outer, False
    require(start + (high + 1) * 64 <= len(data))
    visited = set()

    def records(at, prefix=b""):
        require(64 <= at < len(data) and at not in visited and len(prefix) < 2)
        visited.add(at)
        length = number(at, 2)
        require(length in (12, 19, 33) and number(at + 2, 5) == 0)
        for offset in range(at + 7, at + length + 2, 7):
            address = number(offset + 2, 5)
            if not address:
                require(number(offset, 2) == 0)
                continue
            path = prefix + data[offset:offset+1]
            if data[offset+1] == 0:
                yield from records(address, path)
            else:
                require(data[offset+1] == 1 and 64 <= address < len(data))
                require(data[address] in (0, 1) and number(address+1, 2) == 2)
                size = number(address+3, 4)
                pos = address + (11 if data[address] else 7)
                capacity = number(address+7, 4) if data[address] else size
                require(size <= capacity and pos+2+capacity <= len(data))
                key = data[pos:pos+2]
                require(key.startswith(path))
                yield key, data[pos+2:pos+2+size]

    for slot in range(high + 1):
        pos = start + slot * 64
        if slot not in tables:
            require(number(pos, 64) == 0)
            continue
        count = len(tables[slot])
        require(number(pos, 2) == 257 and number(pos + 7, 8) == count)
        require(list(records(number(pos + 2, 5))) == sorted(tables[slot].items()))
    return len(data) - outer, True


def check_sibling_links(line, label, owner, offset, rows):
    expected = label + b"miss"
    if offset == 0:
        if owner == "P":
            expected += b" parent"
        else:
            values = [f"x{key.hex().upper()}=x{value.hex().upper()}" for key, value in sorted(rows.items())]
            expected += (" [" + "|".join(values) + "]").encode()
    if line != expected:
        sys.exit(f"Review sibling links {line[:128]!r}, expected {expected[:128]!r}")
    return int(owner == "P") if offset == 0 else 0


def compare_siblings(oracle, executable, *prefix):
    check_current_reference(oracle)
    blocks = defaultdict(list)
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-siblings"], timeout=120).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--siblings"], timeout=120).splitlines()
    plans = {"pair":"AB", "split":"A B", "zigzag":"ABABBA", "again":"AAB",
             "cycles":"AB BA ABAB A B", "grow":"B A", "grow-once":"BA", "expand":"BA AB BAAB A B",
             "three":"ACB BCA CABAC C B A", "steps":"BCA ABC", "later":"B C A ABC"}
    if len(net) != 1605 or len(rust) != len(net):
        sys.exit(f"Review sibling samples .NET {len(net)} Rust {len(rust)}")
    i = parents = 0
    for high in (1, 3, 7, 255, 603, 604, 16384):
        for kind, plan in plans.items():
            if high == 1 and "C" in plan or high > 255 and kind != "grow-once":
                continue
            inserted = ""
            for step, batch in enumerate(plan.split()):
                inserted += batch
                if "A" not in inserted or "B" not in inserted:
                    continue
                for owner in ("PABC" if "C" in plan else "PAB"):
                    group = "main-sibling" if owner == "P" else "child-sibling"
                    for offset in (0, 1, 4, 5, 6):
                        label = f"{group} {high} {kind} {step} {owner} {offset} ".encode()
                        a, b = net[i], rust[i]
                        i += 1
                        if not a.startswith(label) or a != b:
                            j = next((j for j,(x,y) in enumerate(zip_longest(a,b)) if x!=y), 0)
                            sys.exit(f"Review {label!r} byte {j}, .NET {a[j:j+48]!r}, Rust {b[j:j+48]!r}")
                        rows = {bytes([1+n//2, n]): ((1 << 31)+ord(owner)*100+n).to_bytes(4, "big")
                                for n in range(inserted.count(owner))} if not offset else {}
                        parents += check_sibling_links(a, label, owner, offset, rows)
                        blocks[group].append(a)
    if i != len(net) or parents != 97:
        sys.exit(f"Review sibling coverage {i} {parents}")
    print(f"Verified {i} rejected offsets plus {parents} parent links and their sibling rows")
    return blocks


def compare_sibling_edits(oracle, executable, *prefix):
    check_current_reference(oracle)
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-sibling-edits"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--sibling-edits"], timeout=240).splitlines()
    if len(net) != 7020 or len(rust) != len(net):
        sys.exit(f"Review sibling edits .NET {len(net)} Rust {len(rust)}")
    blocks = defaultdict(list)
    # A/B/C choose the slot. The digit chooses the key. x,y,z,s change
    # value length, '-' deletes, '!' clears, '+' disables overwrites.
    plans = {
        "move": "A0 B0|A0x|B0x|B0y A0y|A0s B0s",
        "before": "A0 A0x B0|A0y B0x|A0s B0y",
        "low": "B0 B0x|A0 B0y|A0x",
        "chain": "A0 B0 A0x B0x A0y B0y|B0z A0z",
        "del": "A0 B0 A1 B1|B0- A1-|A0- B1-|A1 B1|B0 A0",
        "one": "A0 B0|A0-|A0|B0-|B0",
        "empty": "A0 A0- B0|A0 B0-|B0",
        "reuse": "B0|B0-|A0 B0|A0- B0-|B0 A0",
        "clear": "A0 B0 A1 B1 B2 A2|A!|B!|B3 A3|A0 B0",
        "both": "A0 B0 A1 B1|B! A! B0 A0|A1 B1",
        "turn": "A0 B0 A0- A0 B0- B0|A0- A0 B0- B0",
        "versions": "A0 B0 A1 B1|A0x B0x|A0- B0-|A0 B0|A! B!|A1 B1",
        "mix": "B0 B1|A0 A1 B0x|A1x B1-|A! B0-|B0 A0 A1 B1",
        "branch": "A0 B0 A1 B1 A2 B2 A3 B3|A0- B1- B2- A3-|B0x A1x|A! B!|A1 B1",
        "triple": "A0 C0 B0|B0x C0x A0x|C0- B! A0-|A0 B0 C0",
        "stages": "B0 B0x|C0 C0x B0-|A0 B0 C!|B0x C0 A!|A1 B1 C1",
        "clash": "A0 A1 B0 C0|C0x A0- B0y|C0- A0 B0-|C1 B1 A!|A0 B0 C0",
        "repeat": "B0 B0|B0 A0|B0 A0",
        "inplace": "A0 B0|B0 A0|A0 B0 A1 B1|B0 A0 B1 A1 B2 A2",
        "alternate": "A0 B0|A0+ B0|A0 B0+|A0+ B0+|A0 B0",
        "flags": "A0+ B0|A1+ B1|A2 B2+|B3+ A3+|A0x B0x",
        "flagremove": "A0 B0 A1 B1|A0-+ B0-|B1-+ A1-+|A0 B0|A!+ B!|A1 B1",
        "flagclear": "A0 B0 A1 B1|A!+ B!+|A1 B1|A! B!|B0+ A0",
        "beforeflag": "B0+|B0+|B1+ A0|A0+ B0x|B0+ A0",
        "flagfirst": "A0 B0|A0+ A1 B0+ B1|A2 A3+ B2+ B3|A0x B0x",
        "flaglast": "A0 B0|A1 A0+ B1 B0+|B0+ B2 A0 A2+|A1 B1",
        "flagthree": "A0 C0 B0|C0+ B0 A0|A0+ C0 B0+|B1 A1 C1+|A!+ C! B!+",
    }
    i = parents = 0
    for high in (1, 3, 7, 255):
        slots = {"A": high, "B": 0, "C": high//2}
        for kind, plan in plans.items():
            if high == 1 and "C" in plan:
                continue
            tables = {}
            for step, batch in enumerate(plan.split("|")):
                for edit in batch.split():
                    edit = edit.rstrip("+")
                    table = tables.setdefault(slots[edit[0]], {})
                    if edit[1] == "!":
                        table.clear()
                        continue
                    n = int(edit[1])
                    key = bytes([1+n//2, n])
                    if edit[-1] == "-":
                        del table[key]
                    else:
                        length = {"x":19,"y":51,"z":89,"s":5}.get(edit[-1], 4)
                        table[key] = bytes([ord(edit[0])+n])*length
                for owner in ("PABC" if "C" in plan else "PAB"):
                    group = "main-sibling-edits" if owner == "P" else "child-sibling-edits"
                    count = 1 if owner == "P" else len(tables.get(slots[owner], {}))
                    for offset in (0, 1, 4, 5, 6):
                        label = f"{group} {high} {kind} {step} {owner} {offset} {count} ".encode()
                        a, b = net[i], rust[i]
                        i += 1
                        if not a.startswith(label) or a != b:
                            j = next((j for j,(x,y) in enumerate(zip_longest(a,b)) if x!=y), 0)
                            sys.exit(f"Review {label!r} byte {j}, .NET {a[j:j+48]!r}, Rust {b[j:j+48]!r}")
                        rows = {} if owner == "P" else tables.get(slots[owner], {})
                        parents += check_sibling_links(a, label, owner, offset, rows)
                        blocks[group].append(a)
    if i != len(net) or parents != 449:
        sys.exit(f"Review sibling edit coverage {i} {parents}")
    print(f"Verified {i} rejected offsets plus {parents} parent links and their edited rows")
    return blocks


def clear_states():
    # Key i occupies bit i-1. Compare ordinary, scoped and forced-fresh
    # reads independently. Bits 16..20 must stay zero (no stale links).
    for medium in "mdra":
        for recreate in range(2):
            yield f"main-clear-null {medium} {recreate} ArgumentNullException".encode()
            for state in range(4):
                seed = int(state > 0)
                visible = 0 if recreate else seed
                before = seed | (2 if state >= 2 else 0)
                # Key 3 is queued in the sorter until commit. Key 5 is
                # inserted directly after the last clear.
                committed = 16 | (4 if state == 3 else 0)
                for repeat in range(2):
                    for finish in range(3):
                        name = f"clear{recreate}{state}{repeat}{finish}"

                        def row(phase, direct, scoped, exists=True):
                            flags = direct | (scoped << 8) | (scoped << 24)
                            return (f"main-clear {medium} {name} {phase} "
                                    f"{bin(direct).count('1')} {flags} {exists}").encode()

                        yield row("before", before, seed, bool(seed))
                        yield row("empty", 0, visible)
                        if repeat:
                            yield row("again", 0, visible)
                        yield row("refill", 16, visible)
                        saved = committed if finish == 0 else visible
                        yield row("done", 16 if finish == 2 else saved, saved)
                        yield row("next", saved, saved)


def check_current_reference(oracle):
    # ReferenceIdentity.Check verifies the assembly against the embedded hash.
    identity = subprocess.check_output(["dotnet", str(oracle), "reference"], timeout=30)
    version, _, build = identity.split()
    if (version, build) != (b"1.149.2026.1227", b"release"):
        sys.exit(f"Review mutation reference {identity!r}")


def compare_clear(oracle, executable, *prefix):
    check_current_reference(oracle)
    net = subprocess.check_output(["dotnet", str(oracle), "clear-only"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable), "--clear"], timeout=180).splitlines()
    states = 0
    for i, (expected, a, b) in enumerate(zip_longest(clear_states(), net, rust)):
        if expected != a or expected != b:
            sys.exit(f"Review clear {i}, expected {expected!r}, .NET {a!r}, Rust {b!r}")
        states += expected.startswith(b"main-clear ")
    if (len(net), states) != (1064, 1056):
        sys.exit(f"Review clear counts {len(net)} {states}")
    print(f"Verified {states} clear states, {states * 5} scoped reads and 8 null names on 1.149")


def compare(oracle, executable, *prefix):
    check_current_reference(oracle)
    check_slots(oracle, executable, *prefix)
    folder=f".artifacts/mutation-links-{uuid4().hex}"
    splits = list(split_sequences())
    assert len(splits) == 530  # Index 999 is reserved for the single-key control.
    Path(folder+"-splits.txt").write_text("\n".join(splits)+"\n", encoding="ascii")
    expected={"handle":144,"main-root":40,"main-history":4320,"main-clear":792,"main-clear-null":6,
              "restore-input":27, "missing-donor":1, "main-restore":72,
              "restore-check":24, "restore-ended":24, "restore-probe":24,
              "restore-view":48, "write-restore":24, "restore-parallel":24}
    expected["main-reservation"] = 216
    expected.update({"main-sibling":485, "child-sibling":1120})
    expected.update({"main-sibling-edits":2245, "child-sibling-edits":4775})
    for table in ("main","child"):
        expected[f"{table}-runs"]=90
        expected[f"{table}-prefix"]=50
        for suffix, n in {"memory":334 + 13*len(splits),"interior":370,"header":312,"end":960,"link":471,"bounds":66,"point":528,"timing":6,
                          "rename0":384,"rename1":384,"rename2":384,
                          "remove0":48,"remove1":48,"remove2":48,
                          "add0":288,"add1":288,"add2":288,"add3":576}.items():
            expected[f"{table}-{suffix}"]=n
    small = sum(len(line.split())<=256 for line in splits)
    # Three small histories, ten mutation histories at every size and four
    # single-record controls, each with offsets 0, 1, 4, 5 and 6.
    # Six large records use offset 2 instead of 1 after an exact check
    # of the root address in the .NET probe.
    history = 5 * (3 * small + 10 * len(splits) + 4 + 6)
    expected["main-memory"] += history + 5*11
    expected["child-memory"] += history
    net = subprocess.check_output(["dotnet", str(oracle), "mutation-cases", folder], timeout=420).splitlines()
    emulated = any("qemu-aarch64" in str(arg) for arg in prefix)
    rust = subprocess.check_output([*prefix, str(executable), folder],
                                   timeout=1800 if emulated else 480).splitlines()
    check_current_restore(net[:268], rust[:268])
    blocks = defaultdict(list)
    compare_clear(oracle, executable, *prefix)
    blocks.update(compare_prefixes(oracle, executable, *prefix))
    blocks.update(compare_removals(oracle, executable, *prefix))
    blocks.update(compare_siblings(oracle, executable, *prefix))
    blocks.update(compare_sibling_edits(oracle, executable, *prefix))
    for i, (a, b) in enumerate(zip_longest(net, rust)):
        if a != b:
            sys.exit(f"Review mutation sample {i}, .NET {a!r}, Rust {b!r}")
        blocks[a.split(None, 1)[0].decode("ascii")].append(a)
    counts = {name: len(records) for name, records in blocks.items()}
    if expected != counts:
        sys.exit(f"Review mutation observations {counts}")
    print(f"Verified {sum(counts.values())} mutation samples across {len(counts)} blocks")
    return {name: (str(len(records)), hashlib.sha256(b"\n".join(records)).hexdigest())
            for name, records in blocks.items()}


def compare_long_batches(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", oracle, "mutation-batches"], timeout=120).splitlines()
    rust = subprocess.check_output([*prefix, executable, "long-batches"], timeout=480).splitlines()
    if len(net) != 1290 or len(rust) != len(net):
        sys.exit(f"Expected 1090 root offsets and 200 real links, got .NET {len(net)} and Rust {len(rust)}")
    links = 0
    for line in net:
        name, count, label, status, *parts = line.split()
        if label in (b"first", b"last"):
            links += 1
            index = 0 if label == b"first" else int(count) - 1
            value = (bytes([65 + index % 26]) * (1 + index % 7)
                     if b"varied" in name else bytes([1, 2, 3, 4]))
            if status != b"hit" or parts != [f"x{index:04X}".encode(), b"x" + value.hex().upper().encode()]:
                sys.exit(f"Invalid record returned by SelectDirect: {line!r}")
        elif label not in (b"0", b"1", b"4", b"5", b"6") or status != b"miss" or parts:
            sys.exit(f"Unexpected result at a service offset: {line!r}")
    if links != 200:
        sys.exit(f"Expected 200 inserted links, got {links}")
    for a, b in zip(net, rust):
        if a != b:
            label = b" ".join(a.split(b" ", 3)[:3])
            i = next((i for i, (x, y) in enumerate(zip_longest(a, b)) if x != y), 0)
            sys.exit(f"Review {label!r} byte {i}, .NET {a[i:i+48]!r}, Rust {b[i:i+48]!r}")
    digest = hashlib.sha256(b"\n".join(net)).hexdigest()
    if digest != "7c9e6308f75396c461393af58e4fecdb826e274909ede359e2f55924a1bcc063":
        sys.exit(f"Review MEMORY batch reference {digest}")
    print(f"Verified {len(net)} SelectDirect results for batches, slots and parents, SHA-256 {digest}")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--clear"]:
        compare_clear(*sys.argv[2:])
    elif sys.argv[1:2] == ["--long-batches"]:
        compare_long_batches(*sys.argv[2:])
    elif sys.argv[1:2] in (["--restore"], ["--restore-current"]):
        compare_current_restore(*sys.argv[2:])
    elif sys.argv[1:2] == ["--restore-history"]:
        for key, (count, digest) in compare_restore(*sys.argv[2:]).items():
            print(key, count, digest)
    elif sys.argv[1:2] == ["--siblings"]:
        blocks = compare_siblings(*sys.argv[2:])
        blocks.update(compare_sibling_edits(*sys.argv[2:]))
        for key, lines in blocks.items():
            print(key, len(lines), hashlib.sha256(b"\n".join(lines)).hexdigest())
    elif sys.argv[1:2] == ["--runs"]:
        for key, lines in compare_removals(*sys.argv[2:]).items():
            print(key, len(lines), hashlib.sha256(b"\n".join(lines)).hexdigest())
    elif sys.argv[1:2] == ["--prefixes"]:
        blocks = compare_prefixes(*sys.argv[2:])
        for key, lines in blocks.items():
            print(key, len(lines), hashlib.sha256(b"\n".join(lines)).hexdigest())
    else:
        compare(*sys.argv[1:])
