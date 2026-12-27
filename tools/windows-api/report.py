# -*- coding: utf-8 -*-
"""Validate complete Windows runs and render the same measurements for HTML and Markdown."""
import csv
import datetime
import heapq
import itertools
import json
import math
import os
from array import array
from pathlib import Path
from statistics import median
import sys

from measure import ENGINES, IDENTITY, digest

BASE = Path(__file__).resolve().parent
STEM = "windows-api-1.147"
MODES = {"disk": "Диск", "memory": "В памяти"}
GROUPS = ["Запись и удаление", "Точечное чтение", "Диапазоны и обходы",
          "Параллельная работа", "Вложенные таблицы", "Текстовый поиск · WABI", "Векторный поиск · HNSW"]
# Key, section, label, measured work, rate unit, work per run, detailed operation.
CASES = [
    ("seq", 0, "Insert · по порядку", "100 000 ключей", "зап/с", 100000, "Ключи Int64 от 0 до 99 999, одна транзакция с Commit."),
    ("random", 0, "Insert · случайно", "100 000 ключей", "зап/с", 100000, "Перестановка тех же ключей без повторов. Прямая вставка в пустую таблицу без сортировщика."),
    ("update", 0, "Update · случайно", "25 000 ключей", "зап/с", 25000, "Повторный Insert по существующим ключам. Значение изменяется с сохранением длины. После Commit сверяются все обновлённые байты."),
    ("delete", 0, "RemoveKey · случайно", "10 000 ключей", "зап/с", 10000, "Удаление ранее обновлённых ключей. После Commit сверяются число оставшихся строк и отсутствие всех удалённых ключей."),
    ("point", 1, "Select · попадания", "100 000 запросов", "запр/с", 100000, "По одному запросу ко всем ключам в случайном порядке. Значение полностью извлекается."),
    ("mixed", 1, "Select · 90% попаданий", "100 000 запросов", "запр/с", 100000, "Каждый десятый ключ заведомо отсутствует. Для найденных ключей читается значение."),
    ("range32", 2, "Range · 32 строки", "3 125 диапазонов", "запр/с", 3125, "SelectForwardFromTo, нижняя граница включена, верхняя исключена. Непересекающиеся блоки в переставленном порядке. Всего 100 000 строк."),
    ("range1000", 2, "Range · 1 000 строк", "100 диапазонов", "запр/с", 100, "Те же границы и порядок выбора блоков. Результат каждого запроса прочитан целиком. Всего 100 000 строк."),
    ("prefix", 2, "Prefix · 256 строк", "390 префиксов", "запр/с", 390, "SelectForwardStartsWith по семи старшим байтам ключа. Прочитаны все 99 840 строк из полных групп."),
    ("forward", 2, "SelectForward", "100 000 строк", "стр/с", 100000, "Полный обход по возрастанию с чтением всех значений."),
    ("backward", 2, "SelectBackward", "100 000 строк", "стр/с", 100000, "Полный обход по убыванию с чтением всех значений."),
    ("read4", 3, "Select · 4 потока", "4 × 25 000", "запр/с", 100000, "Четыре одновременных читателя одной таблицы. Каждый читает свою четверть общей перестановки. Показана общая скорость, включая запуск потоков."),
    ("write4", 3, "Insert · 4 потока", "4 × 25 000", "зап/с", 100000, "Каждый поток пишет в собственную пустую таблицу одного движка. Замер включает запуск потоков и четыре Commit. Конкуренция за одну таблицу здесь не измерялась."),
    ("nested_insert", 4, "Nested · Insert", "25 000 ключей", "зап/с", 25000, "Открытие двух уровней вложенности и вставка в дочернюю таблицу в переставленном порядке. Int32 → Int32, один Commit."),
    ("nested_select", 4, "Nested · Select", "25 000 запросов", "запр/с", 25000, "Чтение тех же ключей в другой перестановке через открытый дескриптор второго уровня."),
    ("nested_scan", 4, "Nested · SelectForward", "25 000 строк", "стр/с", 25000, "Полное чтение значений одной вложенной таблицы после точечных запросов."),
    ("text_insert", 5, "TextInsert · индекс", "10 000 документов", "док/с", 10000, "Синхронно индексируются короткие искусственные документы. У каждого одно слово для поиска подстроки и один точный тег. Commit включён."),
    ("exact", 5, "Поиск точного тега", "200 × 100 ID", "запр/с", 200, "Точный тег tag000…tag099. Два прохода по 100 запросам, каждый возвращает 100 ID. Считываются все ID."),
    ("substring", 5, "Поиск подстроки", "200 × 100 ID", "запр/с", 200, "Шесть символов внутри слова, например de042e в code042end. Два прохода по 100 запросам. Считываются все ID."),
    ("vector_insert", 6, "VectorsInsert · граф", "10 000 × 32", "вект/с", 10000, "Один вызов на 10 000 векторов float32, размерность 32. Один исполнитель, без квантования. Построение графа и Commit."),
    ("knn", 6, "Поиск · Top 10", "200 × 10 ID", "запр/с", 200, "200 новых запросов из того же распределения в отдельной транзакции. Для каждого сохранены десять ID. Recall@10 рассчитан отдельно точным перебором по косинусному сходству."),
]
COUNTS = {k: n for k, _, _, _, _, n, _ in CASES}


