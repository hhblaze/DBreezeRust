"""Verify benchmark report integrity without turning fixtures into measurements."""
import contextlib
import csv
import io
import json
import runpy
import tempfile
import unittest
from pathlib import Path

root = Path(__file__).resolve().parents[1]
report = runpy.run_path(str(root / "tools/workload-report.py"))


class ReportTest(unittest.TestCase):
    def setUp(self):
        artifacts = root / ".artifacts"
        artifacts.mkdir(exist_ok=True)
        tmp = tempfile.TemporaryDirectory(dir=artifacts)
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.file = self.folder / "workload.csv"
        self.settings = dict(sizes=[17], mutations=5, order="random", seed=11,
                             disk=True, memory=True, allocations=True,
                             runtimes=["rust", "net8"], warmup=1, rounds=5)

    def write(self, name, rows):
        with (self.folder / name).open("w", encoding="utf-8-sig", newline="") as out:
            csv.writer(out).writerows(rows)

    def fixture(self):
        (self.folder / "environment.json").write_text(json.dumps(self.settings), encoding="utf-8")
        key = ["runtime", "n", "round", "operation", "count"]
        times = [key + ["ns_or_bytes", "p50_ns", "p95_ns", "p99_ns"]]
        alloc = [key + ["allocated_bytes"]]
        peaks = [["runtime", "n", "peak_working_set_bytes", "samples"]]
        sizes = dict(insert=17, select=17, update=5, remove=5, full=17, range=4, prefix=17,
                     parallel4=17, reader1=17, writer1=17, commit=1, rollback=1)
        for runtime in self.settings["runtimes"]:
            peaks.append([runtime, 17, 1000000, 7])
            for trial in range(5):
                if self.settings["disk"]:
                    times.append([runtime, 17, trial, "files", 1, 200, 0, 0, 0])
                for op, count in sizes.items():
                    prefix = [runtime, 17, trial, op, count]
                    times.append(prefix + [100, 0, 0, 0])
                    alloc.append(prefix + [trial])
        self.write("workload.csv", times)
        self.write("allocations.csv", alloc)
        self.write("memory.csv", peaks)
        return times, alloc, peaks

    def test_paired_disk_and_rust_only_memory(self):
        for sequential in (False, True):
            if sequential:
                self.settings.update(order="sequential", seed=None, runtimes=["rust"], disk=False)
            self.fixture()
            self.assertEqual(self.settings, report["validate"](self.file))
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                report["summarize"](self.file)
            self.assertIn(" · 2 B", buf.getvalue())
            self.assertEqual("| files |" in buf.getvalue(), not sequential)

    def test_reject_missing_whole_operation_and_duplicate_round(self):
        times, _, _ = self.fixture()
        for broken in ([r for r in times if r[3] != "prefix"], times[:-1] + [times[3]]):
            with self.subTest(length=len(broken)), self.assertRaises(ValueError):
                self.write("workload.csv", broken)
                report["validate"](self.file)

    def test_reject_inconsistent_counts_or_quantiles(self):
        for index, value in [(0, "other"), (4, 8), (5, 0), (6, 12), (8, 201)]:
            times, _, _ = self.fixture()
            times[2][index] = value
            with self.subTest(index=index), self.assertRaises(ValueError):
                self.write("workload.csv", times)
                report["validate"](self.file)

    def test_reject_missing_or_negative_auxiliary_data(self):
        for file in ("allocations.csv", "memory.csv"):
            for missing in (True, False):
                _, alloc, peaks = self.fixture()
                rows = alloc if file == "allocations.csv" else peaks
                if missing:
                    rows.pop()
                else:
                    rows[1][-1] = -1
                with self.subTest(file=file, missing=missing), self.assertRaises(ValueError):
                    self.write(file, rows)
                    report["validate"](self.file)


if __name__ == "__main__":
    unittest.main()
