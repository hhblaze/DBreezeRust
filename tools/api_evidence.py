"""Tie observations from the accepted DLL to existing public API mappings."""
from collections import defaultdict
import csv
import hashlib
from pathlib import Path
import re

import biser_units
import reference_samples


PROBES = {
    "--surface": {},
    "--text": {"text_writes": "edit", "query_blocks": "query", "wabi_cases": "wabi"},
    "--mutations": {"mutation_cases": "mutation"},
    "--vectors": {"vector_members": "vector"},
    "--journal": {"journal_cases": "journal"},
    "--commander": {"commander_cases": "commander"},
    "--storage": {"storage_cases": "storage", "participant_cases": "participant"},
    "--scheme": {"scheme_cases": "scheme", "table_masks": "mask"},
    "--biser": {"varint_fields": "varint", "proto_fields": "proto", "binary_fields": "binary", "frames": "frame"},
    "--biser-json": {"json_writes": "json_write", "json_reads": "json_read"},
    "--gzip": {"gzip_cases": "gzip"},
    "--formats": {"serialized_cases": "serialized", "brotli_cases": "br"},
    "--rows": {"crud_cases": "crud", "partial_cases": "partial", "row_cases": "row",
               "iteration_cases": "iteration"},
    "--objects": {"collection_cases": "collection", "sorter_cases": "sorter", "block_links": "block",
                  "identity_cases": "identity", "object_members": "object"},
    "--nested": {"nested_members": "nested"},
    "--engine": {"engine_status": "engine"},
    "--backup": {"backup_cases": "ibp"},
    "--converters": {"marker_cases": "marker", "convert_back": "back", "boxed_fields": "boxed",
                     "enum_fields": "enum", "exception_fields": "exception"},
    "--encoding": {"byte_actions": "action", "decimal_fields": "decimal", "text_fields": "text",
                   "clr_text": "clr"},
    "--structures": {"resource_cases": "resource", "tree_cases": "tree", "multikey_cases": "tuple"},
    "--optional": {"utility_cases": "utility", "sync_cases": "sync", "js_fields": "js"},
}
DOMAINS = {name: domain for probes in PROBES.values() for name, domain in probes.items()}
# Opening the owning engine recovers decisions. The public constructor
# shares an existing remote owner and refuses a different transport.
JOURNAL_OPEN = {("DBreeze.DBreezeEngine", "Void .ctor(System.String)"),
                ("DBreeze.DBreezeRemoteEngine", "Void .ctor(DBreeze.DBreezeConfiguration)")}
JOURNAL = {
    ".ctor": ["open", "shared", "redirect", "live-failure", "remote-reset", "remote-reopen",
              "reset-error", "reset-redirect", "route", "compact"],
    "GetTransactionNumber": ["open", "group", "numbers", "closed", "remote-reset"],
    "AddTableForTransaction": ["group", "name", "bad-target", "late", "closed", "remote-reset", "compact"],
    "FinishTransaction": ["group", "name", "retry", "late", "closed", "remote-reset", "compact"],
    "RemoveTransactionFromDictionary": ["group", "name", "closed"],
    "Dispose": ["open", "shared", "closed", "live-failure", "remote-reopen", "reset-error"],
}
RESTORE = ["restore-input", "main-restore", "restore-check", "restore-ended", "restore-probe",
           "restore-view", "write-restore", "restore-parallel", "missing-donor"]
ARCHIVED_RESTORE = RESTORE[:-1] + [
    "restore-life", "restore-replay", "restore-path", "restore-reverse", "restore-read",
    "restore-branches", "restore-branch-read", "restore-widths", "restore-width-read",
    "restore-live", "restore-counts",
]
ROOT = Path(__file__).resolve().parents[1]


