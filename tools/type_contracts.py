"""Audit CLR type metadata and compile concrete Rust equivalents as an external consumer."""
from collections import defaultdict
from hashlib import sha256
import sys
import json
from subprocess import run


def build_public_index(root, target):
    """Keep cargo doc's package scan independent of databases under .artifacts."""
    from pathlib import Path
    from shutil import copy2, copytree
    from subprocess import check_call
    from tempfile import TemporaryDirectory

    # Only rustdoc uses this temporary tree. Cargo's documentation cache
    # considers the newest source timestamp, even across package paths.
    # Touch the copy to invalidate the index after deletions or a checkout.
    with TemporaryDirectory(prefix="api-doc-", dir=root / ".artifacts") as tmp:
        package = Path(tmp)
        for file in ("Cargo.toml", "Cargo.lock", "README.md", "benches/crud.rs"):
            (package / file).parent.mkdir(exist_ok=True)
            copy2(root / file, package / file)
        copytree(root / "src", package / "src")
        (package / "src/lib.rs").touch(exist_ok=True)
        check_call(["cargo", "doc", "--no-deps", "--lib", "--locked", "--offline",
                    "--manifest-path", str(package / "Cargo.toml"), "--target-dir", str(target)],
                   cwd=root)
    return target / "doc/dbreeze"


def check_rust_paths(rows, public, signatures):
    """Check all saved Rust alternatives, including adapters and FileKind arguments."""
    import re

    exported = {full for entries in public.values() for full, _, _ in entries}
    native = set("String Drop u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 char bool Vec<u8>".split())
    # Module paths are also compiled by declarations(). The converter table
    # spells its scalar types relative to dbreeze::data_types.
    modules = {"user_tables", "utils::compression", "utils::biser"}
    short = {"DateTime", "Decimal", "Guid", "DbAscii", "DbUtf8", "DbUnicode"}

    def present(path):
        if path in native or path in modules or path in exported:
            return True
        if path in short:
            return "data_types::" + path in exported
        option = re.fullmatch(r"Option<([\w:]+)>", path)
        if option:
            return present(option[1])
        wrapper = re.fullmatch(r"data_types::DbText<(DbAscii|DbUnicode|DbUtf8)>(::\w+)?", path)
        if wrapper:
            return present(wrapper[1]) and present("data_types::DbText" + (wrapper[2] or ""))
        owner, _, member = path.rpartition("::")
        return owner in exported and member in signatures(owner.split("::")[-1])

    targets = set()
    for i, row in enumerate(rows[1:], 1):
        for part in re.split(r" / | \+ ", row.split("\t", 2)[1]):
            match = re.fullmatch(r"([^()]+)(?: \((remote::FileKind::\w+)\))?", part)
            if not match:
                sys.exit(f"Review mapping syntax at export {i}: {part}")
            for path in filter(None, match.groups()):
                if path not in targets and not present(path):
                    sys.exit(f"Unknown Rust target at export {i}: {path}")
                targets.add(path)
    return len(targets)


def load_types(path):
    rows = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        owner, *shape = line.split("\t")
        if owner in rows or len(shape) != 4:
            sys.exit(f"Review reflected type {line}")
        rows[owner] = [value or "-" for value in shape]
    return rows


def declarations(shape_file, samples_file, rustdoc):
    actual = load_types(shape_file)
    samples = samples_file.read_text(encoding="utf-8").splitlines()
    if len(actual) != 94 or len(samples) != 95:
        sys.exit("Review type inventory")
    metadata = {}
    checks = ["#[allow(dead_code, unused_imports)]", "mod public_types {"]
    for index, line in enumerate(samples[1:]):
        owner, clr_kind, base, interfaces, args, rust_kind, examples = line.split("\t")
        if actual.pop(owner, None) != [clr_kind, base, interfaces, args]:
            sys.exit(f"Review CLR base type, interfaces or constraints of {owner}")
        metadata[owner] = [clr_kind, base, interfaces, args, rust_kind, examples]
        for j, example in enumerate(examples.split("|")):
            path = example.partition("<")[0]
            if rust_kind != "module":
                item = path.rsplit("::", 1)[-1]
                if not any((p, k) == (path, rust_kind) for p, k, _ in rustdoc.get(item, [])):
                    sys.exit(f"Review Rust {rust_kind} for {owner}: {path}")
            label = f"Type{index}_{j}"
            if rust_kind == "module":
                checks.append(f"use dbreeze::{example} as {label};")
            elif rust_kind == "trait":
                checks.append(f"fn check_{index}_{j}<T: dbreeze::{example}>() {{}}")
            else:
                checks.append(f"type {label} = dbreeze::{example};")
    checks += [
        "fn implemented() {",
        "    use dbreeze::{liana_trie, storage, text_search, exceptions};",
        "    fn storage_impl<T: storage::Storage>() {}",
        "    fn root<T: liana_trie::TrieRootNode>() {}",
        "    root::<liana_trie::LTrieRootNode<'static>>();",
        "    root::<liana_trie::LTrieRootEditor<'static>>();",
        "    root::<liana_trie::Net8LTrieRootNode<'static>>();",
        "    fn participant<T: liana_trie::Transactable>() {}",
        "    fn cipher<T: text_search::TextStreamCrypto>() {}",
        "    fn error<T: std::error::Error>() {}",
        "    storage_impl::<storage::StorageLayer>();",
        "    participant::<liana_trie::LTrie>();",
        "    cipher::<text_search::WabiStreamCrypto>();",
        "    error::<exceptions::DBreezeException>();",
        "    error::<exceptions::TableNotOperableException>();",
        "}",
        "}",
    ]
    return metadata, checks


