"""Collect the attribution files of the locked Rust dependencies for binary distribution."""
import json
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def notices():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT
    ))
    by_text = defaultdict(list)
    for package in sorted(metadata["packages"], key=lambda p: p["name"]):
        if not package["source"]:
            continue
        folder = Path(package["manifest_path"]).parent
        name = package["name"]
        if name == "alloc-stdlib":
            # The std adapter shares the upstream rust-alloc-no-stdlib license.
            folder = next(Path(p["manifest_path"]).parent for p in metadata["packages"]
                          if p["name"] == "alloc-no-stdlib")
        if name == "brotli":
            files = ["LICENSE.BSD-3-Clause", "LICENSE.MIT"]
        else:
            files = [next(f for f in ("LICENSE-MIT", "LICENSE-MIT.md", "LICENSE", "LICENSE.md")
                          if (folder / f).is_file())]
        if (folder / "LICENSE-UNICODE").is_file():
            files.append("LICENSE-UNICODE")
        for f in files:
            lines = (folder / f).read_text(encoding="utf-8").splitlines()
            content = "\n".join(line.rstrip() for line in lines).strip()
            by_text[content].append(f"{name} {package['version']}")
    return "\n\n".join(f"{', '.join(names)}\n\n{text}" for text, names in by_text.items()) + "\n"


if __name__ == "__main__":
    (ROOT / "THIRD-PARTY-NOTICES.txt").write_text(notices(), encoding="utf-8", newline="\n")