def call_sites(rows, probes, access):
    """Fingerprint actual IL callers independently from runtime observations."""
    if len(probes) != len(rows) - 1:
        raise ValueError("Incomplete call site inventory")
    by_type = defaultdict(list)
    updated = [rows[0]]
    header = rows[0].split("\t")
    callers, accessors = (header.index(name) for name in ("static_net_probes", "net_accessors"))
    pending = dict(access)
    for row, probe in zip(rows[1:], probes):
        fields = row.split("\t")
        kind, owner, signature, parameters = fields[2:6]
        entry = pending.pop((owner, signature), {}) if kind in ("Property", "Event") else {}
        if entry:
            if {s for names in entry.values() for s in names.split(",")} != set(probe.split(",")):
                raise ValueError(("Inconsistent accessor references", owner, signature))
        elif kind in ("Property", "Event"):
            raise ValueError(("Missing accessor references", owner, signature))
        refs = " / ".join(f"{op}={entry[op]}" for op in sorted(entry)) or "-"
        fields[callers], fields[accessors] = probe, refs
        updated.append("\t".join(fields))
        by_type[owner].append("\t".join((kind, signature, parameters, probe, refs)))
    if pending:
        raise ValueError(("Unmapped accessors", list(pending)))
    manifest = ["declaring_type\texports\tsha256"]
    for owner, records in sorted(by_type.items()):
        digest = hashlib.sha256("\n".join(records).encode()).hexdigest()
        manifest.append(f"{owner}\t{len(records)}\t{digest}")
    return updated, manifest


def apply_call_sites(rows, probes, access, root=ROOT):
    updated, manifest = call_sites(rows, probes, access)
    expected = (root / "tools/api-1.145-sites.tsv").read_text(encoding="utf-8").splitlines()
    if expected != manifest:
        changed = sorted({row.split("\t")[0] for row in set(manifest) ^ set(expected)})
        raise ValueError(("Review 1.147 IL callers by declaring type", changed))
    return updated


def recorded(root=ROOT):
    data = {domain: {} for domain in DOMAINS.values()}
    # Reuse fixtures checked against the accepted DLL without duplicating them.
    for domain in ("commander", "storage", "participant", "resource", "tree", "tuple",
                   "gzip", "serialized", "br", "sync"):
        data[domain] = reference_samples.recorded(domain, root)
    with (root / "tools/api-1.145.tsv").open(encoding="ascii", newline="") as file:
        rows = csv.reader(file, delimiter="\t")
        if next(rows) != ["domain", "group", "records", "sha256"]:
            raise ValueError("Unexpected 1.147 API evidence header")
        for domain, group, count, h in rows:
            if (group in data[domain] or not re.fullmatch(r"[1-9][0-9]*", count)
                    or not re.fullmatch(r"[0-9a-f]{64}", h)):
                raise ValueError(("Invalid 1.147 API evidence", domain, group))
            data[domain][group] = count, h
    # 1.146 calls RequireIdle before deleting a name. The two null-name
    # calls in each group now fail. Keep the 1.145 fixture immutable.
    for mode in ("memory", "disk", "remote"):
        group = mode + "-delete"
        before, after = (
            ("74975d42066fcb8307392a1fe31124faf0426f74a8718dffcc56a607cedc5fc8",
             "0964c3a3e28bb722ff8d59c2109c5419f8d0a32303f20ed52d6a90fc2ac27683")
            if mode == "disk" else
            ("b3a8d90a60a0ea74a319ce534cbcc27d7a34a1b08d32069d2fe917a16f8c5734",
             "12a9802f764f4e44720fe82870495c83157126c946454271bd63d59b8be0b536")
        )
        if data["scheme"][group] != ("624", before):
            raise ValueError(("Review archived 1.145 delete evidence", group))
        data["scheme"][group] = "624", after
    return data


def check(domain, observations, *, cycles_only=False):
    expected = recorded()[domain]
    if cycles_only:
        expected = {key: value for key, value in expected.items()
                    if key.startswith(("cycle-", "mixed-"))}
    if not expected or expected.keys() != observations.keys():
        raise ValueError(("1.147 API evidence groups", domain, expected.keys() ^ observations.keys()))
    for group, value in expected.items():
        if value != observations[group]:
            raise ValueError(("1.147 API evidence mismatch", domain, group, value, observations[group]))
    print(f"PASS 1.149 {domain} records and hashes for {len(expected)} groups")