def check_static_type(root, debug, deps):
    """The net8.0 class exports no members. An external Rust caller cannot instantiate it."""
    path = root / ".artifacts/xml_construction.rs"
    path.write_text("use dbreeze::data_types::XmlSerializator;\n"
                    "pub fn create() { let _instance = XmlSerializator {}; }\n", encoding="utf-8")
    result = run(["rustc", "--edition=2024", "--crate-type=lib", "--emit=metadata",
                  "--error-format=json", "--extern", f"dbreeze={debug/'libdbreeze.rlib'}",
                  *deps, "--out-dir",str(path.parent),str(path)],
                 cwd=root, capture_output=True, text=True, encoding="utf-8")
    diagnostics = [json.loads(line) for line in result.stderr.splitlines()]
    if result.returncode == 0 or not any("XmlSerializator" in d["message"] and
            "private" in d["message"] and d["level"]=="error" for d in diagnostics):
        sys.exit(f"Review public XmlSerializator construction {result.stderr}")


TYPE_COLUMNS = ["clr_kind", "clr_base_or_underlying", "clr_interfaces", "clr_generic_parameters",
                "rust_kind", "rust_samples", "declared_members", "covered_members", "members_sha256"]


def check_saved(rows, samples_file):
    """Recompute declared-member counts and hashes from the saved evidence."""
    header = rows[0].split("\t")
    if header[-len(TYPE_COLUMNS):] != TYPE_COLUMNS:
        sys.exit("Unexpected API type metadata columns")
    metadata = {}
    for line in samples_file.read_text(encoding="utf-8").splitlines()[1:]:
        owner, *shape = line.split("\t")
        if owner in metadata or len(shape) != 6:
            sys.exit(f"Review saved type declaration {owner}")
        metadata[owner] = shape
    raw = []
    for index, line in enumerate(rows):
        if line.count("\t") + 1 != len(header):
            sys.exit(f"Wrong column count in API catalog at row {index+1}")
        raw.append(line.rsplit("\t", len(TYPE_COLUMNS))[0])
    expected = attach(raw, metadata)
    for index, (saved, computed) in enumerate(zip(rows, expected)):
        if saved != computed:
            owner = saved.split("\t", 4)[3]
            sys.exit(f"Stale API type metadata for {owner} at row {index+1}")


def attach(out, metadata):
    """Derive type coverage from all declared members. Preserve per-member evidence."""
    header = TYPE_COLUMNS
    result = [out[0] + "\t" + "\t".join(header)]
    members = defaultdict(list)
    for line in out[1:]:
        status, _, kind, owner, *_ = line.split("\t", 4)
        if owner not in metadata:
            sys.exit(f"Unknown member owner {owner}")
        if kind != "Type":
            members[owner].append((status, line))
    def complete(owner):
        # Base members are declared under a different owner. Do not mark a
        # derived class complete while its public DBreeze base is partial.
        base = metadata[owner][1]
        rows = members[owner]
        return (any(s in ("verified", "constant") for s, _ in rows)
                and all(s in ("verified", "constant", "idiom") for s, _ in rows)
                and (base not in metadata or complete(base)))

    seen = set()
    for line in out[1:]:
        status, rust, kind, owner, rest = line.split("\t", 4)
        if kind != "Type":
            result.append(line + "\t-" * len(header))
            continue
        if owner in seen:
            sys.exit(f"Duplicate type {owner}")
        seen.add(owner)
        fields = metadata[owner]
        samples = {s.partition("<")[0] for s in fields[-1].split("|")}
        if rust.split(" / ")[0] not in samples:
            sys.exit(f"Missing Rust type sample for {owner} {rust}")
        children = members[owner]
        covered = sum(s in ("verified", "constant", "idiom") for s, _ in children)
        # A marker and a static namespace have no CLR members to aggregate.
        # Require explicit structural checks and evidence for each empty type.
        marker = owner == "DBreeze.Tries.ITrieRootNode"
        static_xml = owner == "DBreeze.Utils.XmlSerializator"
        if marker or static_xml:
            expected = ["interface", "-", "-", "-", "trait", "liana_trie::TrieRootNode"] if marker else [
                "static", "System.Object", "-", "-", "struct", "data_types::XmlSerializator"]
            if fields != expected or children:
                sys.exit(f"Review empty type {owner}")
            if marker:
                row = dict(zip(out[0].split("\t"), line.split("\t")))
                if not all(row["participant_"+k]!="-" for k in ("records","sha256")) or (
                        "interface" not in row["participant_groups"].split(",")):
                    sys.exit(f"Review marker dispatch {owner}")
            status="verified"
        elif complete(owner):
            status = "verified"
        elif status != "partial":
            sys.exit(f"Type marked complete with incomplete member evidence {owner}")
        digest = sha256("\n".join(row for _, row in children).encode()).hexdigest() if children else "-"
        result.append("\t".join([status, rust, kind, owner, rest, *fields, str(len(children)),
                                 str(covered), digest]))
    if seen != metadata.keys():
        sys.exit(f"Review type coverage {seen ^ metadata.keys()}")
    return result
