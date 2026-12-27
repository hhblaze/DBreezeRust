"""Lightweight checks for the three-engine report. No benchmark or DLL needed."""
import csv
import itertools
import json
from pathlib import Path
import tempfile
import unittest

import report
from measure import ENGINES, IDENTITY, ROOT


def fixture():
    records = []
    for group in ("rows", "search"):
        for mode in report.MODES:
            for run, order in enumerate(itertools.permutations(ENGINES), 1):
                for engine in order:
                    observed = {
                        k: [n, run * 1000000, 99990000 if k in ("exact", "substring") else 0]
                        for k, g, _, _, _, n, _ in report.CASES if (g >= 5) == (group == "search")
                    }
                    ids = list(range(10)) * 200 if group == "search" else []
                    records.append(dict(group=group, mode=mode, engine=engine, run=run,
                                        observed=observed, ids=ids))
    return records


class TestWindowsAPI(unittest.TestCase):
    def setUp(self):
        self.reference = [set(range(10)) for _ in range(200)]
        self.records = fixture()

    def test_incomplete_or_duplicate(self):
        for entries in (self.records[:-1], self.records + self.records[:1],
                        [self.records[1]] + self.records[1:], self.records[::-1]):
            with self.assertRaises(ValueError):
                report.validate(entries, self.reference)

    def test_scenario_missing(self):
        del self.records[1]["observed"]["seq"]
        with self.assertRaises(ValueError):
            report.validate(self.records, self.reference)

    def test_mismatch(self):
        for index, value in enumerate((99999, 0, 100)):
            records = fixture()
            records[2]["observed"]["point"][index] = value
            with self.assertRaises(ValueError):
                report.validate(records, self.reference)
        for record in self.records[36:]:
            record["observed"]["exact"][2] = 0
        with self.assertRaises(ValueError):
            report.validate(self.records, self.reference)

    def test_knn(self):
        ids = self.records[-1]["ids"]
        self.assertEqual(report.hits(ids, self.reference), 2000)
        ids[0] = 9999
        self.assertEqual(report.hits(ids, self.reference), 1999)
        for bad in (ids[:-1], [-1] + ids[1:], [1] + ids[1:], [10000] + ids[1:]):
            with self.assertRaises(ValueError):
                report.hits(bad, self.reference)

    def test_three_reports_share_the_same_timings(self):
        rows, quality, checks = report.validate(self.records, self.reference)
        self.assertEqual(rows["memory"]["point"][1], [i * 1000000 for i in range(1, 7)])
        self.assertAlmostEqual(report.rate("point", rows["memory"]["point"][1]), 100000 / 0.0035)
        meta = dict(comparators=IDENTITY, cpu="test", threads=12, runtime="8.0", rustc="rustc",
                    finish="2026-01-01T00:01:00+01:00", library="test", sha256="test")
        with tempfile.TemporaryDirectory(dir=ROOT / ".artifacts") as folder:
            out = Path(folder)
            report.render(out, meta, rows, quality, checks)
            html = (out / (report.STEM + ".html")).read_text(encoding="utf-8")
            payload = html.split('id="data">', 1)[1].split('</script>', 1)[0]
            data = json.loads(payload)
            self.assertEqual(data["rows"], rows)
            self.assertEqual(data["quality"], quality)
            md = (out / (report.STEM + ".md")).read_text(encoding="utf-8")
            self.assertIn(report.pretty(100000 / 0.0035), md)
            self.assertEqual(md.count("100,00%"), 6)
            path = out / (report.STEM + ".csv")
            self.assertEqual(path.read_bytes(), data["csv"].encode("utf-8-sig"))
            with path.open(encoding="utf-8-sig", newline="") as stream:
                lines = list(csv.DictReader(stream, delimiter=";"))
            self.assertEqual(len(lines), 756)
            for line in lines:
                series = rows[line["storage"]][line["workload"]][ENGINES.index(line["engine"])]
                self.assertEqual(int(line["elapsed_ns"]), series[int(line["round"]) - 1])
                expected = round(int(line["count"]) * 1e9 / int(line["elapsed_ns"]))
                self.assertEqual(int(line["per_second"]), expected)


if __name__ == "__main__":
    unittest.main()
