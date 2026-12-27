"""Run v1 operations serially, keep raw observations and check all providers."""
import itertools
import json
import os
from pathlib import Path
import sys
import tempfile
from api import ROOT, build_for_run, digest, stamp, verify_dotnet, execute_process

STD = ('seq', 'batch', 'parallel', 'random', 'point', 'mixed', 'forward', 'backward',
       'ranges', 'read4', 'prefix', 'update', 'delete')
EXTRA = {'batch_append': 'batch', 'random_rks': 'random', 'update_rks': 'update',
         'update_append': 'update', 'delete_sorted': 'delete'}
ORDERS = list(itertools.permutations(('net', 'sqlite', 'rust')))


def check(values, name, reference, warm=False):
    keys = set(STD) if name == 'sqlite' else set(STD).union(EXTRA)
    if set(values) != keys:
        raise ValueError((keys, values.keys()))
    n = 10000 if warm else 1000000
    counts = dict(parallel=n // 5, point=min(n, 250000), mixed=min(n, 250000),
                  read4=4 * min(n, 100000), update=n // 4, delete=n // 10)
    for k, (ops, ns, total, returned, size) in values.items():
        key = EXTRA.get(k, k)
        expected = counts.get(key, n)
        result = (ops, total, returned)
        if (ops != expected or returned != (ops * 9 // 10 if key == 'mixed' else ops)
                or min(ns, size) <= 0 or result != reference.setdefault(key, result)):
            raise ValueError((name, k, values[k], reference.get(key)))


def execute(folder, engine, r, smoke, checks):
    _, expected_sha = build_for_run(folder)
    tag = f"core-{r}-{engine}"
    print(stamp(), tag, flush=True)
    with tempfile.TemporaryDirectory(dir=folder, prefix=tag + '-') as tmp:
        if engine == 'rust':
            cmd = [folder / 'rust.exe', tmp, folder]
        else:
            cmd = ['dotnet', folder / 'bin/Core/release/Core.dll', engine, tmp, folder / 'sqlite3.dll']
        if smoke:
            cmd.append('smoke')
        log = folder / (tag + '.txt')
        with log.open('wb') as stream:
            execute_process(folder, cmd, tmp, 'core', engine, r, stream, timeout=1200)
        lines = log.read_text(encoding='utf-8-sig').splitlines()
        if engine != 'rust' and not lines.pop(0).startswith(f'DLL 1.148.2026.1225 {expected_sha} SQLite 3.55.0 .NET 8.'):
            raise ValueError('version mismatch')
        width = len(STD) + (0 if engine == 'sqlite' else len(EXTRA))
        if len(lines) != width * (1 if smoke else 2):
            raise ValueError(lines)
        for i in range(0, len(lines), width):
            values = {}
            for line in lines[i:i + width]:
                k, *nums = line.split(',')
                values[k] = list(map(int, nums))
            check(values, engine, checks[bool(i)], warm=i == 0)
        print(stamp(), 'PASS', tag, round(sum(x[1] for x in values.values()) / 1e9, 2), flush=True)
        return values


def run(folder, smoke):
    folder.relative_to((ROOT / '.artifacts').resolve())
    if os.environ.get('DOTNET_ADD_GLOBAL_TOOLS_TO_PATH') != '0' or os.environ.get('DOTNET_TieredCompilation') != '0':
        raise RuntimeError("Run via the PowerShell launcher")
    _, expected_sha = build_for_run(folder)
    verify_dotnet(folder, 'Core', expected_sha)
    checks = [{}, {}]
    if smoke:
        for engine in ORDERS[0]:
            execute(folder, engine, 0, True, checks)
        return
    meta = dict(start=stamp(), files={p: digest(folder / p) for p in
           ['1000000.bin', '10000.bin', 'sqlite3.dll', 'Suite.cs', 'Parallel.cs', 'rust.exe', 'api.exe',
            'bin/Core/release/Core.dll', 'bin/Core/release/DBreeze.dll', 'bin/Api/release/Api.dll']})
    path = folder / 'core.jsonl'
    with path.open('x') as out:
        for r, order in enumerate(ORDERS, 1):
            for engine in order:
                rows = execute(folder, engine, r, False, checks)
                print(json.dumps(dict(engine=engine, run=r, rows=rows)), file=out, flush=True)
    meta['finish'] = stamp()
    (folder / 'core-env.json').write_text(json.dumps(meta, indent=2))


if __name__ == '__main__':
    run(Path(sys.argv[1]).resolve(), '--smoke' in sys.argv)
