"""Run with the installed wheel and the two compiled BM25 runners."""
import argparse
from contextlib import ExitStack
from itertools import islice
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unicodedata

import dbreeze

from generate import rows, codes

CASES = [
    ("", []),
    ("Pump GF v1.2 C‑02 LTX-2.5 a_b A--3 -x. 58°",
     ["pump", "gf", "v1.2", "c-02", "ltx-2.5", "a_b", "a", "3", "x", "58"]),
    ("MÜNCHEN Straße STRASSE schön Schon", ["münchen", "strasse", "strasse", "schön", "schon"]),
    ("FRANÇAIS café cafe\u0301 cafe", ["français", "café", "café", "cafe"]),
    ("Ёлка Е\u0308лка елка Київ", ["ёлка", "ёлка", "елка", "київ"]),
    ("ΟΔΌΣ ςΣσ İstanbul I ı", ["οδόσ", "σσσ", "i\u0307stanbul", "i", "ı"]),
    ("한국어 한 東京 北京大学", ["한국어", "한", "東京", "北京大学"]),
    ("هِنْد ١٢३ किताब ภาษาไทย", ["هِنْد", "١٢३", "किताब", "ภาษาไทย"]),
    ("𝟡 𐐀𐐨 A🟢B ㍍ --__ \u0301x", ["𝟡", "𐐨𐐨", "a", "b", "x"]),
    ("NASA O'Reilly Straße-2 i_ı a.\u0301b", ["nasa", "o", "reilly", "strasse-2", "i_ı", "a", "b"]),
    ("a" + "\u0301\u0327" * 2048, [unicodedata.normalize("NFC", "a" + "\u0301\u0327" * 2048)]),
]


def send(process, items):
    command = {"ops": [{"op": "tokenize", "data": item} for item in items]}
    process.stdin.write((json.dumps(command) + "\n").encode())
    process.stdin.flush()
    return json.loads(process.stdout.readline())


def groups(source, count):
    it = iter(source)
    while chunk := list(islice(it, count)):
        yield chunk


