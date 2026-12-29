---
type: report
title: DBreeze Python 0.118.1 на DBreezeRust 0.118.0
description: "Кандидат к выпуску, API коннектора, приёмка, перенос базы, измерения и ограничения проверки платформ."
sources:
  - id: spec
    resource: "../../PythonCnnector/tests/SPEC.md"
  - id: initial
    resource: "../../PythonCnnector/tests/vnext_original/SPEC.md"
  - id: requested_tests
    resource: "../../PythonCnnector/tests/vnext_original/test_connector.py.original"
  - id: acceptance
    resource: "../../PythonCnnector/tests/test_connector.py"
  - id: scenarios
    resource: "../../PythonCnnector/tools/probes/native_cases.py"
  - id: manifest
    resource: "../../PythonCnnector/Cargo.toml"
  - id: engine
    resource: "../../src/engine/indexer.rs"
  - id: measurements
    resource: "../benchmarks/python-0.118.1.md"
  - id: verification
    resource: "../../PythonCnnector/tools/README.md"
  - id: prior
    resource: "python-0.118.0.md"
---

# Расширение Python API в 0.118.1

29 декабря 2026 года. Версия подготовлена локально, без коммита, тега, подписи и публикации. База сравнения — [опубликованный пакет 0.118.0](python-0.118.0.md). Ветка main на момент проверки — `5cb35ec`. В ходе работы получены две редакции архива. Для приёмки использована последняя с SHA-256 `2dd1f0f43b3731eb19250d640d9ac64d3001d5ea268e1655feb2dd164a8b5230`. SHA-256 первой редакции — `3ae2276833b1e28fb4635ba324ef26489b00b5ec1e6ce44d70fb873ad1847a61`.

**Версии.** При самостоятельном обновлении коннектора может меняться третья часть номера в рамках серии движка. Коннектор 0.118.1 встраивает неизменённый Rust 0.118.0 через точную зависимость `=0.118.0`. Новая публикация в crates.io не требуется. Проверка дистрибутивов сопоставляет версию Python с именем файла, метаданными, SBOM и будущим тегом `python-v0.118.1`, а версию встроенного крейта — с манифестом и зависимостью. При совместном выпуске согласовать общий номер заново.

## Контракт

| Задание | Что изменилось | Условия |
| --- | --- | --- |
| IDX-1 | `db.wait_for_text_indexing() -> bool` и `db.pending_index_tasks() -> int` | Дождаться простоя WABI и BM25 с возвратом True либо получить ошибку. Число задач отличается от числа ID таблицы. Владелец исключил тайм-аут и отмену индексации. |
| IDX-2 | `db.resume_text_indexing() -> None` | После устранения причины сбоя запрашивает обработку оставшихся заданий. Для проверки результата отдельно вызвать wait. |
| QRY-1 | `CancellationToken()`, `cancel() -> None` и свойство `is_cancelled: bool` | Отмена только для поиска. Методы `text_bm25_search`, `text_vector_search`, `text_hybrid_rrf_search` принимают `(table, *, cancel_token=None, **query)`, их варианты `_batch` принимают `(table, queries, *, cancel_token=None)`. Флаг пересылается отдельно от JSON. |
| KV-1 | `tx.select_many(table, keys, *, value_type=bytes) -> list[Row]` | Один проход по конечному набору однотипных ключей, одно нативное задание на непустой пакет. Сохраняет порядок, дубликаты и видимость записей транзакции. |
| SCAN-1 | `tx.scan(table, *, key_type=bytes, value_type=bytes, backward=False, limit=1000, start=None, inclusive=True, stop=None, stop_inclusive=False, prefix=None)` | Префикс пересекается с физическими границами на уровне байтов до обхода и применения limit. Пустой префикс даёт пустой результат. |

**Конкурентность.** Владелец транзакции не меняется. Закрыть её нужно и после commit. Ожидание освобождает GIL и может длиться неопределённо долго при непрерывной записи. Сигнал отмены читает существующий механизм Query. Отмена всего пакета сохраняет транзакцию без частичного ответа. Ошибки новых методов содержат публичное имя операции. Для прежних ошибок поиска сохранены короткие имена. Отсутствие токена сохраняет старую семантику поиска.

**Ошибки.** `Busy` при закрытии во время ожидания, `IndexingFailed` с причиной после ошибки фонового прохода, `Cancelled` при подтверждённой отмене поиска. Сохраняются `Closed`, `ActiveTransaction`, `WrongThread`, `InvalidParameter` и `IO`. Обрыв канала исполнителя теперь соответствует `WorkerFailed`. Ошибка декодирования в пакете указывает позицию начиная с нуля.

## Приёмка

