"""Show the saved API inventory and progress recorded by the local build."""
import argparse
import datetime
import hashlib
import html
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from audit_144 import card_summary

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / ".artifacts"
REFERENCE = "1.149.2026.1227 1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A release"
TARGETS = ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
PACKAGE = {"PASS SHA-256 for all packages", "PASS crate source contents",
           *("PASS archive contents " + arch for arch in TARGETS)}
# The comparison tools also stop via sys.exit("Review ..."), without a traceback.
ERROR = re.compile(r"^(?:Review \S|test result: FAILED|error(?:\[E\d+\])?:|Traceback \(|FAIL(?:ED)?\b|"
                   r"\S+ case \d+, \.NET .+, Rust |Exception:|Unhandled exception|(?:.*\.ps1:)?\s*Line \|)", re.M)
PACKAGE_ERROR = re.compile(r"^(?:Unexpected (?:archive set in |crate members:|package entry:)|"
                           r"Incorrect digest or filename:|Source mismatch:|Missing target information|"
                           r"Duplicate ZIP entries or missing dependencies|\S+-\S+ mismatch:)", re.M)


def inventory():
    data = subprocess.check_output([sys.executable, "tools/api.py", "--summary"],
                                   cwd=ROOT, encoding="utf-8").splitlines()
    def parse(line):
        total, _, *fields = line.split()
        return int(total), dict(zip(fields[::2], map(int, fields[1::2])))
    matches = [(index, match) for index, line in enumerate(data) if (match := re.fullmatch(
        r"Expected 1\.147 evidence: (\d+) groups, (\d+) samples linked to (\d+) API entries", line))]
    if len(matches) != 1:
        raise ValueError("Missing or repeated 1.147 evidence summary")
    stop, result = matches[0]
    partial = [re.sub(r"^DBreeze\.", "", s.strip()) for s in data[4:stop]]
    return parse(data[1]), parse(data[2]), partial, tuple(map(int, result.groups()))


def read_log(name, version):
    path = OUT / (name + "-" + version.replace(".", "") + "-1.149.log")
    if not path.is_file():
        return path, "", ""
    stamp = datetime.datetime.fromtimestamp(path.stat().st_mtime).strftime("%d.%m %H:%M:%S")
    return path, stamp, path.read_text(encoding="utf-8-sig", errors="replace")


def progress(text, package=False):
    lines = text.splitlines()
    passed = [line[5:] if line.startswith("PASS ") else line
              for line in lines if line.startswith(("PASS ", "Verified ", "Type-checked ", "Checked type "))]
    errors = ERROR.search(text)
    if errors:
        return "error", "Обнаружена ошибка, см. журнал"
    if not text.strip():
        return "wait", "Нет записей"
    if package:
        # A recheck may append a new digest pass after a failed contents check.
        # Never combine evidence from two attempts or ignore a final failure.
        start = "PASS SHA-256 for all packages"
        begin = max((i for i, line in enumerate(lines) if line == start), default=0)
        attempt = lines[begin:]
        if PACKAGE_ERROR.search("\n".join(attempt)):
            return "error", "Проверка содержимого или контрольных сумм пакетов не прошла"
        if PACKAGE.issubset(attempt):
            return "done", "Проверены SHA-256, исходники и три архива библиотек"
    if not package and "PASS dbreeze-1.crate" in lines and "PASS dbreeze-3.zip" in lines:
        return "done", "Завершён самотест подписи на пробных файлах"
    if passed:
        last = re.split(r"(?:[a-zA-Z]:[\\/]|/mnt/|\.artifacts[/\\])", passed[-1])[0]
        last = last.strip()
        return "seen", last if len(last) <= 102 else last[:102].rstrip() + "…"
    return "seen", "Есть записи, ожидаются результаты"


def completed_groups(text, groups, samples):
    """Count complete domains from one matching comparison, never time or API coverage."""
    lines = text.splitlines()
    if lines.count(REFERENCE) != 1:
        return None
    plan, seen = {}, set()
    for line in lines[lines.index(REFERENCE) + 1:]:
        item = re.fullmatch(r"  (\w+): (\d+) groups, (\d+) samples", line)
        if item:
            if item[1] in plan or seen:
                return None
            plan[item[1]] = (int(item[2]), int(item[3]))
        passed = re.fullmatch(r"PASS 1\.149 (\w+) records and hashes for (\d+) groups", line)
        if passed:
            key = passed[1]
            if key not in plan or key in seen or int(passed[2]) != plan[key][0]:
                return None
            seen.add(key)
    if sum(n for n, _ in plan.values()) != groups or sum(n for _, n in plan.values()) != samples:
        return None
    return sum(plan[key][0] for key in seen), sum(plan[key][1] for key in seen)


