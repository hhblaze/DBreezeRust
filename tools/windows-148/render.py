"""Validate complete trials, export individual observations and build an offline report."""
from collections import defaultdict
import csv
from datetime import datetime
import hashlib
from html import escape
import json
from pathlib import Path
from statistics import median
import sys

from core import check, ORDERS, STD, EXTRA
from api import CASES, ROOT, build_for_run, digest, hits, truth
from layout import CACHE
from report import GROUPS

STEM = 'windows-dbreeze-sqlite-1.148'
SQLITE_SHA = '1F6993A4EB45403B6BF7145A1F08193634AEA21B69B84EE8CE5CE2861E7AC94D'
ENGINES = ('net', 'rust', 'sqlite')
NAMES = dict(net='DBreeze .NET', rust='DBreezeRust', sqlite='SQLite')
PROCESS_GROUPS = {
    'core': 'Основные операции и варианты записи · 1 млн строк',
    'disk-rows': 'API · диск · строки и вложенные таблицы',
    'memory-rows': 'API · память · строки и вложенные таблицы',
    'disk-search': 'API · диск · WABI и HNSW',
    'memory-search': 'API · память · WABI и HNSW',
    'layout': 'Порядок вставки и параллельное чтение',
}
PEAK_NOTE = ('Медианы пиков за шесть запусков. В каждый процесс входят подготовка данных, прогрев '
             'и все операции своей группы. Рабочий набор учитывает резидентные страницы, в том числе '
             'отображения файлов. Частная память показывает обязательства Windows по выделению памяти '
             'процессу. Пики могут приходиться на разные моменты, складывать их нельзя. '
             'В последней группе Rust проверяет оба лимита кеша, 32 и 320 МиБ.')
SIZE_NOTE = ('Медиана суммы логических длин всех файлов в каталоге базы после операции за шесть '
             'повторов. Включены журнал и служебные файлы. Update и Remove каждый раз выполнялись '
             'на отдельной копии последовательной загрузки. Временный пик и объём записи здесь не учитываются.')
