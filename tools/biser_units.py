"""Verify small Biser scalars against both implementations and a fixed byte baseline."""
import hashlib
import sys
import tempfile
from pathlib import Path
from subprocess import check_call


# The fixtures are regenerated from this build of Oracle and the current
# release rlib, never selected by modification time or from a previous run.
FILES = {
    "small-bool-json.bin": (100, "82759dd739ef34a98ec1e220ea90b7160dd8bae9c56707f9e20f44756ad5ffef"),
    "small-bool.bin": (10, "d1d3932b1271f63d24f18ed61b04cf05c497cd31644bb4114894ea39128652ed"),
    "small-i16-json.bin": (3450080, "23c38608dedb3f2074c1cec99d36d09b4d66ea5aedd3a3d0585bb5f27ddab299"),
    "small-i16.bin": (491266, "1ea8d3a0f363140cdd73d5f1240adce58aabe3ea5ebb98c42cdb8f63d050fb55"),
    "small-i8-json.bin": (10904, "5d9351983b0cedcde4352e417369ecee1edcebfb41059c914b721d908a9eab07"),
    "small-i8.bin": (1026, "ff5b6621c9fad17ba96cb0a4e02c1b652a5e4fbbe6be200eef116eba422e9c25"),
    "small-u16-json.bin": (3363432, "3caaa5e85ec55cb768367fafe2538696e06a557dded0a6956f5830e0cf8164cd"),
    "small-u16.bin": (491266, "bf236e4ff813638fb346f87959f60412a77f1aa961f63bc414d4d9bc0468955d"),
    "small-u8-json.bin": (10824, "f690ada9c3b7fb549a7e8fd3fb215019497a3dc00c0592dee1e9f7833211da18"),
    "small-u8.bin": (1026, "ff5b6621c9fad17ba96cb0a4e02c1b652a5e4fbbe6be200eef116eba422e9c25"),
    "chars.bin": (716615, "6e5dc8eabde7c951a938e6fbcf8a4ae06cc24abd89650438a17742bde96d7b81"),
    "chars-js.bin": (188384, "bb4facf081fb001704148e5dd380fb26db76461169d570ca4784a7dfa9413dfa"),
    "chars-json.bin": (3399176, "f3fedbe797dcd339111ed6a73d00c52af91cd7ba083d3c25fdf2748e616134d8"),
    # Prettify now closes a string after an escaped backslash. The U+005C
    # frame gains 18 UTF-16 units of indentation. Compact JSON is unchanged.
    "chars-utf16.bin": (13631614, "fd8950b78bf04ebe124720fbf2afbecf366eacc207c9a7c50358f9028a9db3e6"),
}


def compare(root, oracle, release):
    with tempfile.TemporaryDirectory(prefix="biser-units-", dir=root/".artifacts") as folder:
        folder = Path(folder)
        exe = folder / ("biser.exe" if sys.platform == "win32" else "biser")
        check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={release/'libdbreeze.rlib'}",
                    "-L", f"dependency={release/'deps'}", "-o", str(exe), str(root/"tools/biser.rs")], cwd=root)
        check_call(["dotnet", str(oracle), "biser", "write", str(folder/"net")], cwd=root)
        check_call([str(exe), str(folder)], cwd=root)
        check_call(["dotnet", str(oracle), "biser", "read", str(folder/"rust")], cwd=root)
        for engine in ("net", "rust"):
            for name, expected in FILES.items():
                with (folder / engine / name).open("rb") as stream:
                    h = hashlib.sha256()
                    for block in iter(lambda: stream.read(1024 * 1024), b""):
                        h.update(block)
                    digest = h.hexdigest()
                    size = stream.tell()
                if (size, digest) != expected:
                    sys.exit(f"Review Biser {engine}/{name}: {size} bytes, SHA-256 {digest}")

    rows = {}

    def record(owner, signature, rust, count, calls, *files):
        module = "utils::biser::" + ("json::" if owner.startswith("Json") else "")
        path = " / ".join(module + owner + "::" + method for method in calls)
        if "Utf16Unit" in rust:
            path += " + utils::biser::Utf16Unit"
        rows["DBreeze.Utils.Biser+" + owner, signature] = [
            path, rust, str(count), ",".join(files), ",".join(FILES[name][1] for name in files)]

    for clr, method, rust, count in [
        ("Boolean", "Bool", "bool", 2),
        ("Byte", "Byte", "u8", 256),
        ("SByte", "SByte", "i8", 256),
        ("UInt16", "UShort", "u16", 65536),
        ("Int16", "Short", "i16", 65536),
        ("Char", "Char", "Utf16Unit", 65536),
    ]:
        for prefix in ("", "Json"):
            enc, dec = prefix + "Encoder", prefix + "Decoder"
            if clr == "Char":
                files = ("chars-json.bin", "chars-utf16.bin") if prefix else ("chars.bin",)
            else:
                files = (f"small-{rust}-json.bin" if prefix else f"small-{rust}.bin",)
            for nullable in (False, True):
                name = f"System.Nullable`1[System.{clr}]" if nullable else clr
                kind = f"Option<{rust}>" if nullable else rust
                getter = f"Get{method}_NULL" if nullable else f"Get{method}"
                record(enc, f"{enc} Add({name})", kind, count, ("add" if not prefix else "push",), *files)
                if prefix:
                    record(enc, f"{enc} Add(System.String, {name})", kind, count, ("add",), *files)
                reader = "get"
                if not prefix and clr in ("UInt16", "Boolean"):
                    reader = "get_" + ("nullable_" if nullable else "") + method.lower() + "_net8"
                record(dec, f"{name} {getter}()", kind, count, (reader,), *files)
    record("Encoder", "Encoder JSAdd(System.String)", "UTF-16", 65536,
           ("js_add_string", "js_add_utf16"), "chars-js.bin")
    record("Decoder", "System.String JSGetString()", "UTF-16", 65536,
           ("js_get_string", "js_get_utf16"), "chars-js.bin")
    if len(rows) != 62:
        sys.exit("Review Biser scalar overload inventory")
    print(f"Verified {len(rows)} Biser methods against {len(FILES)} SHA-256 values")
    return rows