# Recovery of failed placements, owner release and remote file retention used
# to be asserted by engine_status but omitted from its returned digests.
ENGINE_GUARDS = {
    ("DBreeze.DBreezeConfiguration",
     "System.Collections.Generic.Dictionary`2[System.String,System.String] AlternativeTablesLocations"): ["route"],
    ("DBreeze.DBreezeEngine", "Void .ctor(System.String)"): ["route"],
    ("DBreeze.DBreezeEngine", "DBreeze.Scheme Scheme"): ["route"],
    ("DBreeze.Transactions.Transaction", "Int32 ManagedThreadId"): ["released"],
    ("DBreeze.DBreezeEngine", "DBreeze.Transactions.Transaction GetTransaction()"): ["released"],
    ("DBreeze.DBreezeConfiguration",
     "DBreeze.Storage.RemoteInstance.IRemoteInstanceCommunicator RICommunicator"): ["shadow", "channel-name"],
    ("DBreeze.DBreezeRemoteEngine", "DBreeze.Scheme Scheme"): ["shadow", "channel-name"],
    ("DBreeze.DBreezeRemoteEngine", "DBreeze.Transactions.Transaction GetTransaction()"): ["shadow", "channel-name"],
}


def engine_groups(key, groups):
    guards = ENGINE_GUARDS.get(key, [])
    return groups + [name for name in guards if name not in groups]


def vector_groups(signature, names):
    """Project the 1.147 fixtures onto their actual vector operations."""
    operation = signature.partition("(")[0].split()[-1].partition("[")[0]
    groups = list(names)
    if operation == "VectorsRemove":
        # The empty-point probe now retries a valid insert.
        groups = [g for g in groups if g != "empty-point"]
        if "marks-commit" not in groups:
            groups.append("marks-commit")
    elif operation == "VectorsInsert" and "Double[]" in signature:
        # Codec settings and their rejected-insert retry exercise f32 only.
        groups = [g for g in groups if g not in ("quant", "boundary", "after", "ieee-quant")]
    elif operation in ("VectorsInsert", "VectorsGetAll", "VectorsCount"):
        if operation == "VectorsCount" and "boundary" not in groups:
            groups.extend(("boundary", "after"))
        if "bounds-add" not in groups:
            groups.append("bounds-add")
    return groups


SCHEME = {
    ".ctor": ("new_net8", "constructor"),
    "Dispose": ("dispose", "constructor"),
    "IfUserTableExists": ("if_user_table_exists_net8", "constructor lookup rename delete utf16"),
    "GetUserTableNamesStartingWith": ("get_user_table_names_starting_with_net8", "constructor lookup rename delete utf16"),
    "GetTablePathFromTableName": ("get_table_path_from_table_name_net8", "constructor lookup rename delete utf16"),
    "RenameTable": ("rename_table_net8", "constructor validation rename utf16"),
    "DeleteTable": ("delete_table_net8", "constructor delete utf16"),
}


def scheme_groups(method):
    labels = SCHEME[method][1].split()
    return (["null"] if method == ".ctor" else []) + [
        mode + "-" + label for mode in ("memory", "disk", "remote") for label in labels]


ARCHIVED_COPY = ["graph", "object-graph", "array-graph", "jagged", "rectangular", "rectangular-bounds",
                 "reference-bounds", "reference-parents", "plain-object"]


