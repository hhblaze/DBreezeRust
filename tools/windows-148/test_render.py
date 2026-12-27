"""Validate report integrity with synthetic data confined to temporary directories."""
import csv
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from api import BUILDS, CASES, ROOT, SHA
from core import EXTRA, ORDERS
import render


class ReportTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir=ROOT / '.artifacts')
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.core = []
        self.api = []
        self.layout = []
        self.scores = {}
        for r, order in enumerate(ORDERS, 1):
            for e in order:
                rows = {}
                for k, _, _, _, _, n, _ in render.CORE + render.STRATEGIES:
                    if e == 'sqlite' and k in EXTRA:
                        continue
                    rows[k] = [n, r * 1000000, 123, 225000 if k == 'mixed' else n, 12345]
                self.core.append(dict(run=r, engine=e, rows=rows))
            for e in (('net', 'rust') if r % 2 else ('rust', 'net')):
                rows = {case[0]: [100000, 1000, 111, 100000, None] for case in render.LAYOUT}
                if e == 'rust':
                    rows.update({key: [100000, 1000, 111, 100000, None, 4096] for key in render.CACHE})
                self.layout.append(dict(run=r, engine=e, rows=rows))
        for group in ('rows', 'search'):
            for mode in ('disk', 'memory'):
                for r in range(1, 7):
                    for e in (('net', 'rust') if r % 2 else ('rust', 'net')):
                        search = group == 'search'
                        rows = {k: [n, 1000, 99990000 if k in ('exact', 'substring') else 111]
                              for k, g, _, _, _, n, _ in CASES if (g >= 5) == search}
                        ids = list(range(10)) * 200 if search else []
                        self.api.append(dict(group=group, mode=mode, run=r, engine=e, rows=rows, ids=ids))
                        if search:
                            self.scores[f'{mode}-{e}-{r}'] = 2000
        self.write('api-env.json', dict(cpu='test', threads=1, os='test', rustc='test',
                                      runtime='8.0.34', version='0.117.0', tiered_compilation=False,
                                      volume='D:', start='2000-01-01', finish='2000-01-02',
                                      sha256=SHA, dotnet_sha256=SHA, library=SHA, top10_hits=self.scores))
        self.write('core-env.json', dict(start='2000-01-03', finish='2000-01-04',
                                         files={'bin/Core/release/DBreeze.dll': SHA, 'sqlite3.dll': render.SQLITE_SHA}))
        self.write('layout-env.json', dict(start='2000-01-05', finish='2000-01-06', files={}))

    def write(self, name, obj):
        (self.root / name).write_text(json.dumps(obj))

    def peak_csv(self):
        lines = ['group,engine,run,peak_working_set_bytes,peak_commit_bytes']
        for group, events in [('core', self.core), ('api', self.api), ('layout', self.layout)]:
            for event in events:
                name = group if group != 'api' else event['mode'] + '-' + event['group']
                lines.append(f"{name},{event['engine']},{event['run']},{event['run'] * 1048576},8388608")
        return lines

    def test_bad_peak_csv(self):
        path = self.root / 'process.csv'
        lines = self.peak_csv()
        for fault, rows in [('missing process', lines[:-1]), ('duplicate', lines + lines[1:2]),
                            ('invalid memory', lines[:-1] + ['layout,net,6,0,5'])]:
            path.write_text('\n'.join(rows), encoding='ascii')
            with self.assertRaisesRegex(ValueError, fault):
                render.process_peaks(path)

    def generate(self):
        for name in ('api', 'core', 'layout'):
            text = ''.join(json.dumps(r) + '\n' for r in getattr(self, name))
            (self.root / (name + '.jsonl')).write_text(text)

        def fake_digest(file):
            if file.name == 'sqlite3.dll':
                return render.SQLITE_SHA
            if file.name == 'DBreeze.dll' and (self.root / 'edition.txt').exists():
                return BUILDS['v2']['sha256']
            return SHA
        with patch.object(render, 'truth', return_value=[set(range(10))] * 200), patch.object(render, 'digest', side_effect=fake_digest):
            render.main(self.root, self.root)

    def test_complete(self):
        self.generate()
        html = (self.root / (render.STEM + '.html')).read_text(encoding='utf8')
        self.assertEqual(html.count('class="work"'), 68)
        self.assertEqual(html.count('class="detail"'), 68)
        self.assertNotIn('{{', html)
        with (self.root / (render.STEM + '.csv')).open(encoding='utf-8-sig', newline='') as f:
            self.assertEqual(len(list(csv.DictReader(f))), 894)
        self.assertIn('Recall@10', (self.root / (render.STEM + '.md')).read_text(encoding='utf8'))

    def test_v2_preserves_prior_report(self):
        baseline_folder = self.root / '_docs/benchmarks'
        baseline_folder.mkdir(parents=True)
        self.generate()
        baseline_csv = self.root / (render.STEM + '.csv')
        original = baseline_csv.read_bytes()
        (baseline_folder / baseline_csv.name).write_bytes(original)
        sha = BUILDS['v2']['sha256']
        (self.root / 'edition.txt').write_text('v2\n', encoding='ascii')

        with self.assertRaisesRegex(ValueError, 'API identity'):
            self.generate()

        def metadata(name):
            return json.loads((self.root / (name + '-env.json')).read_text())

        api = metadata('api')
        api.update(edition='v2', dotnet_sha256=sha)
        self.write('api-env.json', api)
        core = metadata('core')
        core['files']['bin/Core/release/DBreeze.dll'] = sha
        self.write('core-env.json', core)
        layout = metadata('layout')
        layout['files']['bin/Layout/release/DBreeze.dll'] = sha
        self.write('layout-env.json', layout)

        with patch.object(render, 'ROOT', self.root):
            self.generate()
        self.assertEqual(baseline_csv.read_bytes(), original)
        html = (self.root / (render.STEM + '-v2.html')).read_text(encoding='utf8')
        self.assertIn('изменения относительно v1', html)
        self.assertIn(render.STEM + '-v2.csv', html)
        self.assertIn(sha, html)

        baseline_v2 = self.root / (render.STEM + '-v2.csv')
        previous = baseline_v2.read_bytes()
        (baseline_folder / baseline_v2.name).write_bytes(previous)
        (self.root / 'edition.txt').write_text('v3\n', encoding='ascii')
        api.update(edition='v3')
        self.write('api-env.json', api)
        with self.assertRaisesRegex(ValueError, 'Rust v3 identity'):
            self.generate()
        api.update(rustc='rustc 1.101.0 (test)')
        self.write('api-env.json', api)
        path = self.root / 'process.csv'
        path.write_text('\n'.join(self.peak_csv()), encoding='ascii')
        with patch.object(render, 'ROOT', self.root):
            self.generate()
        self.assertEqual(baseline_v2.read_bytes(), previous)
        self.assertEqual((self.root / (render.STEM + '-v3-process.csv')).read_bytes(), path.read_bytes())
        for extension in ['html', 'md']:
            v3 = (self.root / (render.STEM + '-v3.' + extension)).read_text(encoding='utf8')
            self.assertIn('DBreezeRust · изменения относительно v2', v3)
            self.assertIn('v3 / v2', v3)
            self.assertIn('rustc 1.92.0', v3)
            self.assertIn('1.101.0', v3)
            self.assertIn('Пиковая память процессов', v3)
            self.assertIn('Размеры баз после записи', v3)
            self.assertIn('Rust v3 − v2', v3)
            self.assertIn('3,50', v3)
            self.assertIn(render.STEM + '-v3-process.csv', v3)

    def test_duplicate_run(self):
        self.core[-1] = self.core[-2]
        with self.assertRaises(ValueError):
            self.generate()

    def test_wrong_sqlite(self):
        info = json.loads((self.root / 'core-env.json').read_text())
        info['files']['sqlite3.dll'] = SHA
        self.write('core-env.json', info)
        with self.assertRaisesRegex(ValueError, 'SQLite identity'):
            self.generate()

    def test_overlapping_measurements(self):
        self.write('layout-env.json', dict(start='2000-01-03', finish='2000-01-06', files={}))
        with self.assertRaisesRegex(ValueError, 'layout overlap'):
            self.generate()

    def test_missing_rks(self):
        del self.core[0]['rows']['update_rks']
        with self.assertRaises(ValueError):
            self.generate()

    def test_bad_checksum(self):
        self.core[1]['rows']['mixed'][2] += 1
        with self.assertRaises(ValueError):
            self.generate()

    def test_mismatched_neighbor_order(self):
        self.api[-1]['ids'][:2] = [1, 0]
        with self.assertRaises(ValueError):
            self.generate()

    def test_layout(self):
        self.layout[-1]['rows']['ordered'][2] += 1
        with self.assertRaises(ValueError):
            self.generate()

    def test_duration_median(self):
        self.assertEqual(render.rate([[100, 10**9], [100, 3 * 10**9]]), 50)

    def test_cache_size(self):
        self.layout[1]['rows']['cache32_1'][-1] = 33 * 1048576
        with self.assertRaisesRegex(ValueError, 'cache usage'):
            self.generate()


if __name__ == '__main__':
    unittest.main()
