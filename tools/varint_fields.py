"""Cross-check public Biser varints against the DLL and Python integers."""
import hashlib
from pathlib import Path
import runpy
import sys

MASK = 2**64 - 1
LIMITS = [-2**31,-1,0,1,6,7,8,14,28,32,56,62,63,64,69,70,127,128,2**31-1]


def edges():
    for k in range(64):
        x = 2**k
        yield from [x-1, x, x+1, MASK-x, MASK+1-x]


def inputs():
    for x in range(65536):
        yield x
        yield MASK-x
    yield from edges()
    state = 17
    for _ in range(32768):
        state = (state*6364136223846793005+1442695040888963407) & MASK
        yield state


def varint(x):
    out = bytearray()
    while x >= 128:
        x, digit = divmod(x,128)
        out.append(digit+128)
    out.append(x)
    return out


def read(data, limit):
    if data is None:
        return -1
    value = 0
    for i, b in enumerate(data):
        if 7*i > limit or (i == 9 and b > 1):
            return -2
        value |= (b & 127) << (7*i)
        if b < 128:
            return value.to_bytes(8, "little")
    return -3


def expected(group):
    def i64(n):
        return (n & MASK).to_bytes(8, "little")

    for n in inputs():
        zig = 2*n if n < 2**63 else 2*(MASK-n)+1
        if group == "unsigned":
            yield varint(n)
        elif group == "signed":
            yield varint(zig)
        elif group == "unzig":
            yield i64(n//2 if n%2==0 else -(n+1)//2)
        elif group == "zig":
            yield i64(zig)
        else:
            yield i64(n)
    if group == "zig":
        for n in edges():
            signed = n if n < 2**63 else n - 2**64
            for width in [-2**31,*range(-65,66),2**31-1]:
                yield i64((signed*2) ^ (signed // 2**((width-1)%64)))
    if group == "target":
        for width in [1,2]:
            for n in range(256**width):
                yield read(n.to_bytes(width,"little"),64)
        for limit in LIMITS:
            yield read(None,limit)
            yield read([],limit)
            for n in range(21):
                for fill in [128,255]:
                    data = [fill]*n
                    yield read(data,limit)
                    for last in [0,1,2,63,64,127]:
                        yield read(data+[last,254,13],limit)


def compare(oracle, executable, *prefix):
    count = 2*65536 + 64*5 + 32768
    sections = {"unsigned":count, "signed":count, "unzig":count,
                "zig":count+320*133, "target":count+256+65536+len(LIMITS)*(2+21*14)}
    compare_records = runpy.run_path(str(Path(__file__).with_name("text_fields.py")))["compare_records"]
    results = compare_records(oracle, executable, *prefix, sections=sections, command="varint-fields")
    for group in sections:
        block = bytearray()
        for result in expected(group):
            if isinstance(result, int):
                block.extend(result.to_bytes(2, "little", signed=True))
            else:
                block.extend(len(result).to_bytes(2, "little"))
                block.extend(result)
        if hashlib.sha256(block).hexdigest() != results[group][1]:
            sys.exit(f"Review {group} against independent Biser integer reference")
    return results


if __name__ == "__main__":
    compare(*sys.argv[1:])
