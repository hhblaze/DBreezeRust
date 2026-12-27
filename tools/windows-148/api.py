"""Fresh measurement of the existing 21 API cases. No prior timings are imported."""
import json
import csv
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
import winreg

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'windows-api'))
from measure import fixture, stamp, digest, ROOT
from report import CASES, hits, truth
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'insert-check'))
from draft_bench import memory

BUILDS = json.loads(Path(__file__).with_name('builds.json').read_text(encoding='ascii'))
SHA = BUILDS['v1']['sha256']


def build_for_run(folder):
    marker = folder / 'edition.txt'
    edition = marker.read_text(encoding='ascii').strip() if marker.exists() else 'v1'
    return edition, BUILDS[edition]['sha256']


def verify_dotnet(folder, project, expected):
    if digest(folder / f'bin/{project}/release/DBreeze.dll').upper() != expected:
        raise ValueError(f'{project} DBreeze.dll SHA-256')


def execute_process(folder, cmd, cwd, group, engine, run, stream=subprocess.PIPE, timeout=600):
    """Read the process peaks once on exit. Never sample inside a timed section."""
    collect = run > 0 and build_for_run(folder)[0] == 'v3'
    with subprocess.Popen(cmd, cwd=cwd, stdout=stream, stderr=subprocess.STDOUT) as child:
        try:
            data, _ = child.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            child.kill()
            child.communicate()
            raise
        if child.returncode:
            raise subprocess.CalledProcessError(child.returncode, cmd, output=data)
        if collect:
            peaks = memory(child)
            path = folder / 'process.csv'
            with path.open('a', encoding='ascii', newline='') as f:
                writer = csv.writer(f, lineterminator='\n')
                if f.tell() == 0:
                    writer.writerow(['group', 'engine', 'run', 'peak_working_set_bytes', 'peak_commit_bytes'])
                writer.writerow([group, engine, run, peaks.peakws, peaks.peakpage])
        return data.decode('utf-8-sig') if data is not None else None


def start(folder):
    folder.relative_to((ROOT / ".artifacts").resolve())
    if os.environ.get("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH") != "0" or os.environ.get("DOTNET_TieredCompilation") != "0":
        raise RuntimeError("Run via the PowerShell launcher")
    edition, expected_sha = build_for_run(folder)
    verify_dotnet(folder, 'Api', expected_sha)
    fixture(folder)
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as reg:
        cpu = winreg.QueryValueEx(reg, "ProcessorNameString")[0].strip()
    return dict(start=stamp(), cpu=cpu, threads=os.cpu_count(), os=platform.version(),
                volume=folder.drive, rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
                version="0.117.0", sha256=digest(folder / "input.bin"), tiered_compilation=False,
                library=digest((folder if edition == 'v3' else ROOT / '.artifacts') / 'target/release/libdbreeze.rlib'),
                dotnet_sha256=expected_sha, edition=edition)


def run(folder):
    path = folder / 'api.jsonl'
    meta = start(folder)
    checks = {}
    with path.open('x', encoding='utf8') as f, tempfile.TemporaryDirectory(dir=folder, prefix='api-') as scratch:
        for group in ('rows', 'search'):
            for mode in ('disk', 'memory'):
                for r in range(6):
                    for engine in (('net', 'rust') if r % 2 == 0 else ('rust', 'net')):
                        cmd = (['dotnet', str(folder / 'bin/Api/release/Api.dll')] if engine == 'net'
                               else [str(folder / 'api.exe')])
                        home = Path(scratch) / f'{group}-{mode}-{r}-{engine}'
                        home.mkdir()
                        print(stamp(), home.name, flush=True)
                        output = execute_process(folder, cmd + [str(home), mode, str(folder / 'input.bin'), group],
                                                 home, mode + '-' + group, engine, r + 1)
                        lines = output.splitlines()
                        if engine == 'net':
                            label = lines.pop(0)
                            if not label.startswith('DLL 1.148.2026.1225 ' + meta['dotnet_sha256'] + ' '):
                                raise ValueError(label)
                            meta['runtime'] = label.split()[-1]
                        expected = {k: n for k, g, _, _, _, n, _ in CASES if (g >= 5) == (group == 'search')}
                        ids = []
                        rows = {}
                        for line in lines:
                            if line.startswith("IDs "):
                                ids = list(map(int, line[4:].split(',')))
                                continue
                            k, n, ns, check = line.split(',')
                            if expected.pop(k) != int(n) or int(ns) <= 0 or checks.setdefault(k, check) != check:
                                raise ValueError(line)
                            if k in ('exact', 'substring') and int(check) != 99990000:
                                raise ValueError(line)
                            rows[k] = [int(n), int(ns), int(check)]
                        if expected or len(ids) != (2000 if group == 'search' else 0):
                            raise ValueError(home)
                        print(json.dumps(dict(mode=mode, engine=engine, run=r + 1, group=group, rows=rows, ids=ids)), file=f, flush=True)
    ref = truth(folder / 'input.bin')
    entries = [json.loads(l) for l in path.read_text().splitlines()]
    meta['top10_hits'] = {e['mode'] + '-' + e['engine'] + '-' + str(e['run']): hits(e['ids'], ref) for e in entries if e['ids']}
    meta['finish'] = stamp()
    (folder / 'api-env.json').write_text(json.dumps(meta, indent=2))
    print('PASS 48 processes', meta, flush=True)


if __name__ == '__main__':
    run(Path(sys.argv[1]).resolve())