CORE = [
 ('seq', 0, 'Insert · по порядку', '1 000 000 ключей', 'зап/с', 1000000, 'Пустая таблица. Ключи Int64 от 0 до 999 999 по возрастанию, одна фиксация.'),
 ('batch', 0, 'Insert · пакетами', '1 000 × 1 000', 'зап/с', 1000000, 'Последовательная вставка в пустую таблицу. Каждая тысяча записей в отдельной транзакции.'),
 ('random', 0, 'Insert · случайно', '1 000 000 ключей', 'зап/с', 1000000, 'Одна перестановка без повторов. Прямой вызов Insert для каждого ключа, без сортировки. Одна фиксация.'),
 ('update', 0, 'Update · случайно', '250 000 ключей', 'зап/с', 250000, 'Первые 250 000 ключей перестановки. Новое значение той же длины. DBreeze Insert и SQL UPDATE, одна фиксация.'),
 ('delete', 0, 'Remove · случайно', '100 000 ключей', 'зап/с', 100000, 'Первые 100 000 ключей перестановки в исходной таблице. DBreeze RemoveKey и SQL DELETE, одна фиксация.'),
 ('point', 1, 'Select · попадания', '250 000 запросов', 'запр/с', 250000, 'Поиск существующих ключей в случайном порядке. Успешный запрос извлекает все 256 байт.'),
 ('mixed', 1, 'Select · 90% попаданий', '250 000 запросов', 'запр/с', 250000, 'Каждый десятый запрос идёт к отсутствующему ключу. Найдено 225 000 записей.'),
 ('ranges', 2, 'Range · 1 000 строк', '1 000 диапазонов', 'стр/с', 1000000, 'Тысяча диапазонов, обе границы включены. Измеряется число прочитанных строк в секунду.'),
 ('prefix', 2, 'Prefix · составной ключ', '1 000 префиксов', 'стр/с', 1000000, 'Тысяча групп по тысяче строк. В DBreeze 4 байта номера группы и 8 байт номера строки в big-endian. В SQLite составной первичный ключ (group_id, item_id), WITHOUT ROWID.'),
 ('forward', 2, 'SelectForward', '1 000 000 строк', 'стр/с', 1000000, 'Полное чтение по возрастанию ключей с проверкой порядка, загрузкой значений и контрольной суммой.'),
 ('backward', 2, 'SelectBackward', '1 000 000 строк', 'стр/с', 1000000, 'Полное чтение в обратном порядке с проверкой ключей и значений.'),
 ('read4', 3, 'Select · 4 читателя', '4 × 100 000', 'запр/с', 400000, 'Одна общая таблица. Четыре работника начинают по сигналу и читают непересекающиеся отрезки случайной перестановки. SQLite открывает отдельное соединение для каждого.'),
 ('parallel', 3, 'Insert · 20 писателей', '20 × 10 000', 'зап/с', 200000, 'Одна база, 20 заранее созданных таблиц и 20 потоков. Каждый пишет в свою таблицу по 50 последовательных строк. Общая скорость 4 000 транзакций. После записи проверяется каждая строка.'),
]
STRATEGIES = [
 ('batch_append', 0, 'Пакетами · NoOverwrite', '1 000 × 1 000', 'зап/с', 1000000, 'Последовательные вставки в новых транзакциях с запретом перезаписи.'),
 ('random_rks', 0, 'Insert · RKS', '1 000 000 ключей', 'зап/с', 1000000, 'Случайные ключи. Сброс очереди после каждых 100 000 строк, один Commit.'),
 ('update_rks', 0, 'Update · RKS', '250 000 ключей', 'зап/с', 250000, 'Обновление тех же ключей с сортировщиком. Два сброса по 100 000 и остаток при Commit.'),
 ('update_append', 0, 'Update · RKS + NoOverwrite', '250 000 ключей', 'зап/с', 250000, 'Запрет перезаписи перед первым изменением. Сравните также итоговый размер каталога с обычным Update.'),
 ('delete_sorted', 0, 'Remove · сортировка', '100 000 ключей', 'зап/с', 100000, 'Сортировка выбранных ключей по возрастанию перед удалением. Время сортировки входит в замер. Копия массива создаётся заранее.'),
]
LAYOUT = [
 ('ordered', 2, 'После вставки по порядку', '100 000 строк', 'стр/с', 100000, 'Полный прямой обход после последовательной вставки, фиксации и повторного открытия.'),
 ('shuffled', 2, 'После случайной вставки', '100 000 строк', 'стр/с', 100000, 'Тот же набор строк и тот же обход. Ключи вставлены в переставленном порядке.'),
]
for key, count in [('ordered', '100 тыс.'), ('large', '1 млн')]:
    for workers, label in [(1, '1 поток'), (4, '4 потока')]:
        LAYOUT.append((key + str(workers), 3, f'Select · {count} ключей · {label}',
                       '100 000 запросов' if workers == 1 else '4 × 25 000', 'запр/с', 100000,
                       'Случайные запросы на попадание. Полное извлечение значений. В замер включены запуск потоков, получение транзакций и ожидание всех результатов.'))
SECTIONS = dict(core=CORE, variants=STRATEGIES, disk=CASES, memory=CASES, layout=LAYOUT)
LABELS = {k: (label, unit) for part, cases in SECTIONS.items() for key, _, label, _, unit, *_ in cases for k in [(part, key)]}
for key, limit in CACHE.items():
    LABELS['cache', key] = (f'Select · 4 потока · кеш {limit} МиБ · проход {key[-1]}', 'запр/с')


def need(ok, what):
    if not ok:
        raise ValueError(what)


def process_peaks(path):
    expected = {(g, e, r) for g in PROCESS_GROUPS for e in ENGINES if g == 'core' or e != 'sqlite'
                for r in range(1, 7)}
    samples = defaultdict(list)
    with path.open(encoding='ascii', newline='') as source:
        for row in csv.DictReader(source):
            g, e, r = row['group'], row['engine'], int(row['run'])
            need((g, e, r) in expected, 'duplicate or unexpected process')
            expected.remove((g, e, r))
            peaks = int(row['peak_working_set_bytes']), int(row['peak_commit_bytes'])
            need(min(peaks) > 0, 'invalid memory peak')
            samples[g, e].append(peaks)
    need(not expected, 'missing process')
    return [(label, NAMES[e], *(number(median(values) / 1048576, 2)
                                for values in zip(*samples[g, e])))
            for g, label in PROCESS_GROUPS.items() for e in ENGINES if (g, e) in samples]


