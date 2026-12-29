"""Validate local package contents and digests. Signature checks live in sign.py."""
import argparse
import hashlib
import re
import tarfile
import zipfile
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--source-snapshot", action="store_true",
                    help="Require a Cargo package built outside a Git working tree, without VCS metadata")
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
version = re.search(r'^version = "([0-9.]+)"', (root / "Cargo.toml").read_text(), re.M).group(1)
dist = root / ".artifacts" / "dist" / version
name = "dbreeze-" + version
targets = ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
archives = {name + ".crate"} | {f"{name}-{target}.zip" for target in targets}
if {p.name for p in dist.iterdir() if p.suffix in (".crate", ".zip")} != archives:
    raise SystemExit("Unexpected archive set in " + str(dist))
for filename in sorted(archives):
    digest = hashlib.sha256((dist/filename).read_bytes()).hexdigest()
    if (dist/(filename+".sha256")).read_text(encoding="ascii").strip() != f"{digest}  {filename}":
        raise SystemExit("Incorrect digest or filename: " + filename)
print("PASS SHA-256 for all packages")
expected = {"README.md", "Cargo.toml.orig", "Cargo.lock", "LICENSE", "LICENSE-DBreeze"}
for folder in ("src", "tests", "benches", "examples"):
    expected.update(p.relative_to(root).as_posix() for p in (root / folder).rglob("*") if p.is_file())
with tarfile.open(dist / (name + ".crate"), mode="r:gz") as crate:
    records = crate.getnames()
    generated = {"Cargo.toml"}
    if not args.source_snapshot:
        generated.add(".cargo_vcs_info.json")
    actual = {f"{name}/{path}" for path in expected | generated}
    if set(records) != actual or len(records) != len(actual):
        raise SystemExit("Unexpected crate members: " + repr(set(records) ^ actual))
    for member in sorted(expected):
        source = "Cargo.toml" if member == "Cargo.toml.orig" else member
        if crate.extractfile(f"{name}/{member}").read() != (root / source).read_bytes():
            raise SystemExit("Source mismatch: " + member)
print("PASS crate source contents")
for target in targets:
    release = root / ".artifacts" / "target" / target / "release"
    with zipfile.ZipFile(dist / f"{name}-{target}.zip") as z:
        members = {entry.filename.replace(chr(92), "/"): entry for entry in z.infolist()}
        sources = {"README.md":root/"README.md", "Cargo.lock":root/"Cargo.lock",
                   "LICENSE":root/"LICENSE", "LICENSE-DBreeze":root/"LICENSE-DBreeze",
                   "interop.rs":root/"examples/interop.rs", "DBreezeRust_skill.md":root/"_docs/DBreezeRust_skill.md",
                   "libdbreeze.rlib":release/"libdbreeze.rlib"}
        if not any(re.fullmatch(r"deps/serde_derive-[a-f0-9]+[.]dll", f) for f in members):
            raise SystemExit("Missing Windows build-time serde_derive macro: " + target)
        if len(members) != len(z.infolist()) or not any(f.startswith("deps/") for f in members):
            raise SystemExit("Duplicate ZIP entries or missing dependencies")
        for path, entry in members.items():
            if re.fullmatch(r"deps/[A-Za-z0-9_.-]+[.]rlib", path):
                leaf = Path(path).name
                candidates = [release / path, *release.glob(f"build/*/*/out/{leaf}")]
                if path.startswith("deps/libversion_check-"):
                    candidates.append(root / ".artifacts" / "target" / "release" / path)
                contents = z.read(entry)
                if not any(candidate.is_file() and candidate.read_bytes() == contents for candidate in candidates):
                    raise SystemExit(f"{target} mismatch: {path}")
            elif re.fullmatch(r"deps/serde_derive-[a-f0-9]+[.]dll", path):
                host = root / ".artifacts" / "target" / "release"
                candidates = [host / path, *host.glob(f"build/serde_derive/*/out/{Path(path).name}")]
                if not any(p.is_file() and p.read_bytes() == z.read(entry) for p in candidates):
                    raise SystemExit(f"{target} mismatch: {path}")
            elif re.fullmatch(r"dependency-licenses/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", path):
                if not entry.file_size or any(part in (".", "..") for part in path.split("/")):
                    raise SystemExit("Invalid dependency license entry: " + path)
            elif path not in sources and path != "toolchain.txt":
                raise SystemExit("Unexpected package entry: " + path)
        for path, source in sources.items():
            if z.read(members[path]) != source.read_bytes():
                raise SystemExit(f"{target} mismatch: {path}")
        if f"target {target}" not in z.read(members["toolchain.txt"]).decode("utf-8").splitlines():
            raise SystemExit("Missing target information")
    print("PASS archive contents", target)
