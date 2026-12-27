"""Generate IRemoteInstanceCommander calls and compare packets, exceptions and state."""
from collections import defaultdict
from itertools import product, zip_longest
import hashlib
import struct
import subprocess
import sys

import reference_samples


def cases():
    def case(op, opened, reply, pos=3, buf="00AA80FF44", offset=1, count=3, flush=0, name="same"):
        return f"{op} {opened} {reply} {pos} {buf} {offset} {count} {flush} {name}"
    limits = -(1 << 63), (1 << 63)-1
    errors = ["null", "-", "io", "FF", "FF00", "00", "02", "0201", "0101"]
    header = struct.pack("<BQqqq", 1, (1 << 64)-7, 7, 6, 5)
    for opened, name, reply in product([0, 1, 2], ["null", "same", "other", "empty", "utf8", "high", "low", "replacement", "pair"],
                                       errors + ["01", header[:-1].hex(), header.hex(), (header+b"!").hex(),
                                                 struct.pack("<BQqqq", 1, 0, *limits, -1).hex()]):
        yield case("open", opened, reply, name=name)
    for op, opened, reply in product(["close", "delete", "flush0", "flush1", "recreate"], [0, 1], errors+["01"]):
        yield case(op, opened, reply)
    for file in range(3):
        for write in [False, True]:
            op = ("write" if write else "read")+str(file)
            success = "010100000000000000" if write else "01556677"
            for opened, pos, (buf, offset, count) in product([0, 1], [*limits, -1, 0, 7, limits[1]-3, limits[1]-1], [
                    ("null", 0, 0), ("null", -1, -1), ("-", 0, 0), ("-", 0, 1),
                    ("01", -1, 0), ("01", 0, -1), ("01", 1, 0), ("01", 1, 1),
                    ("0102", (1 << 31)-1, 1), ("01", 0, (1 << 31)-1), ("01", -(1 << 31), 0),
                    ("0102", 0, 1), ("00AA80FF44", 1, 3)]):
                yield case(op, opened, success, pos, buf, offset, count)
            replies = (["01"+struct.pack("<q", n).hex() for n in [*limits, -1, 0, 1, 6, 7]]
                       + [success+"FF", success[:-2], "01"]) if write else ["01", "010011", success, success+"FF"]
            for pos, reply, count, flush in product([0, 1 << 40, limits[1]-1, limits[1]],
                                                   errors + replies, [0, 1, 3, 4], [0, 1] if write else [0]):
                yield case(op, 1, reply, pos, count=count, flush=flush)