def truth(path):
    # Raw f32 input, double-precision dot products. The query norm is
    # constant for a given query and cannot change the top ten.
    with path.open("rb") as f:
        n = int.from_bytes(f.read(4), "little")
        assert n == 100000 and sys.byteorder == "little"
        f.seek(n * 4, 1)
        data = array("f")
        data.fromfile(f, 10200 * 32)
        assert not f.read(1)
    vectors = [tuple(data[i:i + 32]) for i in range(0, len(data), 32)]
    base = [(v, math.hypot(*v)) for v in vectors[:10000]]

    def dot(v, q):
        return sum(a * b for a, b in zip(v, q))
    result = []
    for q in vectors[10000:]:
        best = heapq.nlargest(11, ((dot(v, q) / norm, i) for i, (v, norm) in enumerate(base)))
        if best[9][0] == best[10][0]:
            raise ValueError("Tied reference neighbors")
        result.append({i for _, i in best[:10]})
    return result


def hits(ids, reference):
    if len(ids) != 2000 or len(reference) != 200:
        raise ValueError("Missing nearest neighbors")
    total = 0
    for j, correct in enumerate(reference):
        row = set(ids[10 * j:10 * j + 10])
        if len(row) != 10 or min(row) < 0 or max(row) >= 10000:
            raise ValueError("Duplicate or unknown ID")
        total += len(row & correct)
    return total


def validate(entries, reference):
    checks = {}
    rows = {mode: {k: [[] for _ in ENGINES] for k in COUNTS} for mode in MODES}
    quality = {mode: [[] for _ in ENGINES] for mode in MODES}
    expected = [(group, mode, run, e) for group in ("rows", "search") for mode in MODES
                for run, order in enumerate(itertools.permutations(ENGINES), 1) for e in order]
    if [(r["group"], r["mode"], r["run"], r["engine"]) for r in entries] != expected:
        raise ValueError("Incomplete, reordered or duplicate run")
    for record in entries:
        mode = record["mode"]
        engine = ENGINES.index(record["engine"])
        search = record["group"] == "search"
        if set(record["observed"]) != {k for k, g, *_ in CASES if (g >= 5) == search}:
            raise ValueError("Unexpected scenario set")
        for key, (n, ns, check) in record["observed"].items():
            if n != COUNTS[key] or not isinstance(ns, int) or ns <= 0 or checks.setdefault(key, check) != check:
                raise ValueError(("Count, time or checksum", key, record["engine"]))
            rows[mode][key][engine].append(ns)
        if search:
            quality[mode][engine].append(hits(record["ids"], reference))
        elif record["ids"]:
            raise ValueError("Unexpected search results")
    for k in ("exact", "substring"):
        if checks[k] != 99990000:
            raise ValueError("Unexpected document IDs")
    return rows, quality, checks


def rate(key, ns):
    return COUNTS[key] * 1e9 / median(ns)


def pretty(n):
    return f"{n:,.0f}".replace(",", " ")


def ratio(x):
    return f"{x:.2f}×".replace(".", ",")