- Исходный набор из архива без изменения ожиданий — 3 из 15 методов на 0.118.0 и 11 из 15 на 0.118.1. Четыре метода содержат исключённый владельцем аргумент `timeout`. Первая редакция сохранена в `tests/vnext_original/` для воспроизведения. В обновлённом файле автор заменил проверку недопустимых тайм-аутов проверкой двух индексов. Дополнительно `test_safety.py` проверяет отсутствие аргументов timeout и cancel_token при индексации.
- Обновлённый `tests/test_connector.py` побайтно совпадает с файлом последнего ZIP. На 0.118.0 прошли 3 из 15 методов, на 0.118.1 — 15 из 15, включая 288 комбинаций границ. Ещё восемь проверок предыдущей версии и три проверки безопасности и случайных диапазонов дают 26 тестов установки. Rust прошёл 1 015 тестов с `--all-features`. Clippy для ядра и коннектора, форматирование Rust, проверка типов mypy и соответствия установленного интерфейса stubtest пройдены.
- В отдельной инструментированной копии выполнено восемь тестов, включая повторяющийся отказ на диске с проверкой после переоткрытия. N1 после изменения контракта проверяет три принудительных пробуждения. Поток продолжает ждать до освобождения барьера. N2–N4 охватывают освобождение GIL, отказ, двойное возобновление и смешанную очередь. N5–N7 проверяют реальную отмену в поиске, между каналами и внутри второго элемента пакета, общий флаг, независимый запрос и сохранность незавершённых изменений при commit и rollback. N8–N9 дополнительно проверены на обычном wheel. Умышленное аварийное завершение тестового исполнителя преобразуется в WorkerFailed. Пробы не входят в дистрибутивы.
- Одна дисковая база последовательно открыта 0.118.0 → 0.118.1 → 0.118.0. Сверены пропуск, null, строка, замена документа через фоновую очередь и проверка индекса. Другие языки и формат файлов в этом изменении не затронуты.
- Проверены 34 программы документации, включая импорт 1 001 строки, и повторная сборка wheel из sdist на Windows. [Подробные замеры](../benchmarks/python-0.118.1.md) и [команды воспроизведения](../../PythonCnnector/tools/README.md).

| Дистрибутив | Результат |
| --- | --- |
| Windows x64 | CPython 3.10.22, 3.11.17, 3.12.15, 3.13.15, 3.14.9, 3.15.1. По 26 тестов с одного wheel, 156 успешных проверок. |
| Linux x64 | WSL Ubuntu 24.04, CPython 3.12.3, 26 тестов. |
| Linux ARM64 | CPython 3.13.17 через QEMU в WSL, 26 тестов. Нативное железо ARM64 не использовалось. |
| macOS Intel | Кросс-сборка Zig. Проверены Mach-O x86_64, PyInit, метаданные и abi3. Без нативного запуска. Сборка предупредила об отсутствии xcrun и двух unused_mut в исходниках движка для macOS. Нужен прогон на macOS Intel перед публикацией. |
| Исходный архив | Чистый Windows venv, повторная сборка через pip, 26 тестов и 34 примера. |

Для четырёх wheel и sdist пройдены проверка состава и `twine check --strict`. Для wheel `abi3audit --strict` не выявил нарушений. Матрица относится к стандартному CPython с GIL. Для Apple Silicon отдельный пакет не добавлялся. Нативная публикация через GitHub Actions потребует отдельного поручения и проверки релизной ревизии.

## Файлы коннектора

- Реализация и типы — `src/lib.rs`, `src/engine.rs`, `src/search.rs`, `src/bounds.rs`, `python/dbreeze/__init__.py`, `python/dbreeze/__init__.pyi`.
- Упаковка — `Cargo.toml`, `Cargo.lock`, `pyproject.toml`, `tools/check_release.py`.
- Проверки — `tests/test_connector.py`, `tests/SPEC.md`, `tests/test_safety.py`, `tests/vnext_original/`, `tools/check_compatibility.py`, `tools/check_examples.py`, `tools/probes/`, `tools/benchmark.py`, `tools/compare_search.py`.
- Руководства — `README.md`, `PYPI.md`, `CHANGELOG.md`, `tools/README.md`, [справочник](../../PythonCnnector/_docs/DBreeze_Python_skill.md), [руководство Word](../../PythonCnnector/_docs/DBreeze%20Python.%20Human%20Documentation.docx).

## SHA-256 локальных кандидатов

| Имя | SHA-256 |
| --- | --- |
| dbreeze-0.118.1-cp310-abi3-macosx_10_12_x86_64.whl | `6f6111f81c2c38f25688396217df0acb2eeb2fb4d040b7dda9b005a8c8b8cc6c` |
| dbreeze-0.118.1-cp310-abi3-manylinux2014_aarch64.manylinux_2_17_aarch64.whl | `474eac55b4b37c06d1fe17113f46663fcc34c8c026764fc85a33d43545ff2b69` |
| dbreeze-0.118.1-cp310-abi3-manylinux2014_x86_64.manylinux_2_17_x86_64.whl | `27ce537b8ab0b8842c8c620e91fbf2ee83598260152ca5d1f705b057ae636d5a` |
| dbreeze-0.118.1-cp310-abi3-win_amd64.whl | `c8bca3151bf8b6a4dd3281e5f2dcfa3b99f501d34de769e681215cfc640000d4` |
| dbreeze-0.118.1.tar.gz | `db0e202fed89d40822c98df20d651d9d4e7a7eaee6906bd3ed2d730e636c4e52` |