def map_report(text, path, total):
    """Match the completed comparison log to the separately saved report."""
    if ERROR.search(text) or not path.is_file():
        return None
    if REFERENCE not in text.splitlines():
        return None
    if not re.search(rf"^{total} \{{.*\}}\r?\nStatic \.NET references by kind ", text, re.M):
        return None
    hashes = re.findall(r"^SHA256\s+([0-9A-Fa-f]{64})\b", text, re.M)
    if len(hashes) != 1:
        return None
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != hashes[0].lower():
        return "error", "Хеш отчёта API отличается от записанного в журнале"
    lines = data.splitlines()
    if len(lines) != total + 1 or any(not row.partition(b"\t")[2].partition(b"\t")[0]
                                     for row in lines[1:]):
        return "error", "В отчёте API есть пропущенные привязки"
    return "done", f"Сверены привязки для {total} позиций API и SHA-256 отчёта"


def results(text):
    # Stop at the first doctest suite so later probes and repeated tests are excluded.
    main = re.split(r"^\s*Doc-tests dbreeze\s*$", text, 1, re.M)
    pattern = r"^test result: ok\. (\d+) passed;"
    total = sum(map(int, re.findall(pattern, main[0], re.M)))
    doc = re.search(pattern, main[1], re.M) if len(main) > 1 else None
    return total + (int(doc[1]) if doc else 0)


def cargo_tests(full, check):
    """Prefer a dedicated test log. Otherwise isolate Cargo's part of check.ps1."""
    path, stamp, text = full
    if not text.strip():
        path, stamp, text = check
        # A standalone rustdoc run contains "running N tests" too. Only use
        # combined logs that contain an actual Cargo test invocation.
        if not re.search(r"^\s*(?:Running (?:unittests |tests[/\\])|Doc-tests dbreeze\s*$)", text, re.M):
            return full
    # Later failures belong to the comparison row, not the Rust suite.
    end = re.search(r"^\s*Doc-tests dbreeze\s*$.*?^test result: (?:ok|FAILED)\.[^\n]*",
                    text, re.M | re.S)
    return path, stamp, text[:end.end()] if end else text


def source_progress(version, text, archive):
    if ERROR.search(text):
        return "error", "Ошибка сборки исходного пакета"
    if not text.strip():
        return "wait", "Нет записей"
    verified = re.search(r"^\s*Verifying dbreeze v" + re.escape(version) + r"\s", text, re.M)
    if verified and re.search(r"^\s*Finished .+ profile", text[verified.end():], re.M) and archive.is_file():
        return "done", f"Cargo проверил {archive.name}"
    return "seen", "Есть записи, ожидается подтверждение Cargo"


def audit_counts(markdown):
    """Only an explicit fix at the start of the status closes a card."""
    entries = {}
    for number, line in re.findall(r"^- \[(V2-\d+)\. (.*)$", markdown, re.M):
        fixed = re.match(r"[^]]+\]\([^)]+\) — Исправлено в \d+\.\d+\.(?: |$)", line)
        entries[number] = entries.get(number, True) and bool(fixed)
    return len(entries), sum(entries.values())