# These three fixed-width streams predate the grouped *_records format.
# Keep the old digest as an explicit guard against reassigning a method.
SCALAR_STREAMS = {
    "f64": ("524288", "c49fa11b5565d2374b178c45e60828d3239eac7b58e602dea6e72932cbdb4880",
            "e80af2d487cd688ac52bf1e263b6aa4f9accc5a56b0f1842b678cf78a4906f50"),
    "pointer": ("134546", "7bfbc546b7f834118f2e85a4bfc139cbbd969e117188fcb9dd8a973a740c5128",
                "6ee3360224c4376b3e582a593635fd23cb2b7114a12f60463aa5fbce382c8179"),
    "text": ("385", "ed5398aa88ed3c33743c36412d10408139046bb199acf6e8e38f42c869942107",
             "1290e728b6d1adbe237d3b3592764cc2c0a11f2e8ab89e4506184a8b4b82d54f"),
}
SCALAR_OPERATIONS = {
    "Byte[] To_10_bytes_array_BigEndian(System.Nullable`1[System.Double])": "f64",
    "Byte[] To_9_bytes_array_BigEndian(Double)": "f64",
    "Double To_Double_BigEndian(Byte[])": "f64",
    "System.Nullable`1[System.Double] To_Double_BigEndian_NULL(Byte[])": "f64",
    "Boolean _IfPointerIsEmpty(Byte[], UInt16)": "pointer",
    "Boolean _IfDynamicDataPointerIsEmpty(Byte[])": "pointer",
    "Int32 IndexOfStringInByteArray(Byte[], System.String, System.Text.Encoding)": "text",
    "Int32 indexOfStringInByteArray(Byte[], System.String, System.Text.Encoding)": "text",
}
TREE = "data_structures::Net8DataAsTree::"
CONCURRENT = "utils::multi_key::MultiKeyConcurrentSortedDictionary::"
HISTORICAL_TREE = "data_structures::DataAsTree::add_nodes / " + TREE + "add_nodes / " + TREE + "add_nodes_enumerable"
ADAPTERS = {
    ("DBreeze.DataStructures.DataAsTree", "Void AddNodes(System.Collections.Generic.IEnumerable`1[DBreeze.DataStructures.DataAsTree])"):
        (HISTORICAL_TREE, HISTORICAL_TREE + " / " + TREE + "try_add_nodes_with"),
    ("DBreeze.Utils.MultiKeyConcurrentSortedDictionary`2", "Byte[] Serialize()"):
        (CONCURRENT + "serialize / " + CONCURRENT + "serialize_net8",
         CONCURRENT + "serialize / " + CONCURRENT + "serialize_snapshot_net8"),
}


def update_method(fields, indices, pending):
    if fields[2] != "Method":
        return
    owner, signature = fields[3:5]
    key = owner, signature
    if key in ADAPTERS:
        old, current = ADAPTERS[key]
        if fields[1] not in (old, current):
            raise ValueError(("Unknown Rust adapter", key, fields[1]))
        fields[1] = current
    elif owner == "DBreeze.Utils.BytesProcessing" and signature in SCALAR_OPERATIONS:
        group = SCALAR_OPERATIONS[signature]
        stream = "float" if group == "f64" else "relation"
        if stream == "relation" and fields[indices["relation_group"]] != group:
            raise ValueError(("Unexpected relation", signature))
        count, old, current = SCALAR_STREAMS[group]
        sha = indices[stream + "_sha256"]
        if fields[indices[stream + "_cases"]] != count or fields[sha] not in (old, current):
            raise ValueError(("Unexpected scalar evidence", signature, fields[sha]))
        fields[sha] = current
    else:
        return
    if key not in pending:
        raise ValueError(("Duplicate method for 1.147 update", key))
    pending.remove(key)