def server_cases():
    def packet(command, ident, body=b""):
        return struct.pack("<BBQ", 1, command, ident)+body
    def open_name(text):
        name=text.encode("utf8")
        return struct.pack("<BBi", 1, 1, len(name))+name
    def write(k, ident, pos, flush, data):
        return packet(4+k,ident,struct.pack("<qB",pos,flush)+data)
    def read(k, ident, pos, count):
        return packet(7+k,ident,struct.pack("<qi",pos,count))
    def frame(group, body):
        return "server-"+group+" "+((body.hex() or "-") if isinstance(body,bytes) else body)

    for body in ["defaults", "exists", "null", b"", b"\x01", b"\x01\x00", b"\x01\x01", open_name(""), "exists"]:
        yield frame("init",body)
    first="tenant/каталог/猫🗃.table"
    second="tenant/log"
    for body in [open_name(first), "exists", open_name(first),open_name(second),open_name("tenant/./log")]:
        yield frame("open",body)
    for k in range(3):
        for ident in (1,2):
            for i,(p,n) in enumerate([(0,3),(4,7),(17,0),(2,5),(21,1),(0,32),(13,22)]):
                data=bytes((17*j+13*i+ident+89*k)&255 for j in range(n))
                yield frame("write",write(k,ident,p,i%2,data))
                for start,count in product([0,1,2,4,10,17,31,34,35,36,255,(1<<63)-1],[0,1,3,7,32,100]):
                    yield frame("read",read(k,ident,start,count))
            yield frame("read",read(k,ident,0,64*1024*1024))
            yield frame("read",read(k,ident,0,64*1024*1024+1))
        for body in [write(k,1,-1,0,b""),write(k,1,0,2,b"abc"),read(k,1,-1,0),read(k,1,0,-1),
                     write(k,1,0,0,b"")[:-1],read(k,1,0,1)[:-1],read(k,1,0,1)+b"x"]:
            yield frame("bounds",body)
    for ident in (1,2):
        for cmd in (10,11,12):
            yield frame("flush",packet(cmd,ident))
            for k in range(3):
                yield frame("flush",read(k,ident,0,128))
    # Both tables have two owners. The second release closes the first.
    for body in [open_name(first),packet(2,1),packet(2,1),read(0,1,0,100),packet(2,1),
                 read(0,1,0,1),packet(2,1),open_name(first),open_name(first),
                 packet(3,2),packet(2,2),read(0,2,0,1),open_name(second)]:
        yield frame("owners",body)
    for cmd in range(2,13):
        for ident in (0,1,2,5,(1<<64)-1):
            body=read(cmd-7,ident,0,1) if cmd in (7,8,9) else packet(cmd,ident)
            yield frame("released",body)
    for body in [write(0,4,0,1,b"abcdef"),open_name(second+"/nested"),open_name("tenant/archive"),
                 write(0,6,0,0,b"new"),read(0,6,0,3),packet(2,6)]:
        yield frame("reopen",body)
    for body in ["dispose","files","dispose","null",open_name(first),packet(2,3),packet(3,4),
                 read(0,3,0,3),write(0,4,0,0,b"xyz"),packet(10,4),"files"]:
        yield frame("dispose",body)


def recovery_cases():
    """A fresh handler. Commands 13/14 must not create an absent participant."""
    name = "tenant/журнал/α"
    encoded = name.encode("utf8")

    def named(command):
        return struct.pack("<BBi", 1, command, len(encoded)) + encoded

    def request(command, ident):
        return struct.pack("<BBQ", 1, command, ident)

    def opened(ident, length):
        return struct.pack("<BQqqq", 1, ident, length, 0, 0)

    def length(n):
        return struct.pack("<Bq", 1, n)

    check, existing = named(13), named(14)
    fail = b"\xff"
    ok = b"\x01"
    root = bytes(range(64))
    yield "exists", b"\x00"
    yield b"\x01\x0d", b"\x01\x0d"
    for command in (check, existing):
        for malformed in (command[:5], command[:-1], command + b"\x00", command[:-1] + fail):
            yield malformed, fail
    yield check, length(-1)
    yield existing, fail
    yield check, length(-1)
    yield "exists", b"\x00"
    # The first failed OpenExisting took ID 1. Checking never allocates one.
    yield named(1), opened(2, 0)
    yield check, length(0)
    yield existing, fail
    yield request(4, 2) + struct.pack("<qB", 0, 1) + root[:63], length(63)
    yield check, length(63)
    yield existing, fail
    yield request(2, 2), ok
    yield request(7, 2) + struct.pack("<qi", 0, 1), fail
    yield check, length(63)
    yield existing, fail
    yield named(1), opened(4, 63)
    yield request(4, 4) + struct.pack("<qB", 63, 1) + root[63:], length(64)
    yield check, length(64)
    yield existing, opened(4, 64)
    yield request(2, 4), ok
    yield request(7, 4) + struct.pack("<qi", 0, 65), ok + root
    yield request(2, 4), ok
    yield request(2, 4), fail
    yield check, length(64)
    yield existing, opened(5, 64)
    yield request(7, 5) + struct.pack("<qi", 0, 64), ok + root
    yield request(2, 5), ok
    yield "dispose", b""
    yield b"\x01\x0d", fail
    yield check, fail
    yield existing, fail
    yield "files", f"{name}={root.hex().upper()}\n{name}.rhp=\n{name}.rol=".encode("utf8")


