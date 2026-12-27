"""Regression checks for the Windows audit ledgers. No engine build required."""
from contextlib import redirect_stdout
from io import StringIO
import unittest

from audit_144 import card_summary, validate_recheck


class AuditLedgerTests(unittest.TestCase):
    REPORT = """| Карточки | Статус | Проверка на 1.145 |
| --- | --- | --- |
| 1 4.1 | Сценарий | [Обмен](transfer.md) с повторным открытием. |
| 5.10.1 | Граница | [Внешнее приложение](scope.md) за пределами API. |"""

    def validate(self, report):
        return validate_recheck(report, {"1", "4.1", "5.10.1"}, {"5.10.1"})

    def test_grouped_cards(self):
        self.assertEqual(self.validate(self.REPORT), (2, 1))

    def test_pending_is_neither_a_scenario_nor_a_boundary(self):
        report = self.REPORT.replace("Сценарий", "Ожидает")
        with self.assertRaises(RuntimeError):
            self.validate(report)
        with self.assertRaises(RuntimeError):
            validate_recheck(report.replace("1.145", "1.146"), {"1", "4.1", "5.10.1"}, {"5.10.1"}, "1.146")
        current = report.replace("1.145", "1.147")
        args = ({"1", "4.1", "5.10.1"}, {"5.10.1"}, "1.147")
        self.assertEqual(validate_recheck(current, *args), (0, 1))
        with self.assertRaises(RuntimeError):
            validate_recheck(current.replace("Граница", "Ожидает"), *args)
        with self.assertRaises(RuntimeError):
            validate_recheck(self.REPORT, *args)

    def test_unknown_duplicate_and_missing_cards(self):
        for numbers in ("1 4.1 4.1", "1 4.1 5.10.1", "1 4.2", "1", ""):
            with self.subTest(numbers=numbers), self.assertRaises(RuntimeError):
                self.validate(self.REPORT.replace("1 4.1", numbers))

    def test_invalid_scope(self):
        for status in ("Сценарий", "Частично", ""):
            with self.subTest(status=status), self.assertRaises(RuntimeError):
                self.validate(self.REPORT.replace("Граница", status))

    def test_invalid_evidence(self):
        with self.assertRaises(RuntimeError):
            self.validate(self.REPORT.replace("[Обмен](transfer.md)", "Обмен"))

    def test_missing_or_duplicate_table(self):
        for report in ("", self.REPORT + self.REPORT):
            with self.assertRaises(RuntimeError):
                self.validate(report)

    def test_saved_reports(self):
        with redirect_stdout(StringIO()) as output:
            counts = card_summary()
        self.assertIn("1.144 cards=193", output.getvalue())
        self.assertIn("1.145 cards=193 scenarios=187 boundary=6 unlisted=0", output.getvalue())
        self.assertIn("1.146 cards=193 scenarios=187 boundary=6 unlisted=0", output.getvalue())
        # The reader can display partial work. The accepted 1.147 ledger
        # must retain evidence for all 187 applicable cards.
        self.assertEqual(counts, (187, 6, 0))
        self.assertIn("1.147 cards=193 scenarios=187 boundary=6 pending=0 unlisted=0", output.getvalue())


if __name__ == "__main__":
    unittest.main()
