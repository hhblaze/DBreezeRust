"""Stage the original v1 workload bodies without running its publishing code."""
import hashlib
from pathlib import Path
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[2]


def stage_suite(work):
    source = ROOT.parent / 'DBreeze/DBreeze.Net8.Benchmarks'

    def load(name):
        return (source / name).read_text(encoding='utf-8-sig')

    suite = load('SqliteComparisonSuite.cs')

    def segment(first, after):
        return suite[suite.index(first):suite.index(after, suite.index(first))]

    parts = [
        suite[:suite.index('    private readonly SqliteComparisonOptions')],
        segment('    private byte[][] _payloads;', '    private SqliteComparisonSuite('),
        segment('    private void PrepareInput()', '    private void WarmUp()'),
        segment('    private SqliteMeasuredOutcome DbreezeInsert(', '    private void ValidateCompleteness('),
        segment('    private SqliteConnection OpenSqlite(', '    private static void StabilizeGc()'),
        '}\n',
    ]
    models = load('SqliteComparisonModels.cs')
    parts.append(models[models.index('internal readonly record struct SqliteMeasuredOutcome('):])
    (work / 'Suite.cs').write_text(''.join(parts).replace('sealed class SqliteComparisonSuite', 'sealed partial class SqliteComparisonSuite'), encoding='utf8')
    (work / 'Parallel.cs').write_text(load('ParallelTableInsertWorkload.cs'), encoding='utf8')


if __name__ == '__main__':
    work = Path(sys.argv[1]).resolve()
    work.relative_to((ROOT / '.artifacts').resolve())
    archive = work / 'sqlite.zip'
    if hashlib.sha3_256(archive.read_bytes()).hexdigest() != '5f7a30b2c16df8173222e9f2d32713ee894c0b8bc71e378d5880043ed3820a14':
        raise ValueError('SQLite archive SHA3-256')
    with zipfile.ZipFile(archive) as z:
        z.extract('sqlite3.dll', work)
    stage_suite(work)
