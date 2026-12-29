"""Execute the Python examples from the trusted release checkout against an installed wheel."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from xml.etree import ElementTree
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
GUIDE = ROOT / "_docs" / "DBreeze Python. Human Documentation.docx"
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


def word_programs():
    with ZipFile(GUIDE) as doc:
        tree = ElementTree.fromstring(doc.read("word/document.xml"))
    lines = []
    for p in tree.find(W + "body").findall(W + "p"):
        style = p.find(f"{W}pPr/{W}pStyle")
        if style is not None and style.get(W + "val") == "Guidecode":
            lines.append("".join(s.text or "" for s in p.iter(W + "t")).rstrip())
        elif lines:
            yield "\n".join(lines)
            lines = []
    if lines:
        yield "\n".join(lines)


def check_word():
    blocks = list(word_programs())
    # Several listings continue the preceding transaction or query program.
    def listing(start):
        matches = [b for b in blocks if b.startswith(start)]
        if len(matches) != 1:
            raise ValueError(f"Expected exactly one listing beginning with {start!r}")
        return matches[0]
    programs = []
    for block in blocks:
        if block.startswith(("from dbreeze import ", "from concurrent.futures import ", "years = ")):
            if block.startswith("from dbreeze import tokenize"):
                code, output = block.rsplit("\n", 1)
                block = code.replace("print(", "assert (") + " == " + repr(output)
            if 'index = "notes-bm25"' in block:
                block += "\n" + listing("    with db.transaction() as tx:\n        tx.text_bm25_insert")
            if 'index = "manuals-bm25"' in block and "def manual(" in block:
                block += "\n" + listing("    q = dict(") + "\n" + listing("    with db.transaction() as tx:\n        tx.synchronize_tables")
            if 'def import_articles(' in block:
                block = ('from dbreeze import Engine\nwith Engine.open("articles-db") as db, db.transaction() as tx:\n'
                         '    for i in range(1001):\n        tx.insert("Articles", i, "brass seal")\n'
                         '    tx.commit()\n' + block + '\nassert info["count"] == 1001\n')
            programs.append(block)
        elif block.startswith('with Engine.open("catalog")'):
            programs.append("from dbreeze import Engine\n" + block)
    return programs


def main():
    for path in (ROOT / "PYPI.md", ROOT / "README.md", ROOT / "_docs/DBreeze_Python_skill.md", GUIDE):
        programs = (check_word() if path == GUIDE else
                    re.findall(r"^```python\n(.*?)^```", path.read_text("utf-8"), re.S | re.M))
        if not programs:
            raise ValueError(f"No Python examples in {path}")
        with tempfile.TemporaryDirectory(dir=os.environ.get("DBREEZE_TEST_ROOT")) as folder:
            for code in programs:
                subprocess.run([sys.executable, "-I", "-B", "-X", "utf8", "-c", code],
                               cwd=folder, check=True, timeout=60)
        print(f"{path.name}: {len(programs)} programs passed")


if __name__ == "__main__":
    main()