def load(folder):
    def records(name):
        return [json.loads(v) for v in (folder / (name + '.jsonl')).read_text().splitlines()]
    api = json.loads((folder / 'api-env.json').read_text())
    core = json.loads((folder / 'core-env.json').read_text())
    edition, expected_sha = build_for_run(folder)
    need(api.get('edition', 'v1') == edition and api['dotnet_sha256'] == expected_sha
         and digest(folder / 'input.bin') == api['sha256'], 'API identity')
    api['edition'] = edition
    if edition == 'v3':
        need(api['rustc'].startswith('rustc 1.101.0 ')
             and digest(folder / 'target/release/libdbreeze.rlib') == api['library'], 'Rust v3 identity')
        api['peaks'] = process_peaks(folder / 'process.csv')
    need(api['version'] == '0.117.0' and api['runtime'].startswith('8.') and api['tiered_compilation'] is False,
         'unexpected build or runtime settings')
    need(core['files']['bin/Core/release/DBreeze.dll'].upper() == expected_sha, 'Core identity')
    need(core['files']['sqlite3.dll'].upper() == SQLITE_SHA, 'SQLite identity')
    for f, sha in core['files'].items():
        need(digest(folder / f) == sha, f)
    need(datetime.fromisoformat(api['start']) < datetime.fromisoformat(api['finish']) <=
         datetime.fromisoformat(core['start']) < datetime.fromisoformat(core['finish']), 'overlapping series')
    data = defaultdict(list)
    checks = {}
    rows = records('core')
    expected = [(n, e) for n, order in enumerate(ORDERS, 1) for e in order]
    need([(r['run'], r['engine']) for r in rows] == expected, 'core order or missing runs')
    for r in rows:
        check(r['rows'], r['engine'], checks)
        for key, value in r['rows'].items():
            data['core' if key in STD else 'variants', key, r['engine']].append(value)
    rows = records('api')
    expected = [(group, mode, r, e) for group in ('rows', 'search') for mode in ('disk', 'memory')
              for r in range(1, 7) for e in (('net', 'rust') if r % 2 else ('rust', 'net'))]
    need([(r['group'], r['mode'], r['run'], r['engine']) for r in rows] == expected, 'API order or missing runs')
    checks = {}
    neighbors = set()
    reference = truth(folder / 'input.bin')
    for r in rows:
        search = r['group'] == 'search'
        counts = {k: n for k, g, _, _, _, n, _ in CASES if (g >= 5) == search}
        need(counts.keys() == r['rows'].keys(), 'API workloads')
        if search:
            correct = hits(r['ids'], reference)
            need(correct == api['top10_hits'][f"{r['mode']}-{r['engine']}-{r['run']}"], 'recall')
            neighbors.add(tuple(r['ids']))
        else:
            need(not r['ids'], 'unexpected neighbors')
        for k, (n, ns, total) in r['rows'].items():
            need(n == counts[k] and ns > 0 and checks.setdefault(k, total) == total, k)
            if k in ('exact', 'substring'):
                need(total == 99990000, k)
            data[r['mode'], k, r['engine']].append([n, ns, total, None, None])
    need(len(neighbors) == 1, 'neighbor lists differ, report must describe differences')
    api['ids_sha256'] = hashlib.sha256(json.dumps(list(next(iter(neighbors))), separators=(',', ':')).encode()).hexdigest()
    layout = json.loads((folder / 'layout-env.json').read_text())
    need(datetime.fromisoformat(core['finish']) <= datetime.fromisoformat(layout['start']) <
         datetime.fromisoformat(layout['finish']), 'layout overlap')
    core['layout'] = layout
    if edition in ('v2', 'v3'):
        need(layout['files']['bin/Layout/release/DBreeze.dll'].upper() == expected_sha, 'Layout identity')
    for f, sha in layout['files'].items():
        need(digest(folder / f) == sha, f)
    rows = records('layout')
    need([(r['run'], r['engine']) for r in rows] == [(n, e) for n in range(1, 7)
         for e in (('net', 'rust') if n % 2 else ('rust', 'net'))], 'layout order')
    expected_sum = {'small': checks['forward']}
    for r in rows:
        expected = {case[0] for case in LAYOUT}
        if r['engine'] == 'rust':
            expected.update(CACHE)
        need(set(r['rows']) == expected, 'layout cases')
        for k, v in r['rows'].items():
            ref = expected_sum.setdefault('large' if k.startswith('large') or k in CACHE else 'small', v[2])
            need(v[2] == ref and v[1] > 0 and v[3] == v[0] == 100000, 'layout result')
            if k in CACHE:
                need(len(v) == 6 and 0 < v[5] <= CACHE[k] * 1048576, 'cache usage')
            data['cache' if k in CACHE else 'layout', k, r['engine']].append(v)
    need({k for k, _, *_ in CORE} == set(STD) and {k for k, _, *_ in STRATEGIES} == set(EXTRA), 'coverage')
    for section, cases in SECTIONS.items():
        for key, _, _, _, _, n, _ in cases:
            for e in ENGINES if section == 'core' else ENGINES[:2]:
                series = data[section, key, e]
                need(len(series) == 6 and all(item[0] == n for item in series), (section, key, e))
    return dict(data), api, core


