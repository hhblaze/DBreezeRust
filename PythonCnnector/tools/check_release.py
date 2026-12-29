"""Validate the checkout, or compare the actual PyPI payloads with this checkout."""

import argparse
import json
import os
import tarfile
import zipfile
from email.parser import BytesParser
from fnmatch import fnmatchcase
from pathlib import Path

import tomllib

ROOT = Path(__file__).resolve().parents[1]
ENGINE = ROOT.parent
LICENSES = {"LICENSE", "LICENSE-DBreeze", "UNICODE-LICENSE.txt", "THIRD-PARTY-NOTICES.txt"}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def check_source():
    engine = tomllib.loads((ENGINE / "Cargo.toml").read_text("utf-8"))
    connector = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))
    engine_version = engine["package"]["version"]
    version = connector["package"]["version"]
    require(
        version.rsplit(".", 1)[0] == engine_version.rsplit(".", 1)[0],
        "Connector and engine must belong to the same release series",
    )
    require(
        connector["dependencies"]["dbreeze"]["version"] == "=" + engine_version,
        "Engine pin differs from the embedded source",
    )
    if os.getenv("GITHUB_REF_TYPE") == "tag":
        require(os.environ["GITHUB_REF_NAME"] == "python-v" + version, "Wrong release tag")
    for filename in LICENSES - {"THIRD-PARTY-NOTICES.txt"}:
        folder = ENGINE / "src/text_bm25" if filename == "UNICODE-LICENSE.txt" else ENGINE
        require(
            (folder / filename).read_text("utf-8") == (ROOT / filename).read_text("utf-8"),
            f"Stale {filename}",
        )
    return version


def metadata(raw, version):
    info = BytesParser().parsebytes(raw)
    require((info["Name"], info["Version"]) == ("dbreeze", version), "Wrong package identity")
    require(info["Requires-Python"] == ">=3.10" and not info["Requires-Dist"], "Check requirements")
    require(info["License-Expression"] == "BSD-2-Clause", "Check license")
    require(set(info.get_all("License-File", [])) == LICENSES, "Incomplete notices")
    description = info.get_payload(decode=True).decode().replace("\r\n", "\n").strip()
    require(description == (ROOT / "PYPI.md").read_text("utf-8").strip(), "Wrong PyPI description")
    return sorted(info.items())


def check_archive(path, version):
    print("Inspecting", path.name)
    base = f"dbreeze-{version}"
    if path.name == base + ".tar.gz":
        with tarfile.open(path) as archive:
            members = set(archive.getnames())
            for name in (
                *LICENSES,
                "src/text_bm25/unicode1.bin",
                "PythonCnnector/Cargo.lock",
                "PythonCnnector/src/lib.rs",
                "python/dbreeze/__init__.pyi",
                "PYPI.md",
            ):
                require(f"{base}/{name}" in members, f"Source archive missing {name}")
            for item in archive:
                require(
                    item.name.startswith(base + "/")
                    and item.isfile()
                    and not {"..", ".artifacts", ".git", "target", ".env"}
                    & set(Path(item.name).parts),
                    f"Unexpected member {item.name}",
                )
            return metadata(archive.extractfile(base + "/PKG-INFO").read(), version)
    require(
        path.name.startswith(base + "-cp310-abi3-") and path.suffix == ".whl", "Wrong wheel tag"
    )
    with zipfile.ZipFile(path) as wheel:
        info = base + ".dist-info/"
        files = set(wheel.namelist())
        native = "dbreeze/_native.pyd" if "-win_" in path.name else "dbreeze/_native.abi3.so"
        require(
            {n for n in files if not n.startswith(info)}
            == {"dbreeze/__init__.py", "dbreeze/__init__.pyi", "dbreeze/py.typed", native},
            "Unexpected wheel contents",
        )
        for name in LICENSES:
            content = wheel.read(info + "licenses/" + name).decode().replace("\r\n", "\n")
            require(content == (ROOT / name).read_text("utf-8"), f"Wrong {name}")
        sbom = json.loads(wheel.read(info + "sboms/dbreeze-python.cyclonedx.json"))
        embedded = [c["version"] for c in sbom["components"] if c.get("name") == "dbreeze"]
        expected = tomllib.loads((ENGINE / "Cargo.toml").read_text("utf-8"))["package"]["version"]
        require(embedded == [expected], "Wheel contains a different engine version")
        require(sbom["metadata"]["component"]["version"] == version, "Incorrect binding version")
        return metadata(wheel.read(info + "METADATA"), version)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--complete", action="store_true")
    parser.add_argument("packages", nargs="*", type=Path)
    args = parser.parse_args()
    version = check_source()
    if args.complete:
        names = {p.name for p in args.packages}
        prefix = f"dbreeze-{version}-cp310-abi3-"
        expected = (
            "win_amd64.whl",
            "manylinux*_x86_64.whl",
            "manylinux*_aarch64.whl",
            "macosx_*_x86_64.whl",
        )
        require(
            len(names) == len(args.packages) == len(expected) + 1
            and f"dbreeze-{version}.tar.gz" in names
            and all(any(fnmatchcase(n, prefix + pattern) for n in names) for pattern in expected),
            "Expected one sdist, Windows x64, Linux x64 and ARM64, and macOS Intel",
        )
    results = [check_archive(p, version) for p in args.packages]
    require(all(r == results[0] for r in results), "Inconsistent package metadata")


if __name__ == "__main__":
    main()
