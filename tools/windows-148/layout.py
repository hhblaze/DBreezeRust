"""Isolate insert order with fresh databases and identical scans after reopening."""
from pathlib import Path
import json
import os
import sys
import tempfile
from api import ROOT, build_for_run, stamp, digest, verify_dotnet, execute_process

CACHE = {f'cache{mib}_{step}': mib for mib in (32, 320) for step in (1, 2)}


def run(folder):
    folder.relative_to((ROOT / '.artifacts').resolve())
    if not (folder / 'core-env.json').exists() or os.environ.get('DOTNET_ADD_GLOBAL_TOOLS_TO_PATH') != '0' or os.environ.get('DOTNET_TieredCompilation') != '0':
        raise RuntimeError("Run after core via run.ps1")
    _, expected_sha = build_for_run(folder)
    verify_dotnet(folder, 'Layout', expected_sha)
    env = dict(start=stamp(), files={p: digest(folder / p) for p in
                                    ['layout.exe', 'bin/Layout/release/Layout.dll', 'bin/Layout/release/DBreeze.dll']})
    checks = {}
    with (folder / 'layout.jsonl').open('x') as out:
        for i in range(6):
            order = 'ordered,shuffled' if i in (0, 3, 4) else 'shuffled,ordered'
            for e in (('rust', 'net') if i % 2 else ('net', 'rust')):
                cmd = ['dotnet', folder / 'bin/Layout/release/Layout.dll'] if e == 'net' else [folder / 'layout.exe']
                with tempfile.TemporaryDirectory(dir=folder) as home:
                    result = execute_process(folder, cmd + [home, folder / 'input.bin', order, folder / '1000000.bin'],
                                             home, 'layout', e, i + 1)
                rows = {}
                for line in result.splitlines():
                    key, n, ns, total, *sizes = line.split(',')
                    ref = checks.setdefault('large' if key.startswith('large') or key in CACHE else 'small', int(total))
                    if int(n) != 100000 or int(ns) <= 0 or int(total) != ref:
                        raise ValueError(line)
                    if key in rows or len(sizes) != int(key in CACHE):
                        raise ValueError(line)
                    rows[key] = [int(n), int(ns), int(total), int(n), None]
                    if sizes:
                        rows[key].append(int(sizes[0]))
                expected = set(order.split(',')) | {'large1', 'large4', 'ordered1', 'ordered4'}
                if e == 'rust':
                    expected.update(CACHE)
                if ','.join(list(rows)[:2]) != order or set(rows) != expected:
                    raise ValueError(result)
                print(json.dumps(dict(engine=e, run=i + 1, rows=rows)), file=out, flush=True)
    env['finish'] = stamp()
    (folder / 'layout-env.json').write_text(json.dumps(env, indent=2))


if __name__ == '__main__':
    run(Path(sys.argv[1]).resolve())