def number(x, dec=0):
    return f'{x:,.{dec}f}'.replace(',', ' ').replace('.', ',')


def rate(values):
    return values[0][0] * 1e9 / median(v[1] for v in values)


def ratio(x):
    return number(x, 2) + '×'


def speeds(data, section, key):
    return {e: rate(data[section, key, e]) for e in (ENGINES if section == 'core' else ENGINES[:2])}


def export(data, out, meta):
    with out.open('w', newline='', encoding='utf-8-sig') as f:
        writer = csv.writer(f)
        writer.writerow(['suite', 'case', 'operation', 'engine', 'run', 'unit', 'operations', 'elapsed_ns', 'ops_per_second', 'checksum', 'returned_or_affected', 'db_bytes', 'top10_hits_of_2000', 'cache_page_bytes'])
        for (s, k, e), samples in sorted(data.items()):
            label, unit = LABELS[s, k]
            for i, (n, ns, total, returned, size, *pages) in enumerate(samples, 1):
                score = meta['top10_hits'][f'{s}-{e}-{i}'] if k == 'knn' else None
                writer.writerow([s, k, label, e, i, unit, n, ns, f'{n*1e9/ns:.6f}', total, returned, size, score, pages[0] if pages else None])


def cell(samples, e, fastest, base, strategy):
    speed = rate(samples)
    times = [v[1] / 1e6 for v in samples]
    ms = median(times)
    warning = '<sup title="Максимальное время более чем в полтора раза превышает минимальное">†</sup>' if max(times) > 1.5 * min(times) else ''
    note = ''
    if base:
        note = f'<small>{ratio(speed/base)} {"к обычному вызову" if strategy else "к SQLite"}</small>'
    return f"""<td class="metric {e} {'best' if speed==fastest else ''}">
        <span class="rate">{number(speed)}</span><span class="duration">{number(ms,2)}</span>{warning}
        <span class="track"><i style="width:{speed/fastest*100:.3f}%"></i></span>{note}</td>"""


def table(data, section):
    engines = ENGINES if section == 'core' else ENGINES[:2]
    items = ['<div class="scroll"><table class="scores"><thead><tr><th>Операция и объём</th>']
    for e in engines:
        items.append(f'<th class="{e}"><i class="dot"></i>{NAMES[e]}</th>')
    items.append('<th class="ratio">Rust / .NET</th></tr></thead>')
    previous = None
    for key, g, label, volume, unit, n, desc in SECTIONS[section]:
        if previous != g:
            if previous is not None:
                items.append('</tbody>')
            title = GROUPS[g]
            if section == 'variants':
                title = 'Стратегии записи'
            elif section == 'layout':
                title = 'Обход SelectForward' if g == 2 else 'Точечный Select · одинаковая работа на 1 и 4 потоках'
            items.append(f'<tbody><tr class="category"><th colspan="{len(engines)+2}">{title}</th></tr>')
            previous = g
        speed = speeds(data, section, key)
        fastest = max(speed.values())
        r = speed['rust'] / speed['net']
        color = 'rust' if r > 1.03 else 'net' if r < 0.97 else 'tie'
        rowid = f'{section}-{key}'
        items.append(f"""<tr class="work" data-filter="{escape(label+' '+key+' '+title)}">
          <th scope="row"><button type="button" aria-expanded="false" aria-controls="{rowid}"><span class="expand">+</span>
          <span>{escape(label)}<small>{escape(volume)} · <span class="rate">{unit}</span><span class="duration">мс за серию</span></small></span></button></th>""")
        details = []
        for e in engines:
            samples = data[section, key, e]
            base = (speed['sqlite'] if section == 'core' and e != 'sqlite' else
                  rate(data['core', EXTRA[key], e]) if section == 'variants' else None)
            items.append(cell(samples, e, fastest, base, section == 'variants'))
            times = [s[1] / 1e6 for s in samples]
            sizes = [s[4] for s in samples]
            size = f' · {number(median(sizes)/1048576,2)} МиБ' if all(sizes) else ''
            details.append(f'<p><b class="{e}">{NAMES[e]}</b> {" · ".join(number(t,2) for t in times)} мс{size}</p>')
        items.append(f'<td class="ratio"><strong class="{color}">{ratio(r)}</strong></td></tr>')
        items.append(f"""<tr class="detail" id="{rowid}"><td colspan="{len(engines)+2}"><div>
          <p>{escape(desc)}</p><p class="caps">Время шести повторов{"" if section not in ("core","variants") else " и медианный размер каталога"}</p>
          {"".join(details)}</div></td></tr>""")
    return ''.join(items) + '</tbody></table></div>'


