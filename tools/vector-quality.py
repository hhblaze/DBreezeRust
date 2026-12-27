"""Cross-engine HNSW observations and recall against an exhaustive cosine scan."""
from pathlib import Path
from collections import Counter
import csv
import hashlib
import heapq
import math
import shutil
import struct
import subprocess
import sys

DIM = 16
MODES = ["f32", "f64"] + [f"{kind}{bits}" for kind in "mp" for bits in range(1, 9)]


def require(test, detail):
    if not test:
        raise ValueError(detail)


def samples(n):
    state = 11
    for _ in range(2 * n + 100):
        v = []
        for _ in range(DIM):
            state = (state * 1664525 + 1013904223) & 0xFFFFFFFF
            v.append((state >> 16) - 32768)
        norm = math.sqrt(sum(x * x for x in v))
        yield tuple(x / norm for x in v)


def dot(a, b):
    return sum(map(float.__mul__, a, b))


def corpus(n, data, edited):
    return {i: data[n + 100 + i if edited and i % 74 == 0 else i]
            for i in range(n) if not edited or i % 74 != 37}


def truth(data, n, live):
    # The uncompressed source vectors define the target even for TurboQuant.
    return [[i for _, i in heapq.nsmallest(
                10, ((-dot(query, vec), i) for i, vec in live.items()))]
            for query in data[n:n+100]]


def records(path):
    with path.open("rb") as f:
        while size := f.read(1):
            key = f.read(size[0])
            require(key and len(key) == size[0], f"short key in {path}")
            length, = struct.unpack("<I", f.read(4))
            value = f.read(length)
            require(len(value) == length, f"short value in {path}")
            yield key, value


def read_vectors(path, mode):
    raw = path.read_bytes()
    live, deleted = struct.unpack_from("<qq", raw)
    fmt = "<q16" + ("d" if mode == "f64" else "f")
    coords = {row[0]: row[1:] for row in struct.iter_unpack(fmt, raw[16:])}
    require(live == len(coords) and len(raw) == 16 + live * struct.calcsize(fmt),
            f"count, enumeration or dimension mismatch {path}")
    return coords, deleted


def read_hits(path, mode):
    fmt = ">d" if mode == "f64" else ">f"
    queries = []
    for line in path.read_text().splitlines():
        index, k, live, *items = line.split()
        hits = []
        for item in items:
            key, bits = item.split("/")
            distance, = struct.unpack(fmt, bytes.fromhex(bits))
            hits.append((int(key), distance))
        queries.append((int(index), int(k), int(live), hits))
    require(len(queries) == 316, f"incomplete hit list {path}")
    return queries


def analyze(prefix, n, mode, edited, data, live, expected):
    coordinates, deleted = read_vectors(prefix.with_suffix(".vectors"), mode)
    require(set(coordinates) == set(live), f"wrong live IDs {prefix}")
    require(deleted == (len(range(0, n, 37)) if edited else 0), f"wrong deletion count {prefix}")
    rows = Counter()
    size = 0
    code = {"m": 6, "p": 7}.get(mode[0], 5)
    for key, value in records(prefix.with_suffix(".rows")):
        rows[key[0]] += 1
        if key[0] == code:
            size += len(value)
    require(rows == {2: len(live) + deleted, 3: 1, 4: n, code: n}, f"unexpected records {rows}")
    mse = sum(math.dist(coordinates[i], v)**2 for i, v in live.items()) / (len(live)*DIM)
    require(math.isfinite(mse), f"nonfinite vector {prefix}")
    queries = read_hits(prefix.with_suffix(".hits"), mode)
    self_hits = first = ten = returned = 0
    max_error = 0.0
    for j, (index, k, filtered, hits) in enumerate(queries):
        i = j // 3
        target = i * 97 % n
        own = target
        if edited and target % 37 == 0:
            if target % 74 == 0:
                own += n + 100
            else:
                target += 1
                own = target
        if j < 300:
            request = [(own, 1, 1), (n + i, 1, 1), (n + i, 10, 1)][j % 3]
        else:
            request = (37 * (j - 300) % n, 10, 0)
        require((index, k, filtered) == request and len(hits) <= k, f"wrong query {prefix} {j}")
        last = -math.inf
        for key, d in hits:
            require(0 <= key < n and math.isfinite(d) and last <= d, f"invalid hit {prefix} {j}")
            last = d
        if not filtered:
            continue
        ids = {key for key, _ in hits}
        require(ids <= live.keys() and len(ids) == len(hits), f"deleted or duplicate ID {prefix} {j}")
        for key, d in hits:
            delta = abs(d - (1.0 - dot(data[index], coordinates[key])))
            max_error = max(delta, max_error)
        if j % 3 == 0:
            self_hits += target in ids
        elif j % 3 == 1:
            first += expected[i][0] in ids
        else:
            ten += len(ids.intersection(expected[i]))
            returned += len(ids)
    require(max_error < (1e-12 if mode == "f64" else 2e-6), f"distance error {max_error} {prefix}")
    return dict(mode=mode, state="edited" if edited else "base", live=len(live), deleted=deleted,
                bytes_per_vector=size/n, mse=mse, self_top1=self_hits,
                recall1=first/100, recall10=ten/1000, returned10=returned, max_error=max_error)


