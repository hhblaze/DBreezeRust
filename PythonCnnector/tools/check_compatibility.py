"""Use two independently installed wheels to exchange one closed disk database."""

import os
import subprocess
import sys
import tempfile
from importlib.metadata import version
from pathlib import Path


def step(path, phase):
    import dbreeze
    from dbreeze import Engine, Row

    expected = "0.118.1" if phase == "update" else "0.118.0"
    assert version("dbreeze") == expected
    assert Path(dbreeze.__file__).resolve().is_relative_to(Path(sys.prefix).resolve())
    print(phase, expected, dbreeze.__file__, flush=True)
    with Engine.open(path) as db:
        with db.transaction() as tx:
            if phase == "create":
                tx.synchronize_tables("rows", "idx")
                tx.text_bm25_create("idx", {})
                tx.insert("rows", 1, "Straße")
                tx.insert("rows", 2, None)
                tx.text_bm25_insert("idx", {"id": 1, "text": {"body": "Straße"}})
                tx.commit()
            elif phase == "update":
                tx.synchronize_tables("rows", "idx")
                assert tx.select_many("rows", [1, 2, 3], value_type=str) == [
                    Row(True, "Straße"),
                    Row(True, None),
                    Row(False, None),
                ]
                assert tx.text_bm25_search("idx", text="STRASSE")["items"][0]["id"] == 1
                tx.insert("rows", 1, "Köln")
                tx.text_bm25_insert(
                    "idx", {"id": 1, "text": {"body": "Köln"}}, deferred_indexing=True
                )
                tx.commit()
            elif phase == "verify":
                assert tx.select("rows", 1, value_type=str).value == "Köln"
                assert tx.select("rows", 2) == Row(True, None)
                assert not tx.text_bm25_search("idx", text="STRASSE")["items"]
                assert tx.text_bm25_search("idx", text="KÖLN")["items"][0]["id"] == 1
                assert tx.text_bm25_verify("idx")["count"] == 1
        if phase == "update":
            assert db.wait_for_text_indexing()


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--step":
        step(*sys.argv[2:])
    else:
        baseline, candidate = sys.argv[1:]
        with tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as tmp:
            for interpreter, phase in [
                (baseline, "create"),
                (candidate, "update"),
                (baseline, "verify"),
            ]:
                subprocess.run(
                    [interpreter, "-I", "-B", str(Path(__file__).resolve()), "--step", tmp, phase],
                    check=True,
                    timeout=60,
                    cwd=tmp,
                )