def cache_table(data):
    rows = []
    for step, title in [(1, 'Первый проход'), (2, 'Повтор тех же запросов')]:
        sizes = (32, 320)
        series = [data['cache', f'cache{size}_{step}', 'rust'] for size in sizes]
        speeds = [rate(samples) for samples in series]
        cells = ''.join(cell(samples, 'rust', max(speeds), None, False) for samples in series)
        rows.append(f"""<tr class="work" data-filter="Select cache кеш Rust 4 потока {title}">
            <th scope="row"><button type="button" aria-expanded="false" aria-controls="cache-{step}">
            <span class="expand">+</span><span>{title}<small>4 × 25 000 · <span class="rate">запр/с</span>
            <span class="duration">мс за серию</span></small></span></button></th>{cells}
            <td class="ratio"><strong class="rust">{ratio(speeds[1]/speeds[0])}</strong></td></tr>
            <tr class="detail" id="cache-{step}"><td colspan="4"><div>
            <p class="caps">Время шести повторов и медианный объём страниц после прохода</p>""")
        for size, samples in zip(sizes, series):
            times = ' · '.join(number(v[1]/1e6, 2) for v in samples)
            pages = number(median(v[5] for v in samples)/1048576, 2)
            rows.append(f'<p><b class="rust">До {size} МиБ</b> {times} мс · {pages} МиБ</p>')
        rows.append('</div></td></tr>')
    return ''.join(rows)


def cards(data, edition):
    parts = []
    highlights = [('core', 'random', 'Случайный Insert', 'rust', 'net'),
                  ('core', 'batch', 'Insert по 1 000 записей', 'sqlite', 'net'),
                  ('disk', 'knn', 'HNSW · Top 10', 'rust', 'net')]
    if edition == 'v3':
        highlights = [('core', 'seq', 'Последовательный Insert', 'rust', 'net'),
                      ('core', 'read4', 'Select · четыре читателя', 'rust', 'net'),
                      ('core', 'parallel', 'Insert · 20 писателей', 'rust', 'net')]
    for s, k, label, a, b in highlights:
        v = speeds(data, s, k)
        unit = LABELS[s, k][1]
        parts.append(f"""<a href="#{s}-{k}" class="card"><span>{label} ↘</span>
            <strong>{ratio(v[a]/v[b])}</strong>
            <em>{NAMES[a]} / {NAMES[b]}</em>
            <small>{number(v[a])} и {number(v[b])} {unit}</small></a>""")
    return ''.join(parts)


COMPARISON = (
    ('core', 'seq', 'Последовательный Insert · 1 млн'),
    ('core', 'random', 'Случайный Insert · 1 млн'),
    ('core', 'update', 'Случайный Update · 250 тыс.'),
    ('core', 'delete', 'Случайный Remove · 100 тыс.'),
    ('core', 'point', 'Точечный Select · 1 млн ключей'),
    ('core', 'read4', 'Select в 4 потока · 1 млн ключей'),
    ('disk', 'vector_insert', 'HNSW · построение на диске'),
    ('disk', 'knn', 'HNSW · Top-10 на диске'),
    ('memory', 'vector_insert', 'HNSW · построение в памяти'),
    ('memory', 'knn', 'HNSW · Top-10 в памяти'),
)