def snapshot(source_only=False):
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    version = re.search(r'^version = "(\d+\.\d+\.\d+)"', cargo, re.M)[1]
    (total, counts), (types, tc), partial, (groups, samples, entries) = inventory()
    full, check, pack = [read_log(name, version) for name in ("full", "check", "pack")]
    # A development build can run the full Cargo suite and refresh the
    # map before check.ps1 starts. Never combine two runs of a suite.
    if not full[1] and not check[1]:
        full = read_log("all", version)
    standalone = not check[1]
    if standalone:
        check = read_log("remap", version)
    completed = completed_groups(check[2], groups, samples) if standalone else None
    if source_only:
        pack = read_log("package-source", version)
    full = cargo_tests(full, check)
    tests = results(full[2])
    examples_log = read_log("skill", version)[2] if standalone else check[2]
    examples = len(re.findall(r"^test _docs[/\\]DBreezeRust_skill\.md .* \.\.\. ok$", examples_log, re.M))
    known = len(re.findall("^KNOWN FAILURE ", check[2], re.M)) if check[2] else "—"
    audit = (ROOT / "_docs/okf/net8-audit-v2/index.md").read_text(encoding="utf-8")
    findings, fixed = audit_counts(audit)
    rows = []
    for label, (path, stamp, data) in zip(("Тесты Rust", "Сверка с .NET 8", "Пакеты"), (full, check, pack)):
        if path == pack[0] and source_only:
            label = "Исходный пакет"
            archive = OUT / "target/package" / f"dbreeze-{version}.crate"
            status, message = source_progress(version, data, archive)
        else:
            status, message = progress(data, path == pack[0])
        if label == "Сверка с .NET 8" and standalone and status == "seen":
            report = map_report(data, OUT / "api-map-1.149.tsv", total)
            if report:
                status, message = report
                if status == "done" and completed != (groups, samples):
                    status, message = "error", "Хеш отчёта совпал, но журнал не подтверждает все группы проверок"
        if label == "Тесты Rust" and status == "seen":
            if tests:
                message = f"Успешно в журнале · {tests}"
            else:
                message = "В журнале ещё нет результатов тестов"
        rows.append((label, path.name if stamp else "", stamp, status, message))
    checked, boundary, pending = card_summary(emit=lambda _: None)
    info = [("Сценарии 1.147", checked), ("Границы 1.147", boundary),
            ("Осталось для 1.147", pending), ("Всего позиций API", total)]
    headline = f"DBreezeRust {version} · Windows AMD64 · .NET 1.149"
    counts_text = (f"План сверки 1.149 · {groups} групп, {samples:,} наблюдений, "
                   f"{entries} позиций API со сценариями. ")
    if completed is not None:
        counts_text += (f"В журнале совпали {completed[0]} из {groups} групп "
                        f"({completed[1]:,} наблюдений). Длительность групп различается. ")
    meta = (counts_text + "Карточки аудита отражают историю 1.147. Для 1.149 учитываются только новые прогоны.",
            f"Успешные тесты Rust · {tests or '—'}    Пройденные примеры справочника · {examples or '—'}",
            f"Аудит .NET V2 · исправлено {fixed} из {findings}, открыто {findings - fixed}. "
            f"Отметки KNOWN FAILURE в журнале сверки · {known}. "
            "Замена таблицы проверяется отдельно от исторических меток API.",
            f"Карта 1.143 · {types} типа, {tc.get('verified', 0)} с отметкой verified. "
            f"Всего частичных позиций с учётом типов · {counts.get('partial', 0)}. "
            "Метки типов объединяют методы тех же типов. Полная эмуляция DeepCopy CLR исключена из приёмки.")
    return headline, info, meta, rows, partial


