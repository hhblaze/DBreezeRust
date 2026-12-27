"""Cross-decode synchronous and asynchronous Brotli arrays, files and streams."""
from collections import defaultdict
from hashlib import sha256
from struct import pack, unpack_from
import subprocess
import sys
from reference_samples import check_groups


def run(cmd, requests):
    req = bytearray(pack("<i", len(requests)))
    for op, level, cancel, value in requests:
        req.extend(pack("<Bi?i",op,level,cancel,-1 if value is None else len(value)))
        req.extend(value or b"")
    # A single multi-megabyte quality-11 stream cannot be split between
    # processes. QEMU may take longer than a native build on this input.
    emulated = any("qemu-aarch64" in str(arg) for arg in cmd)
    payload = subprocess.check_output(cmd, input=req, timeout=3600 if emulated else 600)
    pos = 0
    results = []
    for _ in requests:
        opened, length = unpack_from("<Bi",payload,pos)
        pos += 5
        if length<0:
            results.append((opened,length))
        else:
            results.append((opened,payload[pos:pos+length]))
            pos+=length
    if pos!=len(payload):
        sys.exit("Brotli response length mismatch")
    return results


def mixed_payloads():
    """Reproducible runs of words, zeroes, local copies and literal bytes."""
    from random import Random
    r = Random(74144)

    def raw(n):
        return r.getrandbits(n * 8).to_bytes(n, "little")

    def mixed(n):
        words = [raw(r.randrange(1, 40)) for _ in range(90)]
        buf = bytearray()
        while len(buf) < n:
            value = r.random()
            if value < .4:
                buf.extend(r.choice(words) * r.randint(1, 7))
            elif value < .5:
                buf.extend(bytes(r.randint(1, 2100)))
            elif value < .9 and len(buf) > 2000:
                pos = r.randint(max(len(buf) - 32780, 0), len(buf) - 1000)
                buf.extend(buf[pos:pos + r.randint(1, 950)])
            else:
                buf.extend(raw(r.randrange(1, 200)))
        return bytes(buf[:n])

    for n in (4, 100, 4096, 65537, 131089, 200003):
        yield mixed(n)
        yield raw(n)
        yield bytes(b & 15 for b in raw(n))
        yield (bytes(range(251)) * (n // 251 + 1))[:n]
        yield b"x" * n
    yield b"DBreezeRust implements Brotli via a native Rust library. " * 277
    yield ("Одинаковые данные помогают сравнить реализации." * 377).encode()


def boundary_payload(n):
    v=135790246
    data=bytearray()
    for i in range(n):
        v=(v*1664525+1013904223)&0xffffffff
        data.append((v>>24)&(15 if i//8192%2 else 1))
    return bytes(data)


def file_cases(net, rust, clr, record):
    """Check path precedence, the original and the destination, even on failure."""
    # Source selectors 0..6 stand for a valid path, null, empty, NUL,
    # missing file, missing parent and directory. Target 7 aliases the input.
    matrix = []
    packed = clr[2][1]
    for op in range(16, 20):
        data = b"ABC" if op % 2 == 0 else packed
        options = [(0, False)]
        if op % 2 == 0:
            options.append((4, False))
        if op >= 18:
            options.extend((level, True) for level in range(5 if op == 18 else 1))
        for level, cancel in options:
            for src in range(7):
                for dst in range(8):
                    matrix.append((op, level, cancel, bytes([src, dst]) + data))
    n = len(matrix)
    # Check partial output for incomplete and invalid streams. Trailing
    # bytes after the first complete stream must never reach the result.
    large = clr[5][1]
    for op in (17, 19):
        for dst in (0, 4):
            for data in (b"", b"\xff", b"\xff" * 8, large[:-1], large[:len(large) // 2],
                         packed + b"tail", packed + packed, large):
                matrix.append((op, 0, False, bytes([0, dst]) + data))

    def report(code, data, result):
        return 0, pack("<ii", code, len(data)) + data + pack(
            "<i", -1 if result is None else len(result)) + (result or b"")

    sentinel = bytes(range(1, 6))
    retained = 0
    for i, (req, left, right) in enumerate(zip(matrix, run(net, matrix), run(rust, matrix))):
        op, level, cancel, args = req
        src, dst = args[:2]
        data = args[2:]
        if i < n:
            code = (0, -3, -7, -7, -9, -9, -10)[src]
            if not code and (level == 4 or cancel):
                code = -7 if level == 4 else -8
                if dst == 0:
                    retained += 1
            if not code:
                code = (0, -3, -7, -7, 0, -9, -10, -11)[dst]
            result = None if dst == 4 else sentinel
            if not code:
                result = packed if op % 2 == 0 else b"ABC"
            if left != report(code, data, result) or right != left:
                sys.exit(f"Review Brotli file fixture {i} {op} {level} {cancel} {src} {dst} {left} {right}")
        elif left != right:
            sys.exit(f"Review Brotli decoder file fixture {i} {op} {dst} {left[1][:8]} {right[1][:8]}")
        record((op - 8, level, cancel, bytes([op]) + args), left, right)
    if (n, retained) != (672, 8):
        sys.exit(f"Review Brotli file counts {n} {retained}")
    print(f"Verified {n} Brotli path cases ({retained} existing files preserved on early failure)"
          f" and {len(matrix) - n} decoder file cases")


def compare(oracle, executable, *prefix):
    net = ["dotnet", str(oracle), "brotli-cases"]
    rust = [*prefix, str(executable)]
    groups = defaultdict(list)
    names = ("pack", "unpack", "pack_async", "unpack_async",
             "writer", "reader", "writer_async", "reader_async",
             "save", "load", "save_async", "load_async")
    differences = defaultdict(list)
    def digest(value):
        if isinstance(value, int):
            return pack("<i", value)
        if value is None:
            return pack("<i", -1)
        return pack("<i",len(value)) + sha256(value).digest()

    def record(req,left,right):
        op, level, cancel, data = req
        if left != right:
            differences[names[op]].append((level,cancel,len(data) if data is not None else -1,
                                           tuple(str(i)[:55] for i in left),tuple(str(i)[:55] for i in right)))
            return
        opened,value = left
        groups[names[op]].append(pack("<Bi?B",op,level,cancel,opened)+digest(data)+digest(value))

    arrays = [b"", b"A", b"ABC", "Москва 🌍 Straße".encode(), b"X"*65537,
              bytes((i*i//8 ^ i ^ (i>>8)) & 255 for i in range(131089))]
    encoding = [(op,level,False,s) for op in range(0,12,2) for level in range(4) for s in arrays]
    extra = list(mixed_payloads())
    encoding.extend((0,level,False,s) for level in range(4) for s in extra)
    # Include arrays and MemoryStream (H54 at 1 MiB) and FileStream (H4).
    for n in (4095,65535,65536,65537,131072,131073,262145,524287,1048575,1048576,1048577,2097185):
        data=boundary_payload(n)
        encoding.extend((op,0,False,data) for op in range(0,12,2))
    # Cross the ring boundary, then exercise a skewed literal histogram.
    large = (bytes(range(251)) * 33422)[:(8<<20)+17]
    assert len(large) == (8<<20)+17
    encoding.extend((op,0,False,large) for op in (0,8))
    from random import Random
    noise = Random(1048576).getrandbits(8 << 20).to_bytes(1 << 20,"little")
    encoding.append((0,0,False,bytes(b & 15 for b in noise)))
    # Reproduce the generator position at which f32 changes a split decision.
    r = Random(631)
    for _ in range(13*1024):
        r.getrandbits(8192)
    r.getrandbits(2068*8)
    masks = (3,15,255,31,0,1,63)
    mixed = b"".join(r.getrandbits(65536).to_bytes(8192,"little").translate(
        bytes(x & masks[i%7] for x in range(256))) for i in range(128))
    encoding.append((8,0,False,mixed))
    noise = Random(9203).getrandbits(8*len(large)).to_bytes(len(large),"little")
    dense = noise.translate(bytes(i & 31 for i in range(256)))
    encoding.extend((op,0,False,dense) for op in (0,8))
    # Traverse the same input-block boundary through each of the six
    # entry points. Keep this vocabulary independent of brotli_quality.
    words = "библиотека ключ запись таблица дерево Rust stream key search 数据库 поиск".split()
    rng = Random(87)
    sample = " ".join(rng.choices(words, k=50000)).encode("utf-8")[:262145]
    if len(sample) != 262145:
        sys.exit("Review multilingual Brotli sample")
    encoding.extend((op, 3, False, sample) for op in range(0, 12, 2))
    clr = run(net, encoding)
    native = run(rust, encoding)
    file_positions = [i for i, req in enumerate(encoding) if req[0] in (8, 10)]
    files = [encoding[i] for i in file_positions]
    if run([*rust, "--create"], files) != [native[i] for i in file_positions]:
        sys.exit("Review Brotli File.Create encoding")
    decodes = [(op + 1, 0, False, clr[i][1]) for i, (op, *_) in zip(file_positions, files)]
    for i, (opened, value) in zip(file_positions, run([*rust, "--create"], decodes)):
        if opened or value != encoding[i][3]:
            sys.exit(f"Review Brotli File.Create decoding {i}")
    def paired(rows):
        return [(op+1,0,False,encoded) for (op,_,_,_),(_,encoded) in zip(encoding,rows)]
    a = run(rust,paired(clr))
    b = run(net,paired(native))
    unmatched = []
    for i, req in enumerate(encoding):
        op, level, cancel, data = req
        if isinstance(clr[i][1],int) or isinstance(native[i][1],int):
            sys.exit(f"Review Brotli encoder {i} {op} {level}")
        if a[i][1]!=data or b[i][1]!=data:
            sys.exit(f"Review Brotli cross-decoding {i} {op} {level}")
        if clr[i][1] != native[i][1]:
            unmatched.append((op,level,len(data)))
        # Retain hashes of both compressed representations as well as
        # the cross-decoded payload. Distinct encoders are still readable.
        record(req,(clr[i][0],b[i][1]),(native[i][0],a[i][1]))
        groups[names[op]][-1] += digest(clr[i][1]) + digest(native[i][1])
        record((op+1,level,False,clr[i][1]),b[i],a[i])
    if unmatched:
        sys.exit(f"Review Brotli byte differences {unmatched}")
    print(f"Verified {len(encoding)} Brotli streams each way, {len(encoding)-len(unmatched)} byte-identical")

    # Generic Read and a MemoryStream with a nonzero starting position.
    # A wrapper limits short reads without reporting a seekable input.
    payload = arrays[-1]
    chunks = [(op,level,False,pack("<i",n)+payload)
              for op in (12,13,14,15) for level in range(4)
              for n in ((4096,32767,65536,81920,131072,150000) if op<14 else
                        (0,1,17,65536,len(payload),len(payload)+3))]
    c = run(net,chunks)
    d = run(rust,chunks)
    if any(opened != 1 or not isinstance(value, bytes) for opened, value in c+d):
        sys.exit("Review Brotli cursor stream ownership and output")
    decoded_by_rust = run(rust, [(1,0,False,value) for _,value in c])
    decoded_by_net = run(net, [(1,0,False,value) for _,value in d])
    cursor_differences = []
    for i, ((op,level,cancel,data),left,right) in enumerate(zip(chunks,c,d)):
        position = unpack_from("<i",data)[0]
        original = payload[position:] if op >= 14 else payload
        if decoded_by_rust[i][1] != original or decoded_by_net[i][1] != original:
            sys.exit(f"Review Brotli cursor case {op} {level} {data[:4]}")
        if left != right:
            cursor_differences.append((op,level,position))
        writer = 4+2*(op%2)
        record((writer,level,cancel,bytes([op])+data),
               (left[0],decoded_by_net[i][1]), (right[0],decoded_by_rust[i][1]))
        groups[names[writer]][-1] += digest(left[1]) + digest(right[1])
    if cursor_differences:
        sys.exit(f"Review Brotli cursor byte differences {cursor_differences}")


    queries = []
    for op in range(12):
        queries.append((op,0,False,None))
        if op%2==0:
            for k in (-2147483648,-1,4,255,2147483647):
                queries.extend((op,k,False,s) for s in (None,b"",b"ABC"))
        if op%4>=2:
            queries.extend((op,1,True,s) for s in (None,b"",b"ABC",b"\xff",clr[3][1]))
        if op%2:
            queries.extend((op,0,False,s) for s in (b"",b"\xff",b"\xff"*5,b"ABC",clr[3][1]+b"tail",clr[3][1]+clr[2][1]))
            for i in (3,4,5):
                data = clr[i][1]
                for n in (1,2,3,len(data)//2,len(data)-2,len(data)-1):
                    queries.append((op,0,False,data[:n]))
    for level in range(4):
        for i in (2,3,4):
            encoded = clr[6*level+i][1]
            for end in range(min(128,len(encoded))):
                queries.append((1,0,False,encoded[:end]))
    # A full destination buffer can hide pending output at the end of a fragment.
    samples = [(0,k,False,b"X"*n) for k in range(3)
               for n in (65535,65536,65537,131071,131072,131073,262143,262144,262145,524289)]
    for _,v in run(net,samples):
        for end in (len(v)-1,len(v)-2,len(v)-3,len(v)//2):
            queries.append((1,0,False,v[:end]))
    retained = 0
    left = run(net,queries)
    right = run(rust,queries)
    file_queries = [req for req in queries if req[0] >= 8]
    for req,expected,actual in zip(queries,left,right):
        op,level,cancel,data = req
        if op>=8 and data is not None and (cancel or op%2==0 and level not in range(4)):
            code = -8 if cancel else -7
            if expected!=(0,code) or actual!=(0,code):
                sys.exit(f"Review Brotli file error {op} {cancel} {level} {expected} {actual}")
            retained += 1
        elif actual != expected:
            sys.exit(f"Review Brotli default result for {req[:3]} {len(data or b'')} {str(expected)[:60]} {str(actual)[:60]}")
        record(req,expected,actual)
    if retained!=28:
        sys.exit(f"Review {retained} Brotli file error cases")
    print(f"Verified {retained} early failures preserve existing files in both engines")
    file_cases(net, rust, clr, record)
    print(f"Verified 1.149 file behavior on {len(file_queries)} file queries and 704 path and decoder fixtures")
    counts = {name:len(rows) for name,rows in groups.items()}
    if tuple(counts.get(name) for name in names)!=(184,588,58,67,101,62,106,67,168,137,450,195) and not differences:
        sys.exit(f"Review Brotli group sizes {counts}")
    print(f"Verified {sum(counts.values())} Brotli results in {len(counts)} groups")
    if differences:
        for name,rows in differences.items():
            print(name,len(rows),rows[:5])
        sys.exit("Review Brotli results")
    print(f"Verified {len(chunks)} Brotli stream boundaries and cursor positions, "
          f"{len(chunks) - len(cursor_differences)} byte-identical")
    return check_groups("br", groups, separator=b"")


if __name__ == "__main__":
    compare(*sys.argv[1:])