def compare_recovery(oracle, executable, *prefix):
    rows = []
    expected = []
    for request, reply in recovery_cases():
        body = request.hex() if isinstance(request, bytes) else request
        rows.append(f"server-recovery {body}".encode("ascii"))
        expected.append(b"server " + reply.hex().upper().encode("ascii"))
    calls = b"\n".join(rows) + b"\n"
    for args in (["dotnet", str(oracle), "commander-cases"], [*prefix, str(executable)]):
        observed = subprocess.check_output(args, input=calls, timeout=60).splitlines()
        for i, (row, want, got) in enumerate(zip_longest(rows, expected, observed)):
            if want != got:
                sys.exit(f"Review recovery packet {i} {row}, {args[0]} {got!r} expected {want!r}")
    return [row + b" " + reply for row, reply in zip(rows, expected)]


def compare(oracle, executable, *prefix):
    rows = list(cases())+list(server_cases())
    calls = ("\n".join(rows)+"\n").encode("ascii")
    net = subprocess.check_output(["dotnet", str(oracle), "commander-cases"], input=calls, timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], input=calls, timeout=240).splitlines()
    blocks = defaultdict(list)
    for i, (row, a, b) in enumerate(zip_longest(rows, net, rust)):
        if a != b or a is None or row is None:
            sys.exit(f"Review commander sample {i} {row}, .NET {a!r}, Rust {b!r}")
        if row.startswith("server-"):
            if not a.startswith(b"server "):
                sys.exit(f"Review handler response {i} {a!r}")
            payload=bytes.fromhex(a[7:].decode("ascii"))
            if row=="server-dispose files":
                files=dict(line.split("=",1) for line in payload.decode("utf8").splitlines())
                expected={"tenant/log":"616263646566","tenant/archive":"6E6577","tenant/каталог/猫🗃.table.rol":""}
                if len(files)!=9 or any(files.get(k)!=v for k,v in expected.items()):
                    sys.exit(f"Review released handler files {files}")
            if row.startswith("server-write ") and len(payload)!=9:
                sys.exit(f"Review server write {i} {a!r}")
            if row.startswith(("server-bounds ", "server-released ")) and payload!=b"\xff":
                sys.exit(f"Review handler rejection {i} {a!r}")
        blocks[row.split()[0]].append(row.encode("ascii")+b" "+a)
    server={name:blocks.pop(name) for name in list(blocks) if name.startswith("server-")}
    counts={name:len(lines) for name,lines in server.items()}
    if len(blocks)!=12 or sum(map(len,blocks.values()))!=4018:
        sys.exit(f"Review commander command/sample counts {len(blocks)} {len(rows)}")
    if counts!={"server-init":9,"server-open":5,"server-write":42,"server-read":3036,
                "server-bounds":21,"server-flush":24,"server-owners":13,
                "server-released":55,"server-reopen":6,"server-dispose":11}:
        sys.exit(f"Review handler counts {counts}")
    # File access after disposal must succeed. Both listings are identical.
    if server["server-dispose"][1]!=server["server-dispose"][-1]:
        sys.exit("Handler files changed after disposal")
    print(f"Verified 4018 commander samples across {len(blocks)} commands")
    print(f"Verified {sum(counts.values())} handler samples across {len(server)} groups")
    evidence = reference_samples.check_groups("commander", {**blocks, **server})
    recovery = compare_recovery(oracle, executable, *prefix)
    if len(recovery) != 41:
        sys.exit(f"Review recovery packet count {len(recovery)}")
    digest = str(len(recovery)), hashlib.sha256(b"\n".join(recovery)).hexdigest()
    print(f"Verified {len(recovery)} recovery samples against independent packet and file expectations")
    return ({k: evidence[k] for k in blocks},
            {**{k: evidence[k] for k in server}, "server-recovery": digest})


if __name__ == "__main__":
    import api_evidence
    client, server = compare(*sys.argv[1:])
    api_evidence.check("commander", {**client, **server})