def render(state, refresh=0):
    headline, info, meta, rows, partial = state
    esc = html.escape
    cards = "".join(f"<div><strong>{n}</strong>{esc(name)}</div>" for name, n in info)
    def stage(row):
        label, name, stamp, status, msg = row
        link = f'<a href="{esc(name)}">{esc(label)}</a>' if name else esc(label)
        return f'<tr><th>{link}</th><td class="{status}">{esc(msg)}</td><td>{stamp or "—"}</td></tr>'
    stamp = datetime.datetime.now().strftime("%d.%m.%Y %H:%M:%S")
    reload = f'<meta http-equiv="refresh" content="{refresh}">' if refresh else ""
    return f"""<!doctype html><html lang="ru"><meta charset="utf-8">{reload}
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(headline)}</title><style>
body{{margin:5vh auto;padding:0 4vw;max-width:980px;color:#192f45;background:#f4f7fa;font:16px/1.5 system-ui}}
section{{display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:12px}}
section div,table{{background:white;border-radius:12px}}section div{{padding:13px 20px}}
strong{{font-size:1.75rem;display:block}}.error{{color:#a3361d}}
th,td{{padding:12px;text-align:left;border-bottom:1px solid #e1e9ee}}table{{width:100%;border-spacing:0}}
td:last-child{{white-space:nowrap;font-variant-numeric:tabular-nums}}.done,a{{color:#006959}}.wait,small{{color:#506478}}
article{{overflow:auto}}li{{margin:8px 0;overflow-wrap:anywhere}}h2{{font-size:1.2rem;margin-top:1.8em}}
</style><main><small>СНИМОК · {stamp} · локальное время</small><h1>{esc(headline)}</h1>
<p>{esc(meta[0])}</p><section>{cards}</section><h2>Последние записи</h2><p>{esc(meta[1])}</p>
<article><table><thead><tr><th>Журнал</th><th>Результат</th><th>Обновлён</th></tr></thead>
<tbody>{''.join(map(stage, rows))}</tbody></table></article>
<p>{esc(meta[2])}</p><small>Время записи не подтверждает, что процесс ещё работает.
Самотест подписи не означает, что сборка подписана.</small>
<h2>Совместимость и восстановление</h2>
<ul><li><a href="../_docs/okf/porting-results-1.147.md#замена-после-обращения-к-отсутствующему-ключу">Замена таблицы</a>.
Пропуск обновления или удаление отсутствующего ключа сами по себе не блокируют замену.
Незавершённые правки и задания WABI защищают оба имени.</li>
<li><a href="../_docs/okf/porting-results-1.147.md#последовательные-замены">Повторный перенос</a>.
После открытия прежнего донора на запись может появиться пустая таблица.
Проверьте содержимое до повтора. Успешная замена сохраняется даже после Rollback.</li>
<li><a href="../_docs/okf/porting-results-1.147.md#фиксация-без-изменений">Участники журнала</a>.
Таблица без правок входит в общее решение. Её файлы остаются нетронутыми.</li>
<li><a href="../_docs/okf/porting-results-1.147.md#отказ-до-изменения-данных">Проверка аргументов</a>.
Отклонённая операция сохраняет предыдущие изменения таблицы.</li>
<li><a href="../_docs/okf/porting-results-1.147.md#запрет-перезаписи-при-замене-таблицы">Запрет перезаписи</a>.
При замене сохраняется настройка писателя назначения до его освобождения.</li>
<li><a href="../_docs/okf/porting-results-1.147.md#аварийная-замена-таблицы">Аварийное восстановление</a>.
В каждой из двух серий проверены 20 остановок с внутренним донором и 24 с внешним.
Вторая серия начинается с открытым писателем без изменений.</li>
<li><a href="../_docs/okf/net8-audit-v2/V2-003-vector-search-insert.md">V2-003 · HNSW</a>.
В 1.147 проверены 384 графа с тремя разными адресами.
Ранее повреждённые индексы автоматически не восстанавливаются.</li></ul>
<h2>Очистка таблиц на 1.147</h2>
<p>Завершите правки и дождитесь обработки очереди
<a href="../_docs/okf/text-search.md#очистка-wabi-с-незавершёнными-правками">WABI</a> перед очисткой.
Очистка графа сбрасывает отложенные изменения
<a href="../_docs/okf/net8-audit-v2/V2-001-vector-clear.md">HNSW</a>.</p>
<h2>Исторические оценки API</h2><p>{esc(meta[3])}
<a href="../_docs/okf/porting-results-1.147.md#позиции-с-частичной-исторической-оценкой">Сценарии для 14 методов на 1.147</a></p>
<ul>{''.join('<li>'+esc(s)+'</li>' for s in partial)}</ul>
<a href="../_docs/okf/porting-checkpoint.md">Контрольная точка 1.147</a> ·
<a href="../_docs/okf/porting-results-1.147.md">Проверки 193 карточек</a> ·
<a href="../_docs/okf/compatibility.md">Матрица совместимости</a> ·
<a href="../_docs/okf/net8-audit-v2/index.md">Журнал .NET V2</a> ·
<a href="../_docs/okf/net8-observations.md">Архив наблюдений по 1.143</a></main></html>"""


def main():
    if not sys.stdout.isatty():
        sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--html", action="store_true", help="Write .artifacts/status.html")
    parser.add_argument("--source-only", action="store_true", help="Track package-source-VERSION.log from cargo package")
    parser.add_argument("--watch", nargs="?", const=15, type=int, help="Poll every N seconds until package checks or error")
    args = parser.parse_args()
    if args.watch is not None and args.watch < 2:
        parser.error("--watch must be at least 2 seconds")
    previous = None
    while True:
        state = snapshot(args.source_only)
        headline, info, meta, rows, partial = state
        stop = not args.watch or rows[-1][3] == "done" or any(row[3] == "error" for row in rows)
        if state != previous:
            if args.html:
                OUT.mkdir(exist_ok=True)
                temp = OUT / f"status-{os.getpid()}.tmp"
                temp.write_text(render(state, 0 if stop else args.watch), encoding="utf-8")
                temp.replace(OUT / "status.html")
            if previous is None:
                print(headline, " · ".join(f"{name} {n}" for name, n in info), meta[0], meta[3], *partial, sep="\n")
            print(*meta[1:3], *(" ".join((stamp, label, msg)) for label, _, stamp, _, msg in rows), sep="\n", flush=True)
            previous = state
        if stop:
            return
        time.sleep(args.watch)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
