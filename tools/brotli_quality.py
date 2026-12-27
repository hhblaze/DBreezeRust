"""Cross-decode deterministic quality-11 inputs and detect new byte differences.

Run on the release tool. Use --observe to compare an older build or to
audit a new encoder. Cross-decoding and result counts remain mandatory.
"""
from argparse import ArgumentParser
from hashlib import sha256
from random import Random

from brotli_cases import mixed_payloads, run


def payloads():
    data = bytes((i*i//8 ^ i ^ (i >> 8)) & 255 for i in range(1048577))
    for n in (543, 544, 545, 4096, 32768, 65535, 65536, 65537, 131071,
              131072, 131089, 262143, 262144, 262145, 524321, 1048577):
        yield f"periodic-{n}", data[:n]
    for i, block in enumerate(mixed_payloads()):
        yield f"mixed-{i}", block

    def sample(n, mask):
        return r.getrandbits(n*8).to_bytes(n, "little").translate(bytes(i & mask for i in range(256)))

    r = Random(90)
    for mask in (255, 7, 63):
        for n in (530, 544, 600, 800, 1024, 3030, 8192, 33211, 65535, 65536, 65537,
                  81000, 131089, 262144, 262145, 370000):
            yield f"noise-{mask}-{n}", sample(n, mask)
    for n in (262143, 262144, 262145, 1048577, 8388607, 8388608, 8388609):
        yield f"ring-{n}", (bytes(range(251)) * ((n+250)//251))[:n]

    r = Random(12345832)
    english = "brown sky summer fields music old and were yesterday warm wind cold snow table house yellow"
    russian = "База данных незавершенный порт пёс поле абрикос свеча вектор окно дерево зима весна"
    for n in (4096, 65536, 131089, 262145):
        for step in (128, 512, 1024, 4096, 8192):
            segments = (sample(step, r.choice([3, 15, 31, 255, 255])) for _ in range((n+step-1)//step))
            yield f"segments-{n}-{step}", b"".join(segments)[:n]
        for tag, text in (("en", english), ("ru", russian)):
            words = text.split()
            yield f"{tag}-{n}", " ".join(r.choice(words) for _ in range(n//2)).encode("utf-8")[:n]
    for n, mask in ((1048906, 63), (1048576, 15), (1048547, 127)):
        yield f"dense-{n}-{mask}", sample(n, mask)


DICTIONARIES = (
    "amber frost went soaring bald eagle fog night friends other fox living rain brown open",
    "один два шёл спал письмо книга мир всё база портирование дом война тест индексы",
    "夜空 月亮 ☃ 田野 春天 云 秋天 夏天 东 风 数据库 上 下 记录 速度",
    "1234 56789 100 200 abc abcdef abcd 100000 12345678 abcde 100002",
)


def paragraph(group, n, state):
    words = [(word + " ").encode("utf-8") for word in DICTIONARIES[group].split()]
    out = bytearray()
    while len(out) < n:
        state = (1664525 * state + 1013904223) & 0xffffffff
        out.extend(words[(state >> 16) % len(words)])
    return bytes(out[:n])


def history_payloads():
    """Compare mixed binary inputs and texts across the 4 MiB sliding window."""
    for group in range(len(DICTIONARIES)):
        for size in (65536, 262800, 600000, 1049000):
            yield f"lang-{group}-{size}", paragraph(group, size, 1671)
    for n in (1700000, 4200000, 5650000):
        yield f"large-{n}", paragraph(0, n, 84286)
    for n in (30000, 60500, 262145, 299999, 749000):
        rand = Random(851+n)
        for mask in (1, 3, 7, 31, 63, 255):
            table = bytes(i & mask for i in range(256))
            yield f"rand-{n}-{mask}", rand.getrandbits(n*8).to_bytes(n, "little").translate(table)


def boundary_payloads():
    """Input-block transitions, UTF-8 fragments and short one-symbol streams."""
    for i in range(len(DICTIONARIES)):
        for n in (500, 4096, 25000, 65535, 131089, 262143, 262144, 262145, 370000, 524289, 800000):
            yield f"lang-{i}-{n}", paragraph(i, n, 12345)
    for n in (1, 2, 3, 4, 5, 6, 7, 9, 10, 12, 16, 24, 32, 63, 64, 127, 128, 255, 256, 257,
              511, 543, 544, 545, 990, 1001, 1999, 2000, 2001, 4097, 16387, 65537, 262145):
        yield f"same-{n}", b"x" * n
        yield f"rand-{n}", Random(851+n).getrandbits(n*8).to_bytes(n, "little")


def positions(net, rust, payload, observe):
    from struct import pack
    starts = [0, 1, 2, 3, 7, 8, 15, 16, 17, 18, 19, 32, 63, 64, 127,
              128, 255, 256, 257, 511, 512, 1024, 1975]
    requests = [(14, 3, False, pack("<i", n) + payload) for n in starts]
    reference = run(net, requests)
    native = run(rust, requests)
    if any(opened != 1 or not isinstance(data, bytes) for opened, data in reference + native):
        raise SystemExit("SmallestSize failed to read a nonempty cursor")
    for decoder, streams in ((net, native), (rust, reference)):
        plain = run(decoder, [(1, 0, False, data) for _, data in streams])
        if [data for _, data in plain] != [payload[n:] for n in starts]:
            raise SystemExit("SmallestSize cursor cross-decoding failed")
    different = [starts[i] for i in range(len(starts)) if native[i] != reference[i]]
    print(f"Verified {len(starts)} SmallestSize cursor positions, "
          f"{len(starts)-len(different)} byte-identical")
    if different and not observe:
        raise SystemExit(f"Review SmallestSize cursor differences {different}")


def flush_payloads():
    """Uncompressed blocks, split commands, empty trailer and ring wrap."""
    for n in (8150000, 8500000):
        yield f"window-{n}", paragraph(0, n, 84286)
    for n in (8388606, 8388608, 8388610, 8400000, 16777216, 16777713):
        yield f"period-{n}", (bytes(range(251)) * ((n+250)//251))[:n]
    yield "empty", b""
    for mask, n in [(255, 1572992), (31, 2097321), (127, 3400000)]:
        table = bytes(i & mask for i in range(256))
        raw = Random(137+n).getrandbits(n*8).to_bytes(n, "little").translate(table)
        yield f"dense-{n}", raw
        if mask == 255:
            yield "mixed", raw + paragraph(1, 370000, 8981)
            yield "mixed2", raw + (bytes(range(251)) * 28646)[:7190000] + raw[:240000]
    yield "same-big", b"x" * 8900000


def batches(cases):
    limit = 17 << 20
    batch, size = [], 0
    for name, raw in cases:
        if len(raw) > limit:
            raise SystemExit(f"Oversized quality-11 fixture {name}")
        # Keep each long text in its own call under emulation.
        if batch and size + len(raw) > (5 << 20):
            yield batch
            batch, size = [], 0
        batch.append((name, raw))
        size += len(raw)
    if batch:
        yield batch


def compare(oracle, executable, prefix, observe):
    net = ["dotnet", oracle, "brotli-cases"]
    rust = [*prefix, executable]
    for generate, expected, label in [(payloads, 134, "streams"),
                                      (boundary_payloads, 110, "boundary streams"),
                                      (history_payloads, 49, "history streams"),
                                      (flush_payloads, 15, "flush streams")]:
        check_streams(net, rust, generate(), label, expected, observe)


def check_streams(net, rust, cases, label, expected, observe):
    different, seen = set(), set()
    fingerprints = [sha256() for _ in range(3)]
    for batch in batches(cases):
        for name, raw in batch:
            if name in seen:
                raise SystemExit(f"Duplicate quality-11 fixture {name}")
            seen.add(name)
            if name == "periodic-131089":
                positions(net, rust, raw, observe)
        requests = [(0, 3, False, raw) for _, raw in batch]
        clr, native = run(net, requests), run(rust, requests)
        for group in (clr, native):
            if len(group) != len(batch) or any(not isinstance(value, bytes) for _, value in group):
                raise SystemExit("Quality-11 encoding failed")
        left = run(rust, [(1, 0, False, value) for _, value in clr])
        right = run(net, [(1, 0, False, value) for _, value in native])
        for i, (name, raw) in enumerate(batch):
            if left[i][1] != raw or right[i][1] != raw:
                raise SystemExit(f"Quality-11 cross-decoding failed on {name}")
            a, b = clr[i][1], native[i][1]
            for digest, value in zip(fingerprints, (raw, a, b)):
                digest.update(sha256(value).digest())
            if a != b:
                print(f"Different {name} .NET {len(a)} Rust {len(b)}")
                different.add(name)
    if len(seen) != expected:
        raise SystemExit(f"Review quality-11 {label} corpus")
    for name, digest in zip(("input", ".NET", "Rust"), fingerprints):
        print(name, digest.hexdigest())
    print(f"Verified {len(seen)} SmallestSize {label} each way, {len(seen)-len(different)} byte-identical")
    if not observe and different:
        raise SystemExit(f"Review SmallestSize differences {sorted(different)}")


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--observe", action="store_true")
    parser.add_argument("oracle")
    parser.add_argument("executable")
    args, prefix = parser.parse_known_args()
    compare(args.oracle, args.executable, prefix, args.observe)
