"""Reproduce the two embedded Unicode1 tables from Unicode 17.0.0.

Download the four named files from https://www.unicode.org/Public/17.0.0/ucd/
and pass their directory. The Unicode License v3 is embedded in the data.
No downloads, code generation or external data files are needed at runtime.
"""
import argparse
import hashlib
from pathlib import Path
import struct
from functools import lru_cache

FILES = {
    "UnicodeData.txt": "2e1efc1dcb59c575eedf5ccae60f95229f706ee6d031835247d843c11d96470c",
    "CaseFolding.txt": "ff8d8fefbf123574205085d6714c36149eb946d717a0c585c27f0f4ef58c4183",
    "DerivedNormalizationProps.txt": "71fd6a206a2c0cdd41feb6b7f656aa31091db45e9cedc926985d718397f9e488",
    "NormalizationTest.txt": "5019ffd530751a741900c849c0e010332f142a3612234639bd200b82138a87db",
}
RUST = Path(__file__).resolve().parents[2]
TABLE = RUST / "src/text_bm25/unicode1.bin"
NOTICE = TABLE.with_name("UNICODE-LICENSE.txt")
SIZE = 0x110000


def rows(folder, name):
    data = (folder / name).read_bytes()
    if hashlib.sha256(data).hexdigest() != FILES[name]:
        raise ValueError(f"Expected the unmodified Unicode 17.0.0 file {name}")
    for line in data.decode().splitlines():
        content = line.partition("#")[0].strip()
        if content and not content.startswith("@"):
            yield [field.strip() for field in content.split(";")]


def codes(s):
    return tuple(int(k, 16) for k in s.split())


def generate(folder):
    # The low two bits classify source scalars. Bit 2 requests normalization,
    # bit 3 indicates a substitution, bit 4 marks possible NFC composition tails.
    flags, classes = bytearray(SIZE), bytearray(SIZE)
    canonical, fold, excluded = {}, {}, set()
    for data in rows(folder, "UnicodeData.txt"):
        cp = int(data[0], 16)
        if data[1].endswith(", First>"):
            first = cp
            continue
        start = first if data[1].endswith(", Last>") else cp
        kind = 1 if data[2].startswith("L") or data[2] == "Nd" else 2 if data[2].startswith("M") else 0
        flags[start:cp + 1] = bytes([kind]) * (cp + 1 - start)
        classes[start:cp + 1] = bytes([int(data[3])]) * (cp + 1 - start)
        if data[5] and not data[5].startswith("<"):
            canonical[cp] = codes(data[5])
    for src, status, mapping, *_ in rows(folder, "CaseFolding.txt"):
        if status in ("C", "F"):  # full default folding, independent of locale
            fold[int(src, 16)] = codes(mapping)
    for c in "._-‐‑–−":
        flags[ord(c)] = 3
        if c not in "._-":
            fold[ord(c)] = (ord("-"),)
    for span, prop, *values in rows(folder, "DerivedNormalizationProps.txt"):
        if prop not in ("Full_Composition_Exclusion", "NFC_QC"):
            continue
        bounds = span.split("..")
        for cp in range(int(bounds[0], 16), int(bounds[-1], 16) + 1):
            if prop == "Full_Composition_Exclusion":
                excluded.add(cp)
            elif values[0] in ("N", "M"):
                flags[cp] |= 4 if values[0] == "N" else 20
    for cp, ccc in enumerate(classes):
        if ccc:
            flags[cp] |= 4
    for cp, mapping in fold.items():
        flags[cp] |= 8
        if (len(mapping) != 1 or flags[mapping[0]] & 4
                or (cp > 0xffff) != (mapping[0] > 0xffff)):
            flags[cp] |= 4

    @lru_cache(None)
    def nfd(cp):
        if cp not in canonical:
            return (cp,)
        return tuple(v for c in canonical[cp] for v in nfd(c))

    # Offsets are measured in 32-bit words. Offset zero means identity.
    pool = [0]

    @lru_cache(None)
    def offset(seq):
        if not seq:
            return 0
        pos = len(pool)
        pool.extend((len(seq), *seq))
        return pos

    # Deduplicate the 256-scalar pages, and the 6-byte records they address.
    records, pages, directory = {}, {}, []
    for base in range(0, SIZE, 256):
        block = []
        for cp in range(base, base + 256):
            row = (flags[cp], classes[cp], offset(fold.get(cp)),
                   offset(nfd(cp)) if cp in canonical else 0)
            block.append(records.setdefault(row, len(records)))
        directory.append(pages.setdefault(tuple(block), len(pages)))
    data = bytearray(16)
    data.extend(struct.pack("<4352H", *directory))
    for page in pages:
        data.extend(struct.pack("<256H", *page))
    attributes = len(data)
    for row in records:
        data.extend(struct.pack("<BBHH", *row))
    mapping = len(data)
    data.extend(struct.pack(f"<{len(pool)}I", *pool))
    composition = len(data)
    pairs = sorted(((a << 21) | b, cp)
                   for cp, parts in canonical.items() if len(parts) == 2 and cp not in excluded
                   for a, b in [parts])
    for key, cp in pairs:
        assert flags[key & 0x1fffff] & 16
        data.extend(struct.pack("<QI", key, cp))
    # Include the license in the compiled library, even when distributed alone.
    notice = NOTICE.read_bytes().replace(b"\r\n", b"\n")
    data.extend(notice)
    data.extend(struct.pack("<I", len(pairs)))
    struct.pack_into("<4sIII", data, 0, b"DBU1", attributes, mapping, composition)
    return bytes(data)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("ucd", type=Path)
    cli.add_argument("--dotnet", type=Path, help="path to DBreeze.Net8/TextBM25")
    cli.add_argument("--check", action="store_true")
    args = cli.parse_args()
    contents = generate(args.ucd)
    targets = [TABLE]
    if args.dotnet:
        targets.append(args.dotnet / "unicode1.bin")
    for path in targets:
        if args.check:
            if path.read_bytes() != contents:
                raise ValueError(f"Table mismatch: {path}")
        else:
            path.write_bytes(contents)
        print(path.name, len(contents), hashlib.sha256(contents).hexdigest())