def projected_rows(rows, root=ROOT):
    """Apply 1.147 records and digests in memory before deriving per-type hashes."""
    data = recorded(root)
    header = rows[0].split("\t")
    columns = {}
    for domain in data:
        group = domain + ("_groups" if domain + "_groups" in header else "_group")
        columns[domain] = (header.index(group), header.index(domain + "_records"),
                           header.index(domain + "_sha256"))
    used = {domain: set() for domain in data}
    members = 0
    indices = {name: i for i, name in enumerate(header)}
    pending = set(ADAPTERS) | {("DBreeze.Utils.BytesProcessing", name) for name in SCALAR_OPERATIONS}
    biser_files, biser_digest = header.index("biser_files"), header.index("biser_sha256")
    projected = [rows[0]]
    for row in rows[1:]:
        fields = row.split("\t")
        matched = False
        update_method(fields, indices, pending)
        if fields[biser_files] != "-":
            files = fields[biser_files].split(",")
            fields[biser_digest] = ",".join(biser_units.FILES[name][1] for name in files)
        for domain, (groups, counts, hashes) in columns.items():
            if domain == "journal" and (fields[3], fields[4]) in JOURNAL_OPEN:
                fields[groups] = "recover,order"
            if fields[groups] == "-":
                continue
            names = fields[groups].split(",")
            if domain == "utility" and fields[3] == "DBreeze.Utils.DeepCopyByExpressionTrees":
                if names != ARCHIVED_COPY or fields[0] != "partial" or fields[2] != "Method":
                    raise ValueError(("Unknown CLR copy mapping", fields[4], names))
                fields[groups] = fields[counts] = fields[hashes] = "-"
                continue
            if domain == "journal" and fields[3] == "DBreeze.Transactions.TransactionsJournal":
                method = fields[4].partition("(")[0].split()[-1]
                names = JOURNAL[method]
                fields[groups] = ",".join(names)
            if (domain == "commander" and fields[3] == "DBreeze.Storage.RemoteInstance.RemoteTablesHandler"
                    and fields[4].startswith("Byte[] ParseProtocol(")):
                server = sorted(g for g in data[domain] if g.startswith("server-"))
                if names not in (server, [g for g in server if g != "server-recovery"]):
                    raise ValueError(("Unknown server groups", names))
                names = server
                fields[groups] = ",".join(names)
            if (domain == "tree" and fields[3] == "DBreeze.DataStructures.DataAsTree"
                    and " AddNode(" in fields[4] and "overflow" not in names):
                names.append("overflow")
                fields[groups] = ",".join(names)
            if domain == "scheme":
                method = fields[4].partition("(")[0].split()[-1]
                updated = scheme_groups(method)
                if names not in (updated, [g for g in updated if not g.endswith("-utf16")]):
                    raise ValueError(("Unknown scheme groups", method, names))
                names = updated
                fields[groups] = ",".join(names)
            if domain == "engine":
                names = engine_groups((fields[3], fields[4]), names)
                fields[groups] = ",".join(names)
            if domain == "vector":
                names = vector_groups(fields[4], names)
                fields[groups] = ",".join(names)
            if domain == "mutation" and fields[4].startswith("Void RestoreTableFromTheOtherFile("):
                if names not in (ARCHIVED_RESTORE, RESTORE):
                    raise ValueError(("Unknown restore groups", names))
                names = RESTORE
                fields[groups] = ",".join(names)
            if len(names) != len(set(names)) or any(name not in data[domain] for name in names):
                raise ValueError(("1.147 API evidence mapping", domain, fields[groups]))
            used[domain].update(names)
            matched = True
            fields[counts] = ",".join(data[domain][name][0] for name in names)
            fields[hashes] = ",".join(data[domain][name][1] for name in names)
        members += matched
        projected.append("\t".join(fields))
    if pending:
        raise ValueError(("Missing 1.147 methods", pending))
    for domain, actual in used.items():
        if not actual or actual != data[domain].keys():
            raise ValueError(("1.147 API evidence coverage", domain, actual ^ data[domain].keys()))
    groups = sum(len(records) for records in data.values())
    samples = sum(int(count) for records in data.values() for count, _ in records.values())
    print(f"Expected 1.147 evidence: {groups} groups, {samples} samples linked to {members} API entries")
    for domain, records in data.items():
        print(f"  {domain}: {len(records)} groups, {sum(int(n) for n, _ in records.values())} samples")
    return projected