def description(meta):
    return [
        f"Windows AMD64, {meta['cpu']}, {meta['threads']} логических процессоров. Release, .NET {meta['runtime']} с DOTNET_TieredCompilation=0, {meta['rustc']}. Одновременно работает только одна реализация.",
        "Шесть повторов в шести перестановках трёх движков. В каждом процессе сначала отдельный прогрев на 4 000 строках или 1 000 документах и векторах, затем измерение на новой базе. Показана медиана времени шести повторов. Скорость равна объёму работы, делённому на эту медиану.",
        f"Диск и MEMORY измерялись отдельно. На диске использован том {meta.get('volume','D')}, без принудительного сброса кеша ОС. Перед чтением основной таблицы проведён полный обход. Результаты не характеризуют холодный старт.",
        "Основная таблица содержит 100 000 пар Int64 → 256 байт. Значения из заранее созданного набора из 4 096 массивов. В обеих программах использован один файл с перестановкой ключей и векторами, seed 11. Случайные записи идут напрямую, без сортировщика.",
        "Запись включает Commit. Один поток выполняет одну транзакцию на этап записи. Четыре писателя используют разные таблицы. Для диапазонов и обходов значения загружаются сразу, ValuesLazyLoadingIsOn=false. Сверяются контрольные суммы чтения. После Update проверяются все байты изменённых значений. Подготовка данных и отдельные контрольные чтения вынесены за пределы замера.",
        "Для диапазонов и поиска учитывается запрос с чтением всех результатов. Для сплошных обходов учитываются строки. Поиск по синтетическим документам даёт 100 совпадений на запрос. В HNSW один исполнитель, 32 компоненты f32, квантование отключено.",
        "Recall@10 — доля совпадений с десятью ближайшими соседями, найденными полным перебором по косинусному сходству. Точные ответы рассчитаны вне замеров. Скорость поиска следует сравнивать вместе с полнотой.",
        "В столбце 1.147 / 1.138 делим скорость 1.147 на скорость 1.138. Во втором столбце сравнения делим скорость Rust на скорость 1.147. Цвет в HTML показывает направление разницы в медианах. По нему нельзя судить о статистической значимости. Измерения относятся к этой машине и этой нагрузке.",
        "DBreeze.Net8 1.138 используется для исторического сравнения. Эталоном совместимости остаётся 1.147. Сравнение с SQLite послужило образцом для набора операций. SQLite в данном прогоне не участвовала."
    ]


def markdown(meta, rows, quality, date, source):
    lines = ["# DBreeze на Windows AMD64 · скорость API", "",
             f"{date} · DBreeze.Net8 1.138.2026.603 и 1.147.2026.1224 · DBreezeRust 0.117.0", "",
             f"[Цветной отчёт и время выполнения]({STEM}.html) · [Все замеры CSV]({STEM}.csv)", "",
             "Чем выше скорость, тем лучше. В двух правых столбцах показано отношение скоростей. "
             "Например, 2,00× означает вдвое больше операций в секунду, 0,50× — вдвое меньше. "
             "Обозначения зап/с и запр/с различают записи и запросы.", ""]
    for mode, title in MODES.items():
        lines.extend(["## " + title, ""])
        for g, group in enumerate(GROUPS):
            lines.extend(["### " + group, "",
                          "| Операция | Объём | Ед. | .NET 1.138 | .NET 1.147 | Rust | 1.147 / 1.138 | Rust / 1.147 |",
                          "|:---|---:|:---|---:|---:|---:|---:|---:|"])
            for key, idx, name, count, unit, _, _ in CASES:
                if idx != g:
                    continue
                speeds = [rate(key, v) for v in rows[mode][key]]
                cells = [name, count, unit] + [pretty(x) for x in speeds] + [ratio(speeds[1] / speeds[0]), ratio(speeds[2] / speeds[1])]
                fastest = max(speeds)
                for i, x in enumerate(speeds):
                    if x == fastest:
                        cells[3 + i] = "**" + cells[3 + i] + "**"
                lines.append("| " + " | ".join(cells) + " |")
            lines.append("")
        recall = [f"{median(x)/20:.2f}%".replace(".", ",") for x in quality[mode]]
        lines.extend([f"Медиана Recall@10 для .NET 1.138 — **{recall[0]}**, для .NET 1.147 — **{recall[1]}**, для Rust — **{recall[2]}**.", ""])
        parallel = [rate("read4", a) / rate("point", b) for a, b in zip(rows[mode]["read4"], rows[mode]["point"])]
        lines.extend([f"Четыре читателя относительно одного на том же числе запросов дают **{ratio(parallel[0])}** в 1.138, **{ratio(parallel[1])}** в 1.147 и **{ratio(parallel[2])}** в Rust.", ""])
    lines.extend(["## Как измеряли", "", *["- " + s for s in description(meta)], "",
                  "## Воспроизведение", "",
                  "Запуск из корня проекта через PowerShell 7 с локальными DLL обеих версий и установленными зависимостями Cargo.",
                  "", "```powershell", "./tools/windows-api.ps1", "```", "",
                  f"[Стенд C#]({source}/Program.cs) · [Стенд Rust]({source}/compare.rs) · [Порядок запуска]({source}/measure.py) · [Проверка результатов]({source}/report.py)", "",
                  "| Файл | SHA-256 |", "|:---|:---|"])
    for what, digest_value in [("DBreeze.Net8 " + e, x.split()[1]) for e, x in meta['comparators'].items()] + [
            ("libdbreeze.rlib", meta["library"]), ("Входной набор", meta["sha256"])]:
        lines.append(f"| {what} | `{digest_value}` |")
    return "\n".join(lines) + "\n"