def prior_comparison(data, edition, sizes=None):
    if edition == 'v1':
        return []
    if edition == 'v3':
        prior, suffix, engine = 'v2', '-v2', 'rust'
        groups = dict(core='1 млн', variants='Варианты', disk='Диск', memory='Память', layout='Размещение')
        cases = [(section, key, f'{groups[section]} · {label}') for section, items in SECTIONS.items()
                 for key, _, label, *_ in items]
    else:
        prior, suffix, engine, cases = 'v1', '', 'net', COMPARISON
    with (ROOT / '_docs/benchmarks' / (STEM + suffix + '.csv')).open(encoding='utf-8-sig', newline='') as source:
        rows = list(csv.DictReader(source))
    result = []
    for section, key, label in cases:
        before = [row for row in rows if (row['suite'], row['case'], row['engine']) == (section, key, engine)]
        current = data[section, key, engine]
        need(len(before) == 6 and {int(row['run']) for row in before} == set(range(1, 7)),
             f'{prior} comparison is incomplete for {key}')
        need(all(int(row['operations']) == current[0][0] and int(row['checksum']) == current[0][2]
                 and row['unit'] == LABELS[section, key][1] for row in before),
             f'{prior} workload differs for {key}')
        old_times = [int(row['elapsed_ns']) for row in before]
        old = current[0][0] * 1e9 / median(old_times)
        new = rate(current)
        result.append((label, LABELS[section, key][1], old, new))
        if edition == 'v3' and sizes is not None and (section == 'variants' or
                (section == 'core' and key in ('seq', 'batch', 'random', 'parallel', 'update', 'delete'))):
            previous = median(int(row['db_bytes']) for row in before)
            rust = median(row[4] for row in current)
            net = median(row[4] for row in data[section, key, 'net'])
            need(min(previous, rust, net) > 0, 'missing file size')
            sizes.append((LABELS[section, key][0], *(number(n, int(n % 1 != 0))
                          for n in (net, previous, rust, rust - previous))))
    return result


def comparison_info(edition):
    if edition == 'v3':
        return ('DBreezeRust', 'v2', STEM + '-v2',
                'Версия крейта в обоих прогонах 0.117.0. В v2 использован rustc 1.92.0, в v3 — 1.101.0. '
                'Помимо изменений движка, на разницу влияют компилятор и загрузка компьютера.')
    return '.NET 1.148', 'v1', STEM, 'Медианы двух отдельных запусков.'


