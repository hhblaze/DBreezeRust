"""Cross-decode public GZip calls and check CLR truncation and error boundaries."""
from collections import defaultdict
from hashlib import sha256
from struct import pack, unpack_from
import subprocess
import sys
import zlib
from reference_samples import check_groups


def run(cmd, inflate, samples):
    req = bytearray(pack("<i", len(samples)))
    for data in samples:
        req.extend(pack("<?i", inflate, -1 if data is None else len(data)))
        req.extend(data or b"")
    payload = subprocess.check_output(cmd, input=req, timeout=360)
    pos = 0
    results = []
    for _ in samples:
        n, = unpack_from("<i", payload, pos)
        pos += 4
        if n < 0:
            results.append(n)
        else:
            results.append(payload[pos:pos+n])
            pos += n
    if pos != len(payload):
        sys.exit("GZip response length mismatch")
    return results


def patterns():
    data = bytearray()
    seed = 7981
    for _ in range(200003):
        seed = (seed * 1664525 + 1013904223) & 0xFFFFFFFF
        data.append(seed >> 24)
    result = [None, b"", b"ABC", "GZip Москва 🌍".encode()]
    for size in (1, 2, 3, 10, 255, 256, 257, 258, 259, 260, 4095, 8191, 8192, 8193,
                 16383, 16384, 16385, 32767, 32768, 32769, 65535, 65536, 65537, 99999,
                 100000, 100001, 200003):
        result.extend((bytes(data[:size]), bytes(size), (bytes(range(251)) * (size // 251 + 1))[:size]))
    return result


def boundaries():
    # Keep every position in the deterministic sequence. The 5/6-bit
    # alphabets include CRC32C collisions at a block restart.
    import random
    r = random.Random(44)
    for mask in (1, 3, 7, 15, 31, 63, 127, 255):
        for size in (123, 129, 130, 131, 259, 260, 261, 262, 263, 512, 1025,
                     4096, 16800, 32768, 65273, 65274, 65536, 70000, 122900, 280000):
            raw = r.getrandbits(size * 8).to_bytes(size, "little")
            yield bytes(b & mask for b in raw)
    for step in (2, 3, 4, 5, 7, 8, 9, 10, 11, 17, 23, 29, 30, 31, 32, 63, 64, 127,
                 128, 129, 130, 131, 210, 239, 250, 251, 252, 253, 254, 255, 256):
        yield (bytes(range(step)) * (140000 // step + 1))[:140000]
    for shift in range(1, 6):
        raw = r.getrandbits(99000 * 8).to_bytes(99000, "little")
        yield bytes((v & 7) << shift for v in raw)
    # Large, very compressible blocks can end before the output buffer fills.
    yield bytes(5_000_000)
    yield b"ABC" * 2_000_000


def compare(oracle, executable, *prefix):
    net = ["dotnet", str(oracle), "gzip-cases"]
    rust = [*prefix, str(executable)]
    groups = defaultdict(list)

    def record(group, key, value):
        raw = pack("<i", value) if isinstance(value, int) else pack("<i", len(value))+value
        groups[group].append(sha256(pack("<i",len(key))+key+raw).digest())

    inputs = patterns()
    original = len(inputs)
    inputs.extend(boundaries())
    clr = run(net, False, inputs)
    native = run(rust, False, inputs)
    if clr[0] != -2 or native[0] != -2:
        sys.exit("Missing CLR null check in GZip_Compress")
    record("pack", b"null", -2)
    a = run(rust, True, clr[1:])
    b = run(net, True, native[1:])
    unmatched = []
    for i, plain in enumerate(inputs[1:]):
        if a[i] != (plain or -1) or b[i] != (plain or -1):
            sys.exit(f"Review cross-engine GZip decode {i}")
        if clr[i+1][:10] != native[i+1][:10] or clr[i+1][-8:] != native[i+1][-8:]:
            sys.exit(f"Review GZip header, CRC and size {i}")
        if clr[i+1] != native[i+1]:
            unmatched.append((i,len(plain),len(clr[i+1]),len(native[i+1])))
        record("pack", plain, native[i+1])
        record("decode", clr[i+1], a[i])
    if unmatched:
        sys.exit(f"Review GZip bytes {unmatched[:5]}")
    clr = clr[:original]
    print(f"Verified {len(a)} GZip exchanges each way, {len(a)-len(unmatched)} byte-identical streams")
    member = clr[2]
    special = bytearray(member[:10])
    special[3] = 4 | 8 | 16 | 2
    special.extend(b"\x03\x00XYZname\x00comment\x00")
    special.extend(pack("<H", zlib.crc32(special) & 65535))
    special.extend(member[10:])
    samples = [("null",None)]
    for item in (member, clr[3], special, member+special, clr[1]+member+clr[1], clr[4+3*8]):
        samples.extend(("short",item[:end]) for end in range(len(item)+1))
    for item in (member,special):
        for i in range(len(item)):
            for mask in (1, 32, 128, 255):
                bad = bytearray(item)
                bad[i] ^= mask
                samples.append(("corrupt",bad))
    for x in range(256):
        samples.extend((("header",bytes([x])),("header",bytes([x,139])),
                        ("header",bytes([31,x])),("tail",member+bytes([31,x,0])),
                        ("tail",member+bytes([x,139,8]))))
    for first in (b"", member, bytes(special), clr[-2]):
        for extra in (b"",member,b"\x00",b"\x1f",b"abc",b"\x1f\x8b\x00",bytes(special),clr[-2]):
            samples.append(("members",first+extra))
    data = [v for _,v in samples]
    left = run(net, True, data)
    right = run(rust, True, data)
    errors = defaultdict(list)
    for i, (name,item) in enumerate(samples):
        if left[i] != right[i]:
            errors[name].append((i,(item or b"")[:36].hex(),str(left[i])[:30],str(right[i])[:30]))
        else:
            record(name, item or b"", left[i])
    if errors:
        sys.exit(f"Review GZip responses {[(name,len(rows),rows[:3]) for name,rows in errors.items()]}")
    counts = {name:len(rows) for name,rows in groups.items()}
    if counts != {"pack":283, "decode":282, "null":1, "short":526, "corrupt":264,
                  "header":768, "tail":512, "members":32}:
        sys.exit(f"Review GZip coverage {counts}")
    index = samples.index(("short", member[:-10]))
    if left[index] != -4:
        sys.exit("Review CLR incomplete member behavior")
    print(f"Verified {sum(counts.values())} GZip samples across {len(counts)} blocks")
    print("PASS 1.149 rejects a truncated GZip member even after decoding a prefix")
    return check_groups("gzip", groups, separator=b"")


def compare_resets(oracle, executable):
    """Reuse the same decoder after corrupt data and optional header fields."""
    import random
    rng = random.Random(492160)
    total = 0
    for trial in range(32):
        batch = []
        intact = []
        for n in (0, 1, 7, 9, 512, 8191, 8192, 8193, 32769, 65537):
            if n and trial % 2:
                raw = rng.getrandbits(n * 8).to_bytes(n, "little")
            else:
                raw = (b"AABBC" * (n // 5 + 1))[:n]
            encoder = zlib.compressobj(5, zlib.DEFLATED, 31)
            plain = encoder.compress(raw) + encoder.flush()
            header = plain[:3] + b"\x0a" + plain[4:10] + b"test\0"  # FNAME + FHCRC
            named = header + pack("<H", zlib.crc32(header) & 65535) + plain[10:]
            for member in (plain, named):
                batch.extend(member[:-cut] for cut in (1, 5, 8, 11))
                for pos in (-8, -4, 10, rng.randrange(len(member))):
                    damaged = bytearray(member)
                    damaged[pos] ^= 1
                    batch.append(damaged)
            batch.extend((plain + named, plain + named[:-3], named + plain,
                          plain + named + plain, named * 2, plain * 2 + named,
                          (named + plain) * 2, named + b"\x1f", plain + b"\x1f\x8b",
                          plain + b"ok", plain, named))
            intact.extend(((len(batch) - 2, raw), (len(batch) - 1, raw)))
        expected = run(["dotnet", str(oracle), "gzip-cases"], True, batch)
        actual = run([str(executable)], True, batch)
        for i, raw in intact:
            if expected[i] != (raw or -1):
                sys.exit(f"Review intact GZip data after reset {trial}/{i}")
        for i, (left, right) in enumerate(zip(expected, actual)):
            if left != right:
                sys.exit(f"GZip reset mismatch at {trial}/{i} ({len(batch[i])} bytes)")
        total += len(batch)
    print(f"PASS {total} mixed, incomplete and complete GZip streams compared to 1.149")


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[3] == "--resets":
        compare_resets(*sys.argv[1:3])
    else:
        compare(*sys.argv[1:])