def export_csv(path, rows, quality, checks):
    with path.open("w", encoding="utf-8-sig", newline="") as out:
        w = csv.writer(out, delimiter=";")
        w.writerow(["storage", "workload", "api", "engine", "round", "position", "count", "unit", "elapsed_ns", "per_second", "checksum", "hits_at_10", "neighbors_total"])
        orders = list(itertools.permutations(ENGINES))
        for mode, group in rows.items():
            for key, _, name, _, unit, n, _ in CASES:
                for i, engine in enumerate(ENGINES):
                    for j, ns in enumerate(group[key][i]):
                        w.writerow([mode, key, name, engine, j + 1, orders[j].index(engine) + 1, n, unit, ns, round(n * 1e9 / ns), checks[key],
                                    quality[mode][i][j] if key == "knn" else "", 2000 if key == "knn" else ""])


def render(out, meta, rows, quality, checks):
    date = datetime.datetime.fromisoformat(meta["finish"]).strftime("%d.%m.%Y")
    out.mkdir(parents=True, exist_ok=True)
    source = Path(os.path.relpath(BASE, out)).as_posix() if BASE.drive == out.resolve().drive else BASE.as_uri()
    md = markdown(meta, rows, quality, date, source)
    csv_path = out / (STEM + ".csv")
    export_csv(csv_path, rows, quality, checks)
    data = dict(cases=CASES, groups=GROUPS, rows=rows, quality=quality, method=description(meta), meta=meta, date=date,
                csv=csv_path.read_bytes().decode("utf-8-sig"))
    page = (BASE / "report.html").read_text(encoding="utf-8")
    page = page.replace("__DATA__", json.dumps(data, ensure_ascii=False, separators=(",", ":")).replace("</", "<\\/"))
    (out / (STEM + ".html")).write_text(page, encoding="utf-8")
    (out / (STEM + ".md")).write_text(md, encoding="utf-8")


def main():
    directory, out = map(Path, sys.argv[1:])
    meta = json.loads((directory / "environment.json").read_text(encoding="utf-8"))
    data = directory / "input.bin"
    if (meta["comparators"] != IDENTITY or digest(data) != meta["sha256"] or
            meta["system"] != "Windows" or meta["machine"].upper() != "AMD64" or meta["version"] != "0.117.0" or
            meta["tiered_compilation"] or set(meta["sources"]) != {"Program.cs", "compare.rs", "Compare.csproj"}):
        raise ValueError("Reference or input mismatch")
    for path, sha in meta["sources"].items():
        if digest(BASE / path) != sha:
            raise ValueError("Recheck changed probe " + path)
    entries = [json.loads(line) for line in (directory / "runs.jsonl").read_text(encoding="utf-8").splitlines()]
    rows, quality, checks = validate(entries, truth(data))
    render(out, meta, rows, quality, checks)
    print("Validated", len(entries), "runs, recall hits", quality)
    print(out.resolve())


if __name__ == "__main__":
    main()