def render(data, api, core, target, stem, comparison):
    def rel(section, key):
        v = speeds(data, section, key)
        return ratio(v['rust'] / v['net'])

    def effect(engine):
        return ratio(rate(data['layout', 'ordered', engine]) / rate(data['layout', 'shuffled', engine]))

    def scaling(engine, table):
        return ratio(rate(data['layout', table + '4', engine]) / rate(data['layout', table + '1', engine]))

    def cost(key, engine):
        return median(t[4] for t in data['variants', key, engine]) / 1048576

    def saved(engine):
        return number(cost('update_append', engine) - cost('update_rks', engine), 2)

    def cache_gain(step):
        return ratio(rate(data['cache', f'cache320_{step}', 'rust']) /
                     rate(data['cache', f'cache32_{step}', 'rust']))

    parallel = speeds(data, 'core', 'read4')
    scores = set(api['top10_hits'].values())
    need(len(scores) == 1, 'different recall')
    score = next(iter(scores))
    start = datetime.fromisoformat(api['start'])
    end = datetime.fromisoformat(core['layout']['finish'])
    stamps = {**core['files'], **core['layout']['files'], 'DBreezeRust .rlib': api['library'],
            'input.bin': api['sha256'], 'HNSW · ID (JSON)': api['ids_sha256']}
    fingerprint = ''.join(f'<tr><th>{escape(k)}</th><td><code>{v.upper()}</code></td></tr>' for k, v in stamps.items())
    date = start.strftime('%d.%m.%Y')
    if end.date() != start.date():
        date += ' — ' + end.strftime('%d.%m.%Y')
    edition = api['edition']
    if comparison:
        engine, prior, link, note = comparison_info(edition)
        rows = ''.join(f'<tr><th scope="row">{escape(label)}</th><td>{number(old)} {unit}</td>'
                       f'<td>{number(new)} {unit}</td><td>{ratio(new/old)}</td></tr>'
                       for label, unit, old, new in comparison)
        changes = f"""<details class="revision"><summary>{engine} · изменения относительно {prior}</summary>
<p>{note} В CSV сохранён разброс всех повторов. <a href="{link}.html">Отчёт {prior}</a></p>
<div class="scroll"><table><thead><tr><th>Операция</th><th>{prior}</th><th>{edition}</th><th>{edition} / {prior}</th></tr></thead>
<tbody>{rows}</tbody></table></div></details>"""
    else:
        changes = ''
    fields = dict(date=date, cards=cards(data, edition), cpu=escape(api['cpu']), threads=api['threads'],
                runtime=api['runtime'], windows=escape(api['os']), rustc=escape(api['rustc']),
                drive=escape(api['volume']), fingerprint=fingerprint, score=number(score),
                recall=number(score / 20, 2) + '%', layout_net=effect('net'), layout_rust=effect('rust'),
                scale_net_small=scaling('net', 'ordered'), scale_net_large=scaling('net', 'large'),
                scale_rust_small=scaling('rust', 'ordered'), scale_rust_large=scaling('rust', 'large'),
                disk_random=rel('disk', 'random'), core_random=rel('core', 'random'),
                read4_ratio=ratio(parallel['rust'] / parallel['net']),
                core_update=rel('core', 'update'), core_delete=rel('core', 'delete'),
                first_gain=cache_gain(1), repeat_gain=cache_gain(2),
                cache_used=number(median(v[5] for v in data['cache', 'cache320_2', 'rust']) / 1048576, 2),
                change_net=saved('net'), change_rust=saved('rust'),
                records=number(sum(map(len, data.values()))),
                start=api['start'], end=core['layout']['finish'], stem=stem, edition=edition,
                comparison=changes, dotnet_sha256=api['dotnet_sha256'])
    fields.update({key: table(data, key) for key in SECTIONS})
    fields['cache'] = cache_table(data)
    fields['process_memory'] = ''
    fields['peaks_link'] = ''
    fields['workload_note'] = ''
    fields['directory_sizes'] = ''
    if 'peaks' in api:
        fields['peaks_link'] = '<a href="#peaks">Пики памяти</a>'
        fields['workload_note'] = '<p>Запросы WABI в одной транзакции повторно используют один блок индекса. Скорость первого запроса и поиск по разным блокам здесь не измерялись отдельно.</p>'
        sizes = ''.join(f'<tr><th scope="row">{escape(label)}</th><td>{net}</td><td>{old}</td><td>{new}</td><td>{delta}</td></tr>'
                        for label, net, old, new, delta in api['sizes'])
        fields['directory_sizes'] = f"""<details class="revision" id="sizes">
<summary>Размеры баз после записи · байты</summary><p>{SIZE_NOTE}</p>
<div class="scroll"><table><thead><tr><th>Операция</th><th>.NET 1.148</th><th>Rust v2</th>
<th>Rust v3</th><th>Rust v3 − v2</th></tr></thead><tbody>{sizes}</tbody></table></div></details>"""
        rows = ''.join(f'<tr><th scope="row">{label}</th><td>{engine}</td><td>{ws}</td><td>{commit}</td></tr>'
                       for label, engine, ws, commit in api['peaks'])
        fields['process_memory'] = f"""<section id="peaks">
<h2>Пиковая память процессов</h2>
<p class="lead">{PEAK_NOTE}</p>
<div class="scroll"><table><thead><tr><th>Группа</th><th>Движок</th><th>Рабочий набор, МиБ</th>
<th>Частная память, МиБ</th></tr></thead><tbody>{rows}</tbody></table></div>
<p class="note"><a href="{stem}-process.csv">Счётчики Windows для каждого процесса · CSV</a></p></section>"""
    text = Path(__file__).with_name('report.html').read_text(encoding='utf8')
    for key, value in fields.items():
        text = text.replace('{{' + key + '}}', str(value))
    need('{{' not in text, 'template argument missing')
    target.write_text(text, encoding='utf8')