def check_tokens(commands, ucd):
    with ExitStack() as stack:
        engines = {
            label: stack.enter_context(subprocess.Popen(
                args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                env=dict(os.environ, DOTNET_SYSTEM_GLOBALIZATION_INVARIANT="1" if label == "invariant" else "0")
            )) for label, args in commands.items()
        }

        def compare(strings):
            py = [dbreeze.tokenize(s) for s in strings]
            for label, proc in engines.items():
                answer = send(proc, strings)
                if answer != py:
                    for original, want, got in zip(strings, py, answer):
                        if want != got:
                            raise ValueError((label, repr(original[:80]), want[:20], got[:20]))
                    raise ValueError((label, len(answer), len(py)))
            return py

        assert compare([case[0] for case in CASES]) == [case[1] for case in CASES]
        print("PASS multilingual cases", len(CASES), flush=True)
        if ucd:
            count = 0
            for batch in groups(rows(ucd, "NormalizationTest.txt"), 128):
                values = ["x" + "".join(map(chr, codes(s))) + "z" for row in batch for s in row[:5]]
                out = compare(values)
                for i in range(0, len(out), 5):
                    if not (out[i] == out[i+1] == out[i+2] and out[i+3] == out[i+4]):
                        raise ValueError(("canonical equivalence", values[i:i+5], out[i:i+5]))
                count += len(batch)
            print("PASS Unicode canonical tests", count, flush=True)
            count = 0
            mappings = [(chr(int(src, 16)), "".join(map(chr, codes(dst))))
                        for src, status, dst, *_ in rows(ucd, "CaseFolding.txt") if status in ("C", "F")]
            for batch in groups(mappings, 256):
                out = compare(["x" + text + "z" for pair in batch for text in pair])
                for i in range(0, len(out), 2):
                    if out[i] != out[i+1]:
                        raise ValueError(("case folding", batch[i//2], out[i:i+2]))
                count += len(batch)
            print("PASS Unicode full default folds", count, flush=True)
            count = 0
            for block in groups((chr(cp) for cp in range(0x110000) if not 0xd800 <= cp <= 0xdfff), 4096):
                compare([" ".join(block), " ".join("A" + c + "Z" for c in block)])
                count += len(block)
            print("PASS standalone and in-word scalars", count, flush=True)
        for proc in engines.values():
            proc.stdin.close()
            if proc.wait(timeout=15):
                raise RuntimeError(proc.returncode)


def database_checks(commands, tmp):
    def op(name, verb, data):
        return {"table": name, "op": verb, "data": data}

    cmds = list(commands.items())
    for i, (label, _) in enumerate(cmds):
        with tempfile.TemporaryDirectory(dir=tmp) as path:
            def tx(n, *ops, commit=False):
                runtime, cmd = cmds[(n + i) % len(cmds)]
                if runtime == "python":
                    try:
                        with dbreeze.Engine.open(path) as engine, engine.transaction() as tr:
                            result = []
                            for op in ops:
                                action, table, value = op["op"], op["table"], op["data"]
                                if action == "text":
                                    result.append(tr.text_bm25_search(table, **value))
                                elif action == "verify":
                                    result.append(tr.text_bm25_verify(table))
                                elif action == "create":
                                    result.append(tr.text_bm25_create(table, value))
                                elif action == "put":
                                    result.append(tr.text_bm25_insert_batch(table, value))
                                else:
                                    raise ValueError(action)
                            if commit:
                                tr.commit()
                            return result
                    except dbreeze.DBreezeError as exc:
                        return {"error": exc.code}
                request = {"ops": ops, "commit": commit}
                return json.loads(subprocess.check_output([*cmd, path], timeout=30,
                                  input=(json.dumps(request) + "\n").encode()))
            raw = lambda i, t: {"id": i, "text": {"body": t}}
            profile = {"analyzer": "Unicode1"}
            custom = {"analyzer": "PretokenizedV1"}
            assert tx(0, op("s", "create", {})) == [None]  # rollback
            assert tx(0, op("s", "put", [raw(1, "abc")]), commit=True)["error"] == "IndexNotReady"
            assert tx(0, op("s", "create", {}), commit=True) == [None]
            docs = [raw(1, "München Straße Café Ёлка"), raw(2, "m cafe елка"),
                    raw(3, "東京 北京大学 Σίγμα 한"), raw(4, "किताब Київ")]
            assert tx(1, op("s", "put", docs), commit=True) == [None]
            before = tx(2, op("s", "verify", None))[0]
            assert before["count"] == 4
            assert tx(2, op("s", "create", profile), commit=True) == [None]
            assert tx(3, op("s", "verify", None))[0] == before
            assert tx(3, op("s", "create", custom), commit=True)["error"] == "SchemaMismatch"
            for word, ids in [("MÜNCHEN", [1]), ("STRASSE", [1]), ("cafe\u0301", [1]),
                              ("cafe", [2]), ("ЁЛКА", [1]), ("елка", [2]), ("東京", [3]),
                              ("한", [3]), ("किताब", [4]), ("КИЇВ", [4]), ("北京", [])]:
                result = tx(3, op("s", "text", {"text": word}))[0]
                assert [hit["id"] for hit in result["items"]] == ids, (label, word, result)
            assert tx(2, op("custom", "create", custom), commit=True) == [None]
            tokens = {"id": 9, "fields": {"body": ["北京", "大学", "C++", "C++"]}}
            assert tx(3, op("custom", "put", [tokens]), commit=True) == [None]
            for term, matches in [("北京", [9]), ("C++", [9]), ("c++", [])]:
                result = tx(0, op("custom", "text", {"tokens": [term]}))[0]
                assert [h["id"] for h in result["items"]] == matches
            assert tx(1, op("custom", "verify", None))[0]["lengths"] == [4]
            print("PASS create, rollback, reopen, insert, query and profile checks starting with", label, flush=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--rust", required=True)
    cli.add_argument("--net8", required=True)
    cli.add_argument("--net11", required=True)
    cli.add_argument("--ucd", type=Path)
    cli.add_argument("--root", type=Path, required=True)
    opt = cli.parse_args()
    targets = {"rust": [opt.rust], "net8": ["dotnet", opt.net8], "net11": ["dotnet", opt.net11]}
    check_tokens({**targets, "invariant": ["dotnet", opt.net8]}, opt.ucd)
    targets["python"] = None
    database_checks(targets, opt.root)