def identical(reference, candidate):
    for suffix in [".rows", ".vectors", ".hits"]:
        a, b = [path.with_suffix(suffix) for path in (reference, candidate)]
        if suffix == ".hits":
            left, right = a.read_text().splitlines(), b.read_text().splitlines()
        else:
            left, right = a.read_bytes(), b.read_bytes()
        if left != right:
            index = next((i for i, (x, y) in enumerate(zip(left, right)) if x != y),
                         min(len(left), len(right)))
            raise ValueError(f"{b} differs from {a} at {index}")


def run_mode(root, net, rust, mode, n, data, tables):
    path = root / mode
    path.mkdir()
    def probe(engine, action, db):
        output = path / (db.name + "-" + action + "-" + engine)
        command = ["dotnet", str(net), "vector-quality"] if engine == "N" else [str(rust)]
        subprocess.run(command + [action, str(db), mode, str(n), str(output)], check=True)
        return output

    reference = {}
    for creator in "NR":
        original = path / creator
        probe(creator, "create", original)
        for reader in "NR":
            base = probe(reader, "read", original)
            identical(reference.setdefault(False, base), base)
        for editor in "NR":
            working = path / (creator + editor)
            shutil.copytree(original, working)
            probe(editor, "edit", working)
            for reader in "NR":
                updated = probe(reader, "reread", working)
                identical(reference.setdefault(True, updated), updated)
    # Reuse the transaction after the deletion commit. With the same
    # single worker both sequences must preserve the same links and IDs.
    if mode == "p1":
        for editor in "NR":
            working = path / ("same-" + editor)
            shutil.copytree(path / "N", working)
            probe(editor, "edit-same", working)
            for reader in "NR":
                identical(reference[True], probe(reader, "reread", working))
        print(f"PASS p1 repeated Commit, {n} vectors, rows, vectors and searches, both engines", flush=True)
    for edited, prefix in reference.items():
        live, expected = tables[edited]
        row = analyze(prefix, n, mode, edited, data, live, expected)
        for suffix in ["rows", "vectors", "hits"]:
            row[suffix + "_sha256"] = hashlib.sha256(prefix.with_suffix("." + suffix).read_bytes()).hexdigest()
        yield row


def compare_product_widths(root, n):
    # Both use one bit per centroid and one sign bit. The header records the
    # requested width, which must be preserved even for identical payloads.
    for name in ("N-read-N", "NN-reread-N"):
        one, two = (root / mode / name for mode in ("p1", "p2"))
        a, b = [dict(records(p.with_suffix(".rows"))) for p in (one, two)]
        require(a.keys() == b.keys(), "InnerProduct keys differ")
        changed = 0
        for key, value in a.items():
            other = b[key]
            if key[0] == 7:
                require(len(value) == 15 and value[2] == 1 and other[2] == 2 and
                        value[:2] + value[3:] == other[:2] + other[3:],
                        f"InnerProduct header or payload {key.hex()}")
                changed += 1
            else:
                require(value == other, f"InnerProduct graph differs {key.hex()}")
        require(changed == n, "unexpected InnerProduct record count")
        for suffix in (".vectors", ".hits"):
            require(one.with_suffix(suffix).read_bytes() == two.with_suffix(suffix).read_bytes(),
                    "InnerProduct observations differ " + suffix)
    print("PASS InnerProduct widths 1 and 2 differ only in the stored width")


def main():
    directory, net, rust, count, *modes = sys.argv[1:]
    root = Path(directory)
    n = int(count)
    require(n in (1024, 10000), "use 1024 or 10000 vectors")
    data = list(samples(n))
    tables = {}
    for edited in (False, True):
        live = corpus(n, data, edited)
        tables[edited] = live, truth(data, n, live)
    with (root / "quality.csv").open("x", encoding="utf-8", newline="") as out:
        writer = None
        for mode in modes or MODES:
            require(mode in MODES, "unknown vector storage mode")
            for row in run_mode(root, Path(net), Path(rust), mode, n, data, tables):
                if writer is None:
                    writer = csv.DictWriter(out, fieldnames=row)
                    writer.writeheader()
                writer.writerow(row)
                out.flush()
                print("PASS", mode, row["state"], "self", row["self_top1"],
                      "recall@1", row["recall1"], "recall@10", row["recall10"], flush=True)

    if {"p1", "p2"}.issubset(modes or MODES):
        compare_product_widths(root, n)


if __name__ == "__main__":
    main()
