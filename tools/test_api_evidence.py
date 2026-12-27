"""Fast checks for the 1.147 API inventory and WABI acceptance tests."""
from contextlib import redirect_stdout
from io import StringIO
import runpy
import unittest
from unittest.mock import patch

import api_evidence
import mutation_cases
import nested_members
import scheme_cases
import table_masks
import text_cycles
import type_contracts
import vector_members


class EvidenceTests(unittest.TestCase):
    def test_api_help_and_invalid_options_never_launch_probes(self):
        script = str(api_evidence.ROOT / "tools/api.py")
        for args in (["--help"], ["-h"], ["--surfac"], ["--surface", "--write"]):
            output = StringIO()
            with self.subTest(args=args), patch("sys.argv", [script, *args]), \
                    patch("subprocess.check_output", side_effect=AssertionError("unexpected tool invocation")), \
                    redirect_stdout(output), self.assertRaises(SystemExit) as result:
                runpy.run_path(script, run_name="__main__")
            if args[0] in ("--help", "-h"):
                self.assertEqual(result.exception.code, 0)
                for flag in api_evidence.PROBES:
                    self.assertIn(flag, output.getvalue())
            else:
                self.assertNotEqual(result.exception.code, 0)

    def test_only_reviewed_evidence_columns_are_replaced(self):
        path = api_evidence.ROOT / "_docs/api-map.tsv"
        rows = [line.rsplit("\t", len(type_contracts.TYPE_COLUMNS))[0]
                for line in path.read_text(encoding="utf-8").splitlines()]
        expected = api_evidence.projected_rows(rows)
        self.assertEqual(len(expected), len(rows))
        self.assertEqual(expected, api_evidence.projected_rows(expected))
        header = rows[0].split("\t")
        changed = {header[i] for old, new in zip(rows, expected) if old != new
                   for i, (a, b) in enumerate(zip(old.split("\t"), new.split("\t"))) if a != b}
        self.assertEqual(changed, {"edit_records", "edit_sha256", "query_sha256",
                                   "mutation_groups", "mutation_records", "mutation_sha256",
                                   "vector_groups", "vector_records", "vector_sha256",
                                   "journal_groups", "journal_records", "journal_sha256",
                                   "commander_groups", "commander_records", "commander_sha256",
                                   "storage_sha256", "participant_sha256", "resource_sha256",
                                   "tree_groups", "tree_records", "tree_sha256", "tuple_sha256",
                                   "scheme_groups", "scheme_records", "scheme_sha256", "mask_sha256",
                                   "biser_sha256", "binary_sha256", "proto_sha256", "varint_sha256", "frame_sha256",
                                   "json_read_sha256", "json_write_sha256", "serialized_sha256",
                                   "br_sha256", "gzip_sha256", "crud_sha256", "partial_sha256",
                                   "row_sha256", "iteration_sha256", "collection_sha256",
                                   "sorter_sha256", "block_sha256", "identity_sha256",
                                   "object_sha256", "nested_sha256", "engine_groups", "engine_records",
                                   "engine_sha256", "boxed_sha256", "marker_sha256", "exception_sha256",
                                   "action_sha256", "js_sha256", "sync_sha256", "utility_groups",
                                   "utility_records", "utility_sha256", "rust",
                                   "float_sha256", "relation_sha256"})
        updates = [row for row in expected if "Void RestoreTableFromTheOtherFile(" in row]
        self.assertEqual(len(updates), 1)
        self.assertEqual(updates[0].split("\t")[header.index("mutation_groups")].split(","),
                         api_evidence.RESTORE)

    def test_prettify_updates_only_six_char_file_digests(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        header = rows[0].split("\t")
        digest, files = (header.index(name) for name in ("biser_sha256", "biser_files"))
        changed = []
        for before, after in zip(rows, api_evidence.projected_rows(rows)):
            old, new = before.split("\t"), after.split("\t")
            if old[digest] == new[digest]:
                continue
            self.assertEqual(new[files], "chars-json.bin,chars-utf16.bin")
            self.assertEqual(old[digest].split(",")[0], new[digest].split(",")[0])
            self.assertIn("Char", new[4])
            changed.append(new[3].split("+")[-1])
        self.assertEqual(changed.count("JsonEncoder"), 4)
        self.assertEqual(changed.count("JsonDecoder"), 2)
        self.assertEqual(len(changed), 6)

    def test_scalar_streams_are_bound_to_exact_overloads(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        header = rows[0].split("\t")
        changed = []
        for before, after in zip(rows, api_evidence.projected_rows(rows)):
            old, new = before.split("\t"), after.split("\t")
            for c in ("float_sha256", "relation_sha256", "rust"):
                if old[header.index(c)] != new[header.index(c)]:
                    changed.append(c)
                    self.assertEqual(old[0], new[0])
                    if c == "float_sha256":
                        self.assertIn("Double", new[4])
                    elif c == "rust":
                        self.assertTrue(new[1].endswith(("::try_add_nodes_with", "::serialize_snapshot_net8")))
        self.assertEqual([changed.count(k) for k in ("float_sha256", "relation_sha256", "rust")], [4, 4, 2])
        for replacement in ("0" * 64, api_evidence.SCALAR_STREAMS["pointer"][2]):
            bad = [row.replace(api_evidence.SCALAR_STREAMS["f64"][1], replacement) for row in rows]
            with self.assertRaisesRegex(ValueError, "Unexpected scalar evidence"):
                api_evidence.projected_rows(bad)

    def test_call_sites_distinguish_read_and_write_access(self):
        rows = ["status\trust\tkind\tdeclaring_type\tsignature\tparameters\tstatic_net_probes\tnet_accessors",
                "verified\tEngine\tProperty\tDb\tInt32 Count\t-\tOld\tget=Old"]
        probes = ["Read,Write"]
        key = ("Db", "Int32 Count")
        access = {key: {"get": "Read", "set": "Write"}}
        updated, expected = api_evidence.call_sites(rows, probes, access)
        self.assertTrue(updated[1].endswith("\tRead,Write\tget=Read / set=Write"))
        self.assertTrue(rows[1].endswith("\tOld\tget=Old"))
        self.assertEqual((updated, expected), api_evidence.call_sites(updated, probes, access))
        swapped = {key: {"get": "Write", "set": "Read"}}
        self.assertNotEqual(expected, api_evidence.call_sites(rows, probes, swapped)[1])
        for bad in ({}, {key: {"get": "Read"}}, {**access, ("Db", "Other"): {"set": "Write"}}):
            with self.assertRaises(ValueError):
                api_evidence.call_sites(rows, probes, bad)
        with self.assertRaises(ValueError):
            api_evidence.call_sites(rows, [], access)

    def test_engine_failure_guards_are_counted_and_clr_copy_is_historical(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        header = rows[0].split("\t")
        blocks = header.index("engine_groups")
        counts = header.index("engine_records")
        guards = {"route": 3, "released": 1, "shadow": 3, "channel-name": 1}
        seen, copies = {}, []
        for row in api_evidence.projected_rows(rows)[1:]:
            fields = row.split("\t")
            key = tuple(fields[3:5])
            for group, n in zip(fields[blocks].split(","), fields[counts].split(",")):
                if group in guards:
                    self.assertEqual(int(n), guards[group])
                    seen.setdefault(key, []).append(group)
            if fields[3] == "DBreeze.Utils.DeepCopyByExpressionTrees" and fields[2] == "Method":
                self.assertEqual(fields[0], "partial")
                self.assertTrue(fields[1].startswith("utils::DeepCopyByExpressionTrees::"))
                for column in ("utility_groups", "utility_records", "utility_sha256"):
                    self.assertEqual(fields[header.index(column)], "-")
                copies.append(fields[4].split("[")[0])
        self.assertEqual(seen, api_evidence.ENGINE_GUARDS)
        self.assertEqual(copies, ["T CloneByExpressionTree", "T DeepCopyByExpressionTree"])

    def test_tree_overflow_and_multikey_variants_keep_separate_coverage(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        projected = api_evidence.projected_rows(rows)
        header = projected[0].split("\t")
        tree, multi = (header.index(name + "_groups") for name in ("tree", "tuple"))
        checked = []
        families = set()
        for row in projected[1:]:
            fields = row.split("\t")
            if "overflow" in fields[tree].split(","):
                checked.append(fields[4].partition("(")[0].split()[-1])
            for group in fields[multi].split(","):
                if group.endswith("-rows"):
                    families.add(group)
        self.assertEqual(checked, ["AddNode"])
        self.assertEqual(families, {"plain-rows", "sorted-rows", "concurrent-rows"})

    def test_null_delete_rejected_but_empty_name_unchanged(self):
        rows = [b"\x01\x00="] * 624
        rows[256] = rows[263] = b'\x1d\x00!User table "" delete failed!'
        scheme_cases.check_names("memory-delete", iter(rows))
        for index in (256, 263, 264, 271):
            bad = rows.copy()
            bad[index] = rows[264 if index < 264 else 256]
            with self.assertRaises(SystemExit):
                scheme_cases.check_names("disk-delete", iter(bad))

    def test_malformed_name_must_not_reach_a_real_table(self):
        for method in api_evidence.SCHEME:
            names = api_evidence.scheme_groups(method)
            guards = [g for g in names if g.endswith("-utf16")]
            self.assertEqual(len(guards), 0 if method in (".ctor", "Dispose") else 3)
        records = [b"\x00\x00!EncoderFallbackException"] * 5 + [b"\x00\x00!delete"]
        for name in ("guard/\ufffd", "guard/\U00010400", "guard/other"):
            records.extend([b"\x00\x00=1", ("\x00\x00=" + name).encode(), b"\x00\x00=10000001"])
        scheme_cases.check_names("memory-utf16", records * 2)
        for i in [0, 5, 6, 8, 10, 14]:
            wrong = records.copy()
            wrong[i] = b"\x00\x00="
            with self.assertRaises(SystemExit):
                scheme_cases.check_names("disk-utf16", records + wrong)
        with self.assertRaises(SystemExit):
            table_masks.check_names("name", [b"\x01\x00\x01"] * (0xd800 + 1))

    def test_grouped_date_and_dictionary_reads_keep_both_hashes(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        projected = api_evidence.projected_rows(rows)
        col = projected[0].split("\t").index("json_read_group")
        saved = api_evidence.recorded()["json_read"]
        seen = set()
        for row in projected[1:]:
            groups, counts, hashes = row.split("\t")[col:col+3]
            if "," not in groups:
                continue
            seen.add(groups)
            self.assertEqual(list(zip(counts.split(","), hashes.split(","))),
                             [saved[g] for g in groups.split(",")])
        self.assertEqual(seen, {"DateTime,dates", "DateTime-nullable,dates-nullable",
                                "TimeSpan,duration", "dictionary,dictionary-keys"})

    def test_nested_state_rejects_slot_aliases_and_lost_changes(self):
        for row, correct, wrong in [
            (b"slot m 0 0 4 10:0 10:0 10:0 10:0 10:0 10:0", b"10:0", b"10:1"),
            (b"add d 2 ArgumentOutOfRangeException ArgumentOutOfRangeException ArgumentOutOfRangeException 1/1/2",
             b"1/1/2", b"1/1/3"),
            (b"scope r 1 1 DBreezeException 5 3 112 222 333 556", b"5 3", b"5 2"),
            (b"result m 2 0 5 2 112 222 0 556", b"556", b"555"),
            (b"lease d 2 1 3 1 0 12 1", b"0 12", b"1 12"),
        ]:
            nested_members.check_result(row)
            with self.assertRaises(SystemExit):
                nested_members.check_result(row.replace(correct, wrong, 1))

    def test_only_the_handler_parses_recovery_commands(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        projected = api_evidence.projected_rows(rows)
        column = projected[0].split("\t").index("commander_groups")
        handlers = []
        for line in projected[1:]:
            fields = line.split("\t")
            names = fields[column].split(",")
            if "server-recovery" in names:
                handlers.append((fields[3], fields[4]))
                self.assertEqual(len(names), 11)
                self.assertTrue(all(name.startswith("server-") for name in names))
                self.assertEqual(fields[column + 1].split(",")[names.index("server-recovery")], "41")
        self.assertEqual(handlers, [("DBreeze.Storage.RemoteInstance.RemoteTablesHandler",
                                     "Byte[] ParseProtocol(Byte[])")])

    def test_recovery_is_bound_to_real_engine_constructors(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        projected = api_evidence.projected_rows(rows)
        column = projected[0].split("\t").index("journal_groups")
        recovered = set()
        for line in projected[1:]:
            fields = line.split("\t")
            groups = fields[column].split(",")
            if "recover" in groups or "order" in groups:
                self.assertEqual(groups, ["recover", "order"])
                self.assertEqual(fields[2], "Constructor")
                recovered.add(fields[3])
        self.assertEqual(recovered, {"DBreeze.DBreezeEngine", "DBreeze.DBreezeRemoteEngine"})

    def test_vector_evidence_matches_the_operation_and_precision(self):
        names = ["boundary", "after", "quant", "ieee-quant", "width-try"]
        groups = api_evidence.vector_groups
        self.assertEqual(groups("Void VectorsInsert(Double[])", names), ["width-try"])
        self.assertEqual(groups("Void VectorsInsert(Single[])", names), names + ["bounds-add"])
        self.assertEqual(groups("Void VectorsRemove[T](T)", ["empty-point", "marks-write"]),
                         ["marks-write", "marks-commit"])
        self.assertEqual(groups("Int64 VectorsCount[T](T)", ["counts"]),
                         ["counts", "boundary", "after", "bounds-add"])
        self.assertEqual(len(api_evidence.recorded()["vector"]), 59)

    def test_vector_validation_requires_failed_insert_and_unchanged_finite_values(self):
        row = b"ieee-insert special-seed ief-1-0-0 ArgumentException [1/FFC000003F800000] [1/000000003F800000]"
        vector_members.validate_finite([row], 1)
        for bad in (row.replace(b"ArgumentException", b"ok"), row[:-9] + b"00000000]"):
            with self.assertRaises(SystemExit):
                vector_members.validate_finite([bad], 1)

    def test_vector_alias_and_missing_coordinate_are_rejected(self):
        raw = ("[028000000080000000/01,028000000080000001/02,0380000000/03,"
               "048000000000000001/8000000080000000,048000000000000002/8000000080000001,"
               "058000000000000001/04,058000000000000002/05]")
        vector_members.check_local_graph("retry", raw, {1, 2})
        for wrong in (raw.replace("/8000000080000001", "/8000000080000000"),
                      raw.replace("058000000000000002", "058000000000000003")):
            with self.assertRaises(SystemExit):
                vector_members.check_local_graph("retry", wrong, {1, 2})

    def test_hash_count_and_group_set_are_checked(self):
        saved = api_evidence.recorded()["edit"]
        for field in (("0", saved["mixed-commit"][1]), ("168", "0" * 64), None):
            records = saved.copy()
            if field:
                records["mixed-commit"] = field
            else:
                del records["mixed-commit"]
            with self.assertRaises(ValueError):
                api_evidence.check("edit", records)
        with self.assertRaises(ValueError):
            api_evidence.check("edit", dict(saved, duplicate=saved["mixed-commit"]))

    def test_only_complete_cycle_subset_is_accepted(self):
        cycles = {k: v for k, v in api_evidence.recorded()["edit"].items()
                  if k.startswith(("cycle-", "mixed-"))}
        self.assertEqual(len(cycles), 11)
        api_evidence.check("edit", cycles, cycles_only=True)
        del cycles["mixed-boundary"]
        with self.assertRaises(ValueError):
            api_evidence.check("edit", cycles, cycles_only=True)

    def test_qualified_rust_paths_and_members(self):
        public = {"Row": [("data_types::Row", "struct", "struct.Row.html")]}
        def check(name):
            return type_contracts.check_rust_paths(["header", "verified\t" + name + "\tMethod"],
                                                   public, lambda owner: {"value"})
        self.assertEqual(check("data_types::Row::value / Option<data_types::Row>"), 2)
        for missing in ("wrong::Row::value", "data_types::Row::missing",
                        "data_types::Row::value / Option<wrong::Row>"):
            with self.assertRaises(SystemExit):
                check(missing)

    def test_same_lost_donor_row_on_both_sides_is_rejected(self):
        rows = [line.encode() for line in mutation_cases.restore_states()]
        self.assertEqual(len(rows), 268)
        self.assertIn(b"3 _ 22 33 44 False", rows[-1])
        rows[-1] = rows[-1].replace(b"3 _ 22 33", b"2 _ 22 _")
        with self.assertRaises(SystemExit):
            mutation_cases.check_current_restore(rows, rows)

    def test_service_offsets_cannot_substitute_for_live_sibling_rows(self):
        label = b"child-sibling 1 pair 0 A 0 "
        expected = {b"\x01": b"\x02"}
        for suffix in (b"hit [x01=x02]", b"miss []", b"miss [x01=x03]"):
            with self.assertRaises(SystemExit):
                mutation_cases.check_sibling_links(label + suffix, label, "A", 0, expected)

    def test_active_cases_for_historically_partial_methods(self):
        rows = (api_evidence.ROOT / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        header = rows[0].split("\t")
        records = api_evidence.recorded()
        measured = {}
        unique = set()
        families = {}
        excluded = set()
        partial_types, partial_members = {}, {}
        for row in api_evidence.projected_rows(rows)[1:]:
            item = dict(zip(header, row.split("\t")))
            if item["status"] != "partial":
                continue
            owner = item["declaring_type"]
            if item["kind"] == "Type":
                self.assertNotIn(owner, partial_types)
                partial_types[owner] = int(item["declared_members"]) - int(item["covered_members"])
                continue
            self.assertEqual(item["kind"], "Method")
            partial_members[owner] = partial_members.get(owner, 0) + 1
            signature = item["signature"]
            method = signature.partition("(")[0].split()[-1].partition("[")[0]
            bindings = set()
            for domain in records:
                names = item.get(domain + "_groups", item.get(domain + "_group", "-"))
                if names != "-":
                    bindings.update((domain, name) for name in names.split(","))
            if item["declaring_type"] == "DBreeze.Utils.DeepCopyByExpressionTrees":
                self.assertFalse(bindings)
                excluded.add(method)
                continue
            if method == "SelectDirect":
                method = item["declaring_type"].split(".")[-1] + "." + method
            if method in ("VectorsInsert", "VectorsSearchSimilar"):
                precision, = (p for p in ("Single", "Double") if p in signature)
                method += "." + precision
            self.assertNotIn(method, measured)
            measured[method] = len(bindings)
            family = ("SelectDirect" if method.endswith(".SelectDirect") else
                      "Commit/Rollback" if method in ("Commit", "Rollback") else
                      "Text" if method.startswith("Text") else
                      "Vectors" if method.startswith("Vectors") else method)
            families.setdefault(family, set()).update(bindings)
            unique.update(bindings)
        # Historical type flags aggregate these methods. Counting them
        # again as independent operations would overstate what is left.
        self.assertEqual(partial_types, {
            "DBreeze.DataTypes.NestedTable": 1,
            "DBreeze.Transactions.Transaction": 13,
            "DBreeze.Utils.DeepCopyByExpressionTrees": 2,
        })
        self.assertEqual(partial_members, partial_types)
        self.assertEqual(excluded, {"CloneByExpressionTree", "DeepCopyByExpressionTree"})
        self.assertEqual(measured, {
            "Transaction.SelectDirect": 15, "NestedTable.SelectDirect": 12,
            "RestoreTableFromTheOtherFile": 9, "Commit": 5, "Rollback": 4,
            "TextInsert": 15, "TextAppend": 12, "TextRemove": 9, "TextRemoveAll": 10,
            "VectorsInsert.Single": 25, "VectorsInsert.Double": 20, "VectorsRemove": 22,
            "VectorsSearchSimilar.Single": 20, "VectorsSearchSimilar.Double": 19,
        })
        def totals(bindings):
            return len(bindings), sum(int(records[d][name][0]) for d, name in bindings)

        # The report counts a shared group once per family, then once overall.
        self.assertEqual({name: totals(groups) for name, groups in families.items()}, {
            "SelectDirect": (27, 102656),
            "RestoreTableFromTheOtherFile": (9, 268),
            "Commit/Rollback": (6, 3548),
            "Text": (32, 4890),
            "Vectors": (49, 23969),
        })
        self.assertEqual(families["Commit/Rollback"] & families["Text"],
                         {("edit", "mixed-boundary")})
        self.assertEqual(totals(unique), (122, 135319))

    def test_exact_words_after_mixed_edits_and_rollback(self):
        text_cycles.validate_hits("m011054", b"[01/01//03]")
        text_cycles.validate_hits("m000101", b"[///01]")
        text_cycles.validate_hits("w00006", b"[//02,01/]")
        # Same union of IDs, wrong word or duplicate hits.
        for hits in (b"[01//01/03]", b"[01/01//03,03]", b"[///03]", b"[01/01/03]"):
            with self.assertRaises(ValueError):
                text_cycles.validate_hits("m011054", hits)


if __name__ == "__main__":
    unittest.main()
