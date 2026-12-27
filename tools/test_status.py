"""Regression checks for the local progress report. Run with python -B tools/test_status.py."""
import hashlib
import unittest
from pathlib import Path
from unittest.mock import patch
import status


class ProgressTests(unittest.TestCase):
    def test_only_explicitly_fixed_findings_count_as_closed(self):
        card = "- [V2-003. Загрузка](card.md) — Исправлено в 1.147."
        pending = "- [V2-004. Чтение](other.md) — Открыто. Исправлено в 1.146. Требует проверки."
        self.assertEqual(status.audit_counts(card + "\n" + pending), (2, 1))
        self.assertEqual(status.audit_counts(card + "\n" + card), (1, 1))
        self.assertEqual(status.audit_counts(card + "\n" + pending.replace("004", "003")), (1, 0))
        self.assertEqual(status.audit_counts("См. [V2-003. Загрузка](card.md)"), (0, 0))

    def test_inventory_separates_historical_partial_methods_from_current_evidence(self):
        output = ("Historical _docs/api-map.tsv, no new probes\n"
                  "3 exports  constant 1  partial 1  verified 1\n"
                  "1 types  verified 1\nPartial members grouped by declaring type\n"
                  "  DBreeze.Transactions.Transaction  Commit\n"
                  "Expected 1.147 evidence: 2 groups, 15 samples linked to 1 API entries\n"
                  "  edit: 2 groups, 15 samples\n")
        with patch.object(status.subprocess, "check_output", return_value=output):
            total, types, partial, evidence = status.inventory()
            self.assertEqual((total[0], types[0]), (3, 1))
            self.assertEqual(partial, ["Transactions.Transaction  Commit"])
            self.assertEqual(evidence, (2, 15, 1))
        for bad in (output.split("Expected")[0], output + output):
            with patch.object(status.subprocess, "check_output", return_value=bad):
                with self.assertRaises(ValueError):
                    status.inventory()

    def test_api_refresh_and_cargo_are_visible_before_the_combined_run(self):
        logs = {"all": "test result: ok. 4 passed; 0 failed;", "remap": "Verified 12 samples"}
        def read(name, version):
            return Path(name), "now" if name in logs else "", logs.get(name, "")
        with patch.object(status, "read_log", side_effect=read), patch.object(
            status, "inventory", return_value=((1, {}), (1, {}), [], (1, 2, 1))
        ):
            *_, rows, _ = status.snapshot()
            self.assertEqual([r[1] for r in rows], ["all", "remap", ""])
            self.assertEqual(rows[1][-1], "Verified 12 samples")
            logs["check"] = "Running tests/new.rs\ntest result: ok. 2 passed; 0 failed;"
            *_, rows, _ = status.snapshot()
            self.assertEqual([r[1] for r in rows], ["check", "check", ""])
            self.assertEqual(rows[0][-1], "Успешно в журнале · 2")

    def test_comparison_exit_preserves_earlier_results_without_reporting_success(self):
        prefix = "Verified 4356 partial samples across 8 blocks\r\n"
        mismatch = "Review mutation sample 126, .NET b'main-restore 0111 reopen 2 _ _ _ 44 False'"
        for package in (False, True):
            self.assertEqual(status.progress(prefix + mismatch, package)[0], "error")
            mismatch_bytes = "memory-delete case 256, .NET 1d002155, Rust 01003d"
            self.assertEqual(status.progress(prefix + mismatch_bytes, package)[0], "error")
            known = "KNOWN FAILURE .NET recovery\nPASS Review mutation sample"
            self.assertEqual(status.progress(prefix + known, package)[0], "seen")

    def test_completed_groups_only_count_distinct_full_domains_from_one_plan(self):
        plan = (status.REFERENCE + "\r\n  engine: 2 groups, 7 samples\r\n"
                "  json_read: 3 groups, 10 samples\r\n")
        first = "PASS 1.149 json_read records and hashes for 3 groups\r\n"
        second = "PASS 1.149 engine records and hashes for 2 groups\r\n"
        count = lambda text: status.completed_groups(text, 5, 17)
        self.assertEqual(count(plan), (0, 0))
        self.assertEqual(count(plan + first + "Review engine mismatch"), (3, 10))
        self.assertEqual(count(plan + first + second), (5, 17))
        for text in (plan + first * 2, plan + first + plan + second,
                     plan.replace(status.REFERENCE.split()[1], "0" * 64),
                     plan.replace("7 samples", "8 samples"), plan.replace("2 groups", "4 groups"),
                     plan + first.replace("3 groups", "2 groups"), plan + second.replace("engine", "unseen")):
            self.assertIsNone(count(text))

    def test_map_requires_successful_comparison_and_matching_saved_report(self):
        data = b"status\trust\npartial\tTransaction::commit\n"
        digest = hashlib.sha256(data).hexdigest().upper()
        log = (status.REFERENCE + "\n"
               "1 {'partial': 1}\nStatic .NET references by kind {'Method': 1}\n")
        path = Path("api-map-1.149.tsv")
        with patch.object(Path, "is_file", return_value=True), patch.object(Path, "read_bytes", return_value=data):
            self.assertIsNone(status.map_report(log, path, 1))
            self.assertIsNone(status.map_report(log + "SHA256 " + digest, path, 2))
            self.assertEqual(status.map_report(log + "SHA256 " + "0" * 64, path, 1)[0], "error")
            log += "SHA256 " + digest
            self.assertEqual(status.map_report(log, path, 1)[0], "done")
            wrong_hash = log.replace(status.REFERENCE.split()[1], "0" * 64)
            self.assertIsNone(status.map_report(wrong_hash, path, 1))
            self.assertIsNone(status.map_report(log + "\nReview evidence mismatch", path, 1))

    def test_build_evidence(self):
        full = "\n".join(sorted(status.PACKAGE))
        self.assertEqual(status.progress("", True)[0], "wait")
        self.assertEqual(status.progress("PASS SHA-256 for all packages", True)[0], "seen")
        self.assertEqual(status.progress(full, True)[0], "done")
        for error in ["test result: FAILED", "error[E0555]: example", "Traceback (most recent call last):",
                      "FAIL test", "Exception: check.ps1"]:
            self.assertEqual(status.progress(full + "\n" + error, True)[0], "error")
        self.assertEqual(status.progress("KNOWN FAILURE .NET recovery\nPASS next")[0], "seen")

    def test_package_recheck_requires_fresh_results(self):
        complete = "\n".join(sorted(status.PACKAGE))
        digest = "PASS SHA-256 for all packages"
        for error in ("Unexpected crate members: {'.cargo_vcs_info.json'}",
                      "Incorrect digest or filename: example.crate", "Source mismatch: README.md",
                      "Missing target information", "aarch64-unknown-linux-gnu mismatch: example"):
            failed = complete + "\n" + error
            self.assertEqual(status.progress(failed, True)[0], "error")
            self.assertEqual(status.progress(failed + "\n" + digest, True)[0], "seen")
            self.assertEqual(status.progress(failed + "\n" + complete, True)[0], "done")
        self.assertEqual(status.progress("error: cargo\n" + complete, True)[0], "error")

    def test_ignore_later_suites(self):
        suite = "test result: ok. 4 passed; 0 failed;\n"
        self.assertEqual(status.results(suite + " Doc-tests dbreeze\n" + suite + suite), 8)
        self.assertEqual(status.results(suite + " Doc-tests dbreeze\n"), 4)

    def test_saved_map_alone_does_not_confirm_behavioral_comparisons(self):
        prefix = status.REFERENCE + "\n  nested: 1 groups, 7 samples\n"
        passed = "PASS 1.149 nested records and hashes for 1 groups\n"
        def logs(name, version):
            return (Path(name), "now", text) if name == "remap" else (Path(name), "", "")
        with patch.object(status, "read_log", logs), patch.object(
            status, "inventory", return_value=((1, {}), (1, {}), [], (1, 7, 1))
        ), patch.object(status, "map_report", return_value=("done", "digest OK")):
            for text in (prefix, prefix + passed * 2, prefix + passed, prefix + prefix + passed):
                with self.subTest(text=text):
                    _, _, _, rows, _ = status.snapshot()
                    self.assertEqual(rows[1][3], "done" if text == prefix + passed else "error")

    def test_combined_check_log_links_to_cargo_tests_only(self):
        from pathlib import Path
        from unittest.mock import patch
        cargo = ("     Running unittests src\\lib.rs (.artifacts/target/debug/deps/test.exe)\n"
                 "test result: ok. 4 passed; 0 failed;\n"
                 "   Doc-tests dbreeze\n"
                 "test result: ok. 1 passed; 0 failed;\n")
        check = cargo + "test result: ok. 149 passed;\nerror: later comparison\n"
        def logs(name, version):
            return (Path(name + ".log"), "12:00", check) if name == "check" else (Path(name), "", "")
        with patch.object(status, "read_log", logs), patch.object(
                status, "inventory", return_value=((1, {}), (1, {}), [], (1, 2, 1))):
            _, _, meta, rows, _ = status.snapshot()
        self.assertIn("Rust · 5 ", meta[1])
        self.assertEqual(rows[0][1:4], ("check.log", "12:00", "seen"))
        self.assertIn("· 5", rows[0][4])
        self.assertEqual(rows[1][3], "error")

    def test_separate_rustdoc_does_not_count_as_cargo(self):
        missing = ("full", "", "")
        docs = ("check", "today", "running 149 tests\ntest result: ok. 149 passed;\n")
        self.assertEqual(status.cargo_tests(missing, docs), missing)
        tests = ("full", "earlier", "test result: ok. 2 passed;\n")
        self.assertEqual(status.cargo_tests(tests, docs), tests)
        failed = ("check", "now", "Running tests/rows.rs\ntest result: FAILED. 0 passed;\n")
        self.assertEqual(status.progress(status.cargo_tests(missing, failed)[2])[0], "error")

    def test_source_package_needs_matching_version_and_file(self):
        from pathlib import Path
        log = "   Verifying dbreeze v0.54.0 (folder)\n   Finished `dev` profile [unoptimized]"
        archive = Path(__file__)
        self.assertEqual(status.source_progress("0.54.0", log, archive)[0], "done")
        self.assertEqual(status.source_progress("0.53.0", log, archive)[0], "seen")
        self.assertEqual(status.source_progress("0.54.0", log, Path(__file__).parent)[0], "seen")
        self.assertEqual(status.source_progress("0.54.0", log + "\nerror: failed", archive)[0], "error")

    def test_logs_do_not_reuse_an_old_reference(self):
        path, _, _ = status.read_log("full", "0.117.0")
        self.assertEqual(path.name, "full-01170-1.149.log")

    def test_dashboard_counts_only_current_scenarios(self):
        with patch.object(status, "card_summary", return_value=(17, 6, 170)), patch.object(
            status, "inventory", return_value=((1271, {}), (94, {}), [], (969, 1500, 1036))
        ), patch.object(status, "read_log", return_value=(Path("none"), "", "")):
            headline, info, meta, _, _ = status.snapshot()
        self.assertIn("1.149", headline)
        self.assertEqual([n for _, n in info], [17, 6, 170, 1271])
        self.assertIn("План сверки 1.149", meta[0])

    def test_render(self):
        state = ("report", [], ["a", "b", "c", "Карта 1.143"], [("test", "", "", "wait", "<script>")], ["a<b"])
        self.assertNotIn("<script>", status.render(state))
        self.assertIn("net8-audit-v2/index.md", status.render(state))
        for page in ("porting-results-1.147.md", "V2-001-vector-clear.md", "text-search.md#очистка-wabi",
                     "V2-003-vector-search-insert.md", "замена-после-обращения", "позиции-с-частичной",
                     "последовательные-замены", "фиксация-без-изменений", "отказ-до-изменения-данных"):
            self.assertIn(page, status.render(state))
        self.assertIn("Проверьте содержимое до повтора", status.render(state))
        self.assertIn("даже после Rollback", status.render(state))
        self.assertIn("Карта 1.143", status.render(state))
        self.assertNotIn("refresh", status.render(state))
        self.assertIn('content="10"', status.render(state, 10))
        self.assertEqual(status.progress("PASS data D:\\private\\path")[1], "data")


if __name__ == "__main__":
    unittest.main()