def markdown(data, meta, out, stem, comparison):
    headers = ['Три движка · 1 млн строк', 'Варианты записи DBreeze · 1 млн строк',
             'API DBreeze · диск', 'API DBreeze · память', 'Порядок вставки и параллельное чтение · диск']
    edition = meta['edition']
    method = 'benchmarks-1.148' + ('-' + edition if edition != 'v1' else '')
    lines = [f'# DBreeze .NET 1.148, DBreezeRust 0.117.0 и SQLite 3.55.0 · {edition}', '',
             f'[Интерактивный отчёт]({stem}.html) · [Все замеры]({stem}.csv) · [Методика](../okf/{method}.md)', '',
           f'Windows x64 · {meta["cpu"]} · .NET {meta["runtime"]} · {meta["rustc"]}', '',
           'Скорость рассчитана по медиане времени шести повторов. В последнем столбце 2,00× означает двукратное преимущество Rust по скорости. Знак † отмечает серии, где максимальное время больше минимального более чем в 1,5 раза.']
    if comparison:
        engine, prior, link, note = comparison_info(edition)
        title = f'{engine} · изменения относительно {prior}'
        lines.extend(['', f'<details><summary>{title}</summary>' if edition == 'v3' else '## ' + title, '',
                      f'{note} [Отчёт {prior}]({link}.md)', '',
                      f'| Операция | Ед. | {prior} | {edition} | {edition} / {prior} |', '|:---|:---|---:|---:|---:|'])
        for label, unit, old, new in comparison:
            lines.append(f'| {label} | {unit} | {number(old)} | {number(new)} | {ratio(new/old)} |')
        if edition == 'v3':
            lines.extend(['', '</details>'])
    need(len(headers) == len(SECTIONS), 'section titles')
    for (s, cases), title in zip(SECTIONS.items(), headers):
        engines = ENGINES if s == 'core' else ENGINES[:2]
        lines.extend(['', '## ' + title, ''])
        if s in ('core', 'disk', 'memory'):
            lines.extend([('Основная таблица заполнена по порядку, значения по 256 байт. Диапазоны и префиксы измерены в строках в секунду.' if s == 'core' else
                           'Основная таблица заполнена случайно, 100 000 ключей. Для диапазонов и префиксов указаны запросы в секунду.'), ''])
        lines.extend(['| Операция | Объём | Ед. | ' + ' | '.join(NAMES[e] for e in engines) + ' | Rust / .NET |',
                      '|:---|---:|:---|' + '---:|' * (len(engines) + 1)])
        for k, _, label, volume, unit, *_ in cases:
            ratios = speeds(data, s, k)
            cells = []
            for e in engines:
                val = number(ratios[e])
                if ratios[e] == max(ratios.values()):
                    val = f'**{val}**'
                times = [a[1] for a in data[s, k, e]]
                cells.append(val + ('†' if max(times) > min(times) * 1.5 else ''))
            lines.append('| ' + ' | '.join([label, volume, unit, *cells, ratio(ratios['rust'] / ratios['net'])]) + ' |')
        if s in ('disk', 'memory'):
            lines.extend(['', f"Recall@10 в обоих движках составил {number(next(iter(meta['top10_hits'].values()))/20,2)}%. Идентификаторы и их порядок совпали."])
            if 'peaks' in meta:
                lines.extend(['', 'В серии WABI запросы одной транзакции многократно обращаются к одному блоку. Время первого запроса отдельно не измерялось.'])
        if s == 'variants' and meta['sizes']:
            lines.extend(['', '## Размеры баз после записи · байты', '', SIZE_NOTE, '',
                          '| Операция | .NET 1.148 | Rust v2 | Rust v3 | Rust v3 − v2 |',
                          '|:---|---:|---:|---:|---:|'])
            lines.extend('| ' + ' | '.join(row) + ' |' for row in meta['sizes'])
    lines.extend(['', '## Кеш страниц DBreezeRust · 1 млн строк', '',
                  'Четыре потока дважды читают те же 100 000 ключей. Перед первой серией каждого лимита база открывается заново. Объём страниц измерен после прохода.', '',
                  '| Лимит | Проход | Запросов/с | Страницы, МиБ |', '|---:|---:|---:|---:|'])
    for key, limit in CACHE.items():
        samples = data['cache', key, 'rust']
        pages = number(median(v[5] for v in samples)/1048576, 2)
        times = [v[1] for v in samples]
        mark = '†' if max(times) > min(times)*1.5 else ''
        lines.append(f'| {limit} МиБ | {key[-1]} | {number(rate(samples))}{mark} | {pages} |')
    if 'peaks' in meta:
        lines.extend(['', '## Пиковая память процессов', '', PEAK_NOTE, '',
                      '| Группа | Движок | Рабочий набор, МиБ | Частная память, МиБ |',
                      '|:---|:---|---:|---:|'])
        lines.extend('| ' + ' | '.join(row) + ' |' for row in meta['peaks'])
        lines.extend(['', f'[Счётчики Windows для каждого процесса]({stem}-process.csv)'])
    out.write_text('\n'.join(lines) + '\n', encoding='utf8')


def main(folder, out):
    data, api, core = load(folder)
    stem = STEM if api['edition'] == 'v1' else STEM + '-' + api['edition']
    api['sizes'] = []
    comparison = prior_comparison(data, api['edition'], api['sizes'])
    out.mkdir(parents=True, exist_ok=True)
    export(data, out / (stem + '.csv'), api)
    if 'peaks' in api:
        (out / (stem + '-process.csv')).write_bytes((folder / 'process.csv').read_bytes())
    render(data, api, core, out / (stem + '.html'), stem, comparison)
    markdown(data, api, out / (stem + '.md'), stem, comparison)
    print('PASS', len(data), 'series,', sum(map(len, data.values())), 'measurements')


if __name__ == '__main__':
    main(Path(sys.argv[1]), Path(sys.argv[2]))
