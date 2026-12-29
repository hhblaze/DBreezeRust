"""Build the three binary archives from Cargo outputs and bundled licenses."""
import hashlib
import json
from pathlib import Path
import subprocess
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
DIST = ROOT / ".artifacts/dist" / VERSION
TARGETS = ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")


def cargo(target):
    result = subprocess.run(
        ["cargo", "build", "--locked", "--offline", "--release", "--lib",
         "--target", target, "--message-format=json-render-diagnostics",
         "--target-dir", ROOT / ".artifacts/target"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    )
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact":
            yield item


def package(target):
    release = ROOT / ".artifacts/target" / target / "release"
    entries = {name: ROOT / name for name in ("Cargo.lock", "README.md", "LICENSE", "LICENSE-DBreeze")}
    entries["DBreezeRust_skill.md"] = ROOT / "_docs/DBreezeRust_skill.md"
    entries["interop.rs"] = ROOT / "examples/interop.rs"
    dependencies = set()
    for item in cargo(target):
        for name in item["filenames"]:
            path = Path(name)
            # rustc resolves serde's proc macro on the compiler host, also
            # when the binary being linked will execute on a Linux target.
            if item["target"]["name"] == "serde_derive" and path.suffix == ".dll":
                dependencies.add(Path(item["manifest_path"]).parent)
                entries["deps/" + path.name] = path
                continue
            if path.suffix != ".rlib" or not path.is_relative_to(release):
                continue
            if item["target"]["name"] == "dbreeze":
                entries["libdbreeze.rlib"] = path
            else:
                dependencies.add(Path(item["manifest_path"]).parent)
                entries["deps/" + path.name] = path

    for dep in sorted(dependencies):
        licenses = list(dep.glob("LICENSE*"))
        if not licenses and dep.name == "alloc-stdlib-0.2.4":
            # The two alloc packages share an upstream repository and BSD license.
            sibling = next(x for x in dependencies if x.name == "alloc-no-stdlib-2.0.4")
            licenses = [sibling / "LICENSE"]
        if not licenses:
            raise ValueError(f"Missing dependency license for {dep.name}")
        for path in licenses:
            entries[f"dependency-licenses/{dep.name}/{path.name}"] = path
    if "libdbreeze.rlib" not in entries or not dependencies:
        raise ValueError(f"Incomplete Cargo build for {target}")
    out = DIST / f"dbreeze-{VERSION}-{target}.zip"
    # Crates may normalize source timestamps to the Unix epoch.
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, strict_timestamps=False) as z:
        for name, path in sorted(entries.items()):
            z.write(path, name)
        rustc = subprocess.check_output(["rustc", "-Vv"], text=True)
        z.writestr("toolchain.txt", rustc + f"target {target}\n"
                   "Use the recorded rustc host and target to link this archive.\n"
                   "serde_derive is a build-time macro for the Windows compiler host.\n"
                   "For a native Linux build, use the matching source crate with Cargo.\n")
    print(out.name, len(dependencies), "dependencies", flush=True)
    return out


if __name__ == "__main__":
    crate = DIST / f"dbreeze-{VERSION}.crate"
    if not crate.is_file() or any(DIST.glob("*.sig")):
        raise SystemExit("Stage the source crate and preserve any existing signed build first.")
    for archive in [crate, *(package(t) for t in TARGETS)]:
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        archive.with_name(archive.name + ".sha256").write_text(
            f"{digest}  {archive.name}\n", encoding="ascii")
