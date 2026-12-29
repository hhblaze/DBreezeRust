---
okf_version: "0.3"
title: DBreezeRust
description: База знаний проекта DBreezeRust.
---

# Организация проекта

- [DBreeze Python 0.118.1 на Rust 0.118.0](python-0.118.1.md) — управление индексатором, отмена поиска, пакетные чтения, диапазоны и [измерения](../benchmarks/python-0.118.1.md).

- [DBreeze Python 0.118.0](python-0.118.0.md) — PyPI, ABI, дистрибутивы и проверка примеров.

- [Создание индекса и Unicode1](text-bm25.md#unicode1-и-собственная-токенизация) — встроенный анализатор, режим готовых токенов и [замеры](../benchmarks/unicode1-tokenizer.md).

- [DBreezeRust 0.118.0 в crates.io](cargo-release-0.118.0.md) — контрольные суммы, подписи и [совместный выпуск с Python](python-0.118.0.md#выпуск-из-main).
- [DBreeze .NET, Rust и SQLite](https://github.com/hhblaze/DBreeze/blob/master/Documentation/benchmarks/DBreezeVsSQLite.md) — единый обновляемый отчёт о производительности.

- [RandomKeySorter within one transaction](rks-batches.md) — flush sizes, memory and key repetition on Windows x64, 29 December 2026.

- [Random bulk insertion, 0.117.0 and the working tree](random-insert-ab.md) — [alternating trials and load sensitivity](../benchmarks/windows-random-insert-ab-0.117.0-2026-12-29.md), 29 December 2026.

- [DBreeze Rust, release .NET 1.149 and SQLite 3.55.0 — repeat measurement](../benchmarks/windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat.md) — 28 December 2026, six trials per engine and [changes against both earlier measurements](../benchmarks/windows-dbreeze-rust-net149-sqlite-2026-12-28-repeat-comparison.csv).

- [BM25 transaction and maintenance memory](bm25-memory.md) — large batches, draft queries, Verify and Rebuild.

- [DBreeze Rust, DBreeze .NET and SQLite 3.55.0 on Windows x64](../benchmarks/windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28.md) — 28 December 2026 working trees, 13 disk workloads and six trials per engine. [Timings and checksums](../benchmarks/windows-dbreeze-rust-dotnet-sqlite-bm25-pages-2026-12-28-measurements.csv)

- [DBreezeRust BM25 mutation and reader retention audit](bm25-churn-audit.md) — archived measurements of the initial experiment.

- [BM25, BM25F и TextHybridRRFSearch](text-bm25.md) — [отдельная очередь](text-bm25.md#отдельная-очередь-bm25), обработка больших транзакций, проверка, миграция и коннектор Python.
- [BM25 and HNSW through CPython](bm25-wheel-checks.md) — Windows x64, 430–100,000 documents, filtered Recall@10.

- [Cargo-пакет и выпуск DBreezeRust 0.117.0](cargo-release-0.117.0.md) — Windows x64, Linux x64 и ARM64, подпись, crates.io и GitHub Releases.

- [Обмен и аварийное восстановление](interop.md) — запуск `interop.ps1` с пустым каталогом сборки.
- [Выбор последней релизной DLL](porting-strategy.md#выбор-релизной-dll) — правило приёмки Rust.
- [Контрольная точка DBreeze.Net8 1.149](porting-handoff-1.149.md) — точные DLL для приёмки и восстановления, контрольные суммы и порядок проверок.

- [TODO — память DBreeze .NET на Android и iOS](net8-mobile-memory-todo.md) — замеры на телефонах, профили памяти и освобождение кешей. Устройства IoT рассматриваются отдельно.

- [Замеры DBreeze .NET 1.149 и DBreezeRust 0.117.0](benchmarks-1.149.md) — Windows x64, 66 общих сценариев, шесть повторов и сверка результатов HNSW. [HTML](../benchmarks/windows-dbreeze-rust-1.149.html) · [Markdown](../benchmarks/windows-dbreeze-rust-1.149.md) · [CSV](../benchmarks/windows-dbreeze-rust-1.149.csv)

- [DBreeze Rust 0.117.0 vs. SQLite 3.55.0 on Windows x64](../benchmarks/windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0.md) · [Raw timings and checksums](../benchmarks/windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0-measurements.csv)

- [Повторная проверка Remove, Nested.Select и TextInsert](net8-three-1.149.md) — цена проверки ключей, немедленное чтение значений и эксперимент с поиском максимального ID в WABI.

- [Исторический эталон DBreeze.Net8 1.148](porting-handoff-1.148.md) — пакет, SHA-256 и результаты предыдущих проверок.

- [Обычный Select и явный снимок](point-select-1.148.md) — текущее чтение по адресу, выбор версии при поиске, перенос родителя и измерения ввода-вывода.

- [Чтение без удержания снимка и исправление блоков](row-reads-1.148.md) — LiveValue, отсутствие ключа, объекты и 108 сравнений с релизной .NET 1.148.

- [Исходное исследование обычной строки в .NET 1.148 и Rust](row-lifetime-1.148.md) — расход диска, чтение блоков после Commit и результаты изолированного эксперимента.

- [Одна строка при длительной перезаписи таблицы](snapshot-retention-1.148.md) — ограничение памяти, временные файлы, стоимость записи и проверка восстановления.

- [Конкурентный Select, видимость и память старых версий](read-visibility-1.148.md) — четыре читателя и писатель, смена адресов и версий, обмен с .NET 1.148, стоимость удержания снимков.

- [Прототип 1.149 для DBreeze.Net8](net8-scan-1.149.md) — разрозненное чтение, рабочий набор процесса, короткие транзакции и восстановление. Эталон Rust остаётся прежним.

- [Рекомендации по ускорению DBreeze.Net8 после сравнения с Rust](net8-performance-after-rust-1.148.md) и [проверка релиза 1.148](net8-performance-after-rust-1.148.md#проверка-релиза-1148) — обычный и вложенный обход при разном порядке вставки, измерения чтения и выделений.

- [Сравнение с 1.148 после оптимизации Rust](benchmarks-1.148-v3.md) — Windows x64, шесть повторов, 894 замера и 78 пар счётчиков памяти. [HTML v3](../benchmarks/windows-dbreeze-sqlite-1.148-v3.html) · [Markdown](../benchmarks/windows-dbreeze-sqlite-1.148-v3.md) · [CSV](../benchmarks/windows-dbreeze-sqlite-1.148-v3.csv)

- [Оптимизация DBreezeRust на Windows x64](optimization-1.148.md) — этапы OPT-01–08, сравнение с 1.148, расход памяти и проверка файлов.

- [Development principles for DBreeze and DBreezeRust](engine-principles.md) — data safety, compatibility, concurrency, performance under load, memory use, and file growth.

- [Размер файла и адреса узлов LianaTrie](benchmarks-1.148-branches.md) — сравнение DBreeze .NET 1.138 и 1.148 v2 на миллионе строк, включая 1 000 пакетов по 1 000 случайных ключей.

- [Последовательный Insert по этапам](benchmarks-1.148-v2.md#последовательный-insert-по-этапам) — время до Commit и при фиксации, объём записи за весь процесс для .NET 1.148 и Rust 0.117.0.

- [Повтор бенчмарка 1.148 после оптимизаций .NET](benchmarks-1.148-v2.md) — Windows x64, DBreezeRust и SQLite 3.55.0, сравнение двух сборок 1.148. [HTML v2](../benchmarks/windows-dbreeze-sqlite-1.148-v2.html) · [Markdown](../benchmarks/windows-dbreeze-sqlite-1.148-v2.md) · [CSV](../benchmarks/windows-dbreeze-sqlite-1.148-v2.csv)

- [DBreeze.Net8 1.148, DBreezeRust и SQLite 3.55.0](benchmarks-1.148.md) — 13 общих сценариев, варианты записи, API DBreeze и контроль параллельного чтения на Windows x64. [HTML](../benchmarks/windows-dbreeze-sqlite-1.148.html) · [Markdown](../benchmarks/windows-dbreeze-sqlite-1.148.md) · [CSV](../benchmarks/windows-dbreeze-sqlite-1.148.csv)

- [Ограничение памяти дискового Insert](disk-draft-1.147.md) — буфер 1 МиБ, общий бюджет узлов, аварийное восстановление и сравнение затрат.

- [RandomKeySorter и память до Commit](rks-memory-1.147.md) — замеры Flush на 100 тыс., 1 млн и 10 млн новых ключей, скорость и цена запрета перезаписи.

- [Случайная вставка, очередь писателей и сохранность после Commit](insert-check-1.147.md) — 966 тестов Rust, повторные замеры, обмен базами после 12 остановок и защита счётчика.

- [Скорость API на Windows AMD64](benchmarks-1.147.md#сравнение-api-1138-1147-и-rust) — 1.138, 1.147 и Rust 0.117.0, 21 нагрузка на диске и в памяти. [HTML](../benchmarks/windows-api-1.147.html) · [Markdown](../benchmarks/windows-api-1.147.md) · [CSV](../benchmarks/windows-api-1.147.csv)

- [Сборки Linux AMD64 и ARM64](workspace.md#сборки-linux-от-24-декабря-2026-года) — glibc и musl, проверка запуска и обмена с 1.147.
- [Размер библиотеки и приложений](workspace.md#размер-библиотеки-и-приложения-linux-amd64) — состав rlib и три сравнения Linux AMD64.
- [Исторический эталон 1.147](porting-handoff-1.147.md) — контрольные суммы, порядок проверки и работа с существующими индексами.
- [Повторная проверка 193 карточек на 1.147](porting-results-1.147.md) — состояние сверки и проверка владельцев адресов HNSW.
- [Сверка API на 1.147](porting-results-1.147.md#полная-сверка-каталога-api) — 969 групп, 17 483 522 наблюдения и [проверки 14 методов](porting-results-1.147.md#позиции-с-частичной-исторической-оценкой).
- [Публичные методы Rust](porting-results-1.147.md#собственные-методы-rust) — сравнение с двумя снимками 0.117.0, включая все варианты MultiKey.
- [Файлы минимальной версии 1.144](porting-results-1.147.md#файлы-минимальной-версии-1144) — обмен через 1.147 и Rust, чтение прежней сборкой и четыре аварийных выхода.
- [Измерения с 1.147](benchmarks-1.147.md) — условия сравнения на Windows AMD64 и порядок запуска стендов.
- [Откат до переноса внутреннего донора](porting-results-1.147.md#аварийная-замена-таблицы) — исправление Rust, 88 аварийных остановок и проверка повторного использования имени.
- [Запрет перезаписи при замене таблицы](porting-results-1.147.md#запрет-перезаписи-при-замене-таблицы) — срок действия настройки писателя, прямое чтение и защита изменённых блоков.
- [Фиксация без изменений](porting-results-1.147.md#фиксация-без-изменений) — отсутствие лишних записей и проверка состава общего журнала.
- [Отказы при проверке аргументов](porting-results-1.147.md#отказ-до-изменения-данных) — сохранность файлов при ошибках ключей, частичной записи и адресов блоков.
- [Последовательные замены](porting-results-1.147.md#последовательные-замены) — повторное использование имени донора и сверка файлов до первого открытия.
- [Разрешение замены в 1.147](porting-results-1.147.md#замена-после-обращения-к-отсутствующему-ключу) — правила допуска и защита незавершённых правок.
- [История перехода на 1.146](porting-handoff-1.146.md) — контрольные суммы снимка и условия приёмки.
- [Повторная проверка 193 карточек на 1.146](porting-results-1.146.md) — состояние сценариев, границы применимости, защита очереди WABI и очистка HNSW.
- [Сверка API на 1.146](porting-results-1.146.md#полная-сверка-каталога-api) — 969 групп, [разбор 14 методов с частичной оценкой](porting-results-1.146.md#позиции-с-частичной-исторической-оценкой) и [повтор замены после отказа](porting-results-1.146.md#повтор-после-отказа-источника).
- [Замена таблицы с графом HNSW](porting-results-1.146.md#замена-таблицы-с-графом-hnsw) — смена точности, время жизни загрузчиков и 192 замены на файлах A–D.
- [Согласованный состав DBreezeRust](porting-strategy.md#охват-rust) — совместимость хранения с DBreeze начиная с 1.144, все варианты MultiKey и границы вспомогательных функций.
- [Выбор эталона](porting-strategy.md) — DBreeze.Net8 1.147.2026.1224, net8.0. Предыдущие сборки и результаты сохранены для истории.
- [История перехода на 1.145](porting-handoff-1.145.md) — эталон из NuGet, проверка SHA-256, четыре исправления и команды для продолжения.
- [Архив проверки 193 карточек на 1.145](porting-results-1.145.md) — 187 карточек со сценариями и шесть границ применимости. [Проверка полноты](../../tools/audit_144.py) сверяет номера с исходной матрицей.
- [Очистка при незавершённых правках WABI](text-search.md#очистка-wabi-с-незавершёнными-правками) — в 1.146 отказ до изменения таблицы, повтор после фиксации и восемь проверок с остановкой.
- [Структура публичного API 1.145](porting-results-1.144.md#проверка-публичного-api-1145) — сигнатуры, варианты Rust, [969 групп наблюдений](../../tools/api_evidence.py) и границы доказательств старого каталога.
- [Движок, архивы и преобразование данных на 1.145](porting-results-1.144.md#движок-архивы-и-преобразование-данных-на-1145) — отказы при создании, обмен базами, восстановление, числовые ключи и [граница DeepCopy](deep-copy.md#граница-приёмки-1145).
- [Строки, объекты и вложенные таблицы на 1.145](porting-results-1.144.md#строки-объекты-и-вложенные-таблицы-на-1145) — CRUD, адреса, обходы, индексы и [целостность вложенных таблиц после отказов](nested.md#слоты-и-отказы-на-1145).
- [Форматы данных на 1.145](porting-results-1.144.md#обмен-сохранёнными-форматами-на-1145) — [Biser Binary](biser.md#двоичные-поля-на-1145), [Biser JSON](biser-json.md#чтение-и-запись-на-1145), [GZip и Brotli](compression.md#проверка-на-1145), XML и MJSON.
- [Хранение и команды RemoteInstance](porting-results-1.144.md#хранение-и-команды-remoteinstance-на-1145) — участники транзакций, [пакеты восстановления](remote.md#пакеты-восстановления-на-1145) и [повторные обрывы](remote-failures.md#второй-обрыв-во-время-восстановления).
- [Защита имён на 1.145](scheme.md#защита-имён-на-1145) — некорректный UTF-16, маски и сохранность таблиц. [Проверены](porting-results-1.144.md#имена-и-структуры-данных-на-1145) ресурсы, DataAsTree и три варианта MultiKey.
- [Замена таблиц и прямые чтения](porting-results-1.144.md#замена-таблиц-и-прямые-чтения-на-1145) — проверка содержимого и [сохранённых адресов донора](transactions.md#адреса-донора-после-замены-таблицы) до и после переноса.
- [V2-002. Прежнее имя таблицы в очереди WABI](net8-audit-v2/V2-002-wabi-table-reuse.md) — перезапись пользовательских строк при повторном использовании имени и восстановлении в 1.145.
- [Проверка 48 записей API поиска](porting-results-1.144.md#публичные-операции-wabi-на-1145) и [очередь WABI](text-search.md#проверка-очереди-и-повторных-изменений-на-1145) — результаты 1.145, восстановление заданий и проверка точного поиска.
- [HNSW и TurboQuant с 1.145](vector.md#проверка-hnsw-с-1145) — счётчики, замена координат, условия отката, поиск и [файловая сверка A–D](vector.md#сверка-на-windows-amd64).
- [Проверка векторного API](vector.md#проверка-векторного-api-на-1145) — 26 078 наблюдений, [удаление и повторная запись](vector.md#удаление-и-повторная-запись-на-1145), [качество поиска](vector-quality.md#поиск-среди-10-000-векторов-на-1145).
- [Журнал 1.145](journal.md#проверки-журнала-на-1145) — 315 результатов, [восстановление файлов](journal.md#файлы-после-восстановления-на-1145), повторное прерывание и [жёсткие ссылки](journal.md#жёсткие-ссылки-windows).
- [Видимость узлов до сброса HNSW](vector.md#видимость-строк-графа-до-сброса) — 456 состояний и [V2-001](net8-audit-v2/V2-001-vector-clear.md) о возврате записей после очистки таблицы в 1.145.
- [Выбор соседей HNSW](vector.md#выбор-соседей-и-защищённые-рёбра) и [кеш матриц TurboQuant](benchmarks.md#кеш-матриц-turboquant) — проверка связей при дополнении графа, стоимость коротких транзакций и пределы памяти.
- [Рост MEMORY](benchmarks.md#рост-memory-при-последовательной-вставке) и [точечное чтение с 1.145](benchmarks.md#точечное-чтение-и-размещение-memory) — одинаковые порции с открытым читателем, кеши страниц и узлов, вложенные таблицы и выбор MEMORY по маске.
- [Временные буферы](benchmarks.md#временные-буферы-и-слияние), [частичные записи](benchmarks.md#правка-одного-байта-на-диске) и [501 правка](benchmarks.md#повторные-и-разрозненные-правки) — результаты последних трёх карточек исходного аудита и ограничения измерений.
- [История и результаты проверок 1.144](porting-results-1.144.md) — автономная работа на Windows AMD64, проверенные сценарии и открытые риски.
- [Обмен Biser с 1.144](porting-results-1.144.md#обмен-biser) — [курсор и PROTO](biser.md#курсор-1144), [JSON](biser-json.md), даты, целые числа и повторное чтение.
- [Потеря связи с RemoteInstance](porting-results-1.144.md#потеря-связи-с-remoteinstance) — два владельца, проверка длин и [решение при неподтверждённой фиксации](remote-failures.md).
- [Три варианта MultiKey в 1.144](multikey.md) — копирование, порядок вставок, загрузка без потери прежних строк и сериализация снимка.
- [Ручная фиксация LTrie в 1.144](porting-results-1.144.md#ручная-фиксация-ltrie) — подготовка всей группы до решения, повтор завершения, обмен файлами и восстановление A–F.
- [Смена писателя и занятые таблицы](porting-results-1.144.md#смена-писателя-и-занятые-таблицы) — освобождение группы, блокировка сеанса до Drop и условия ожидания при переименовании.
- [Обход ресурсов 1.144](porting-results-1.144.md#обход-ресурсов) — возобновление после удаления ключа и единая обработка ошибок преобразования.
- [Опубликованные блокировки и счётчики](porting-results-1.144.md#опубликованные-блокировки-и-счётчики) — повтор закрытия и проверка вывода на 1.144.
- [Обычное открытие и проверка донора](porting-results-1.144.md#обычное-открытие-и-проверка-донора) — пустой или пропавший файл, активный откат, [видимость восстановленной строки в 1.144](net8-audit-v1/V1-004-restored-read.md).
- [Прямой слой хранения в 1.144](porting-results-1.144.md#прямой-слой-хранения) — имя в Backup, повторное использование массива, чтение хвоста и выход из подготовки.
- [Пустые ключи и отказ при записи](porting-results-1.144.md#пустые-ключи-и-ошибки-записи) и [исключения](porting-results-1.144.md#сообщения-и-причины-ошибок) — проверка сохранности строк, черновиков и причины ошибки.
- [Числовые ключи, размеры массивов и счётчики](porting-results-1.144.md#числовые-ключи-и-размеры-массивов) — чтение предельных double, адресация исторических decimal и границы прикладных примеров.
- [Замена родителя с открытыми слотами](porting-results-1.144.md#замена-родителя-с-открытыми-слотами) — состояние читателей при переносе и откате.
- [Удаление и восстановление родителя](porting-results-1.144.md#удаление-и-восстановление-родителя) — срок жизни дочерних ссылок, поздние читатели, откат расширения и проверка файлов A–D.
- [Версия и память кеша слота](porting-results-1.144.md#версия-и-память-кеша-слота) — смена читателей и 80 фиксаций на каждом из четырёх вариантов размещения.
- [Генератор для HNSW](porting-results-1.144.md#генератор-для-hnsw-и-прикладные-утилиты) — FastRandom остаётся в библиотеке, проверяются NextDouble и выбор уровня в 1.145.
- [Преобразователи и перечисления](porting-results-1.144.md#преобразователи-и-перечисления) — выбор кодека до открытия базы, ошибки обработчиков и обмен nullable-полями.
- [V2-003. Два ID совпадают по адресу узла HNSW](net8-audit-v2/V2-003-vector-search-insert.md) — обнаружено на 1.146, исправлено в 1.147. [Памятка для аудита](../human/net8_audit_v2_003_prompt.md) описывает исходную задачу.
- [Журнал противоречий DBreeze.Net8 V2](net8-audit-v2/index.md) — новые противоречия смыслу публичного API или внутреннему правилу движка.
- [Задание для аудита V2 и подготовки 1.146](../human/net8_audit_v2_prompt.md) — обсуждение V2-001 и V2-002 в чате проекта .NET.
- [Журнал DBreeze.Net8 1.144](net8-audit-v1/index.md) — V1-001–004 закрыты в 1.145.
- [Полная замена родителя](net8-audit-v1/V1-002-parent-replacement.md) и [два удаления перед откатом](net8-audit-v1/V1-003-repeated-removal.md) — 96 общих результатов Rust и 1.145 без отдельных ожиданий.
- [Обновление и владение индексами](porting-results-1.144.md#обновление-и-владение-индексами) — последние данные объекта в очереди, смена владельца и сохранённые адреса.
- [Адреса блоков и частичная запись](porting-results-1.144.md#адреса-блоков-и-частичная-запись) — проверка длины и смещения, пустые значения и время действия запрета перезаписи в 1.144.
- [Смена LinkToValue](direct-trie.md#замена-ссылки-в-ltrierow) — проверка сброса значения после замены адреса и [проверки вложенных таблиц](porting-results-1.144.md#проверка-входных-данных-вложенных-таблиц).
- [Вложенные корни](direct-trie.md#вложенные-корни-и-запись-узлов) — [обмен файлами при восьми ширинах мастера](porting-results-1.144.md#ширина-вложенных-указателей) и сохранение правок при отказе открыть смешанный корень.
- [Проверка слота и ключа](nested.md#проверка-слота-и-ключа-в-1144) и [замеры памяти при прямом чтении](benchmarks.md#выделения-при-проверке-прямых-ссылок).
- [Регистрация закрытой базы](engine.md#регистрация-закрытой-базы), [пути архива](backup.md#регистрация-и-пути-архива) и [проверка переноса](porting-results-1.144.md#проверка-закрытой-базы), включая [V1-001](net8-audit-v1/V1-001-closed-schema.md) при повреждении схемы.
- [Привязка хранилища](porting-results-1.144.md#привязка-хранилища) — повторное открытие RemoteInstance, основной носитель, пути клиента и номер таблицы.
- [Открытие зарегистрированной базы](engine.md#открытие-зарегистрированной-базы) — обязательная регистрация, полнота файлов, проверка жёстких ссылок и восстановление очереди WABI.
- [Проверка файлов Windows](engine.md#проверка-файлов-windows) — обмен четырьмя версиями эталонов OpenPinned, проверка перед восстановлением и повторным открытием таблицы.
- [Прямое чтение в 1.144](transactions.md#прямое-чтение-в-1144) — проверка ссылки, частичное значение, момент чтения после чужой фиксации и отдельное воспроизведение 1.143.
- [Видимость вложенных таблиц после Commit](porting-results-1.144.md#прямые-и-повторные-чтения) — повторный поиск, обход слота, расширение родительской записи и чтение по исходному адресу.
- [Владелец очереди в 1.144](objects.md#владелец-очереди-в-1144) и [режимы и маски сеанса](transactions.md#получение-транзакции-и-перегрузки-synchronizetables).
- [Замена таблицы и повторное использование имени](scheme.md#замена-из-другого-файла) — проверка подтверждённого корня, защита перенесённого источника и независимые записи.
- [Замена таблицы и инкрементальная копия](backup.md#замена-физической-таблицы) — порядок публикации, незавершённый архив и [аварийные сценарии](porting-results-1.144.md#замена-таблицы).
- [Регистрация размещения и проверка отката](porting-results-1.144.md#регистрация-и-проверка-отката) и [общая фиксация очереди WABI](porting-results-1.144.md#очередь-и-поиск-wabi).
- [Повторные правки WABI](porting-results-1.144.md#повторные-правки-wabi) и [проверка ссылок и заголовков](porting-results-1.144.md#ссылки-и-заголовки-wabi) в Rust и 1.144.
- [Передача после подготовки DBreeze 1.144](porting-handoff-1.144.md) — исторические эталоны, состав сборок и первые различия.
- [Сверка всех 193 карточек net8-audit с Rust](net8-audit-rust-matrix.md) — расхождения по исходникам, соответствующие тесты и порядок проверки.
- [Разбор 193 карточек после согласования состава Rust](net8-audit-rust-scope.md) — исходные наблюдения и приоритет проверок.
- [Контрольная точка Rust 0.117.0](porting-checkpoint.md) — исходная DLL, состояние API и возобновление работы.
- [Стратегия совместимости](porting-strategy.md) — Решения владельца о файлах клиентов, приоритетах .NET и границах Rust API.
- [Организация работы в режиме Goal](workspace.md#организация-работы-в-режиме-goal) и [правила проекта](../../AGENTS.md#организация-работы-в-режиме-goal).
- [Исходное задание аудита](../human/net8_audit_prompt.md) и [работа с DBreeze](workspace.md#работа-с-dbreeze) — обсуждение архитектуры и реализация согласованных исправлений .NET.
- [Результаты № 4.58](workspace.md#результат--458-для-следующего-сеанса) и [отложенные проверки](../../../DBreeze/Documentation/LLM/okf/net8-audit/follow-ups.md) — сравнение DLL и замечания для повторного исследования.
- [Результаты № 4.59 и № 4.56](workspace.md#проверки-записи-и-переименования) и [измерения скорости и памяти](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md). Отдельно зарегистрирована [старая ссылка № 4.58.1](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N130-stale-handle.md).
- [Замена таблиц № 4.11 и № 4.12](workspace.md#замена-дисковой-таблицы-net8) и [сравнение четырёх сборок](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [Участники журнала и стоимость резервирования](workspace.md#журнал-после-переноса-и-резервирование-net8) — [откуда исчез файл](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N002-recovery.md#куда-делся-файл-донора), [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [Чтение после очистки и после Commit в .NET 8](workspace.md#чтение-после-очистки-и-после-commit-в-net-8) — [№ 4.36, N031 и N159](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N031-read-scope.md) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [Вложенная таблица после отката расширения](workspace.md#вложенная-таблица-после-отката-расширения) — [№ 4.58.2 и N123](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N123-live-nested.md), [стоимость переноса и обычных операций](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [№ 7.5. Порог записи DISK](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N135-disk-ranges.md) — Проверки N135 и [позднего открытия слота № 4.58.2](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N123-live-nested.md).
- [№ 4.50. Версия дерева и память вложенных таблиц .NET 8](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N124-nested-cache.md) — Проверка N124 и [замеры четырёх сборок](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [№ 7.5. Случайные обновления MEMORY](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N158-memory-ranges.md) — Проверки N158 на двух версиях SDK и [материалы стенда](workspace.md#поиск-участков-отката-memory-в-net-8).
- [Прямые ссылки .NET 8, № 4.35 и № 4.42](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N018-direct-reads.md) — Адреса, неполные значения, момент загрузки и [результаты стенда](workspace.md#прямые-ссылки-net-8).
- [Владелец транзакции .NET 8](workspace.md#владелец-транзакции-net-8) — № 4.2, № 4.3, № 4.37 и № 4.39, передача группы таблиц, результаты на диске, замеры и проверка совместимости.
- [Срок действия вложенной таблицы .NET 8](workspace.md#срок-действия-вложенной-таблицы-net8) — [исправление № 4.58.1](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N130-stale-handle.md), [память и скорость четырёх сборок](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [Закрытие последней прямой ссылки .NET 8](workspace.md#закрытие-последней-прямой-ссылки-net8) — [исправление № 4.49](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N119-nested-lifetime.md), [проверка адресов, скорости и памяти](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [Полный прямой обход .NET 8](workspace.md#полный-прямой-обход-net8) — [сравнение с 1.138 и 1.143](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md) после оптимизации чтения словарей и упорядоченных узлов.
- [Удалённая фиксация и первое восстановление](net8-remote-recovery.md) — уточнение владельца по № 4.21, 4.22 и 4.24, результаты двух последовательных открытий файлов 1.138.
- [Число цифр малого коэффициента decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-510-коэффициенты-decimal-до-32-бит) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--510-коэффициенты-decimal-до-32-бит).

- [Указатель отката ресурсов и WABI](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42928-неполный-указатель-ресурсов-или-очереди-до-обработки-журнала) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42928-неполный-указатель-ресурсов-или-очереди-до-обработки-журнала).

- [Общий файл после регистрации на Windows](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42927-общий-файл-после-регистрации-базы-на-windows) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42927-общий-файл-после-регистрации-базы-на-windows).

- [Неполные данные отката при целом указателе](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N002-recovery.md#-4162-неполные-данные-отката-при-openregistered) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--4162-неполные-данные-отката-при-openregistered).

- [Неполный указатель отката и решение журнала](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N002-recovery.md#-4161-неполный-указатель-отката-при-openregistered) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--4161-неполный-указатель-отката-при-openregistered).

- [Открытие ресурсов и очереди зарегистрированной базы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42926-неполные-файлы-ресурсов-и-очереди-при-openregistered) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42926-неполные-файлы-ресурсов-и-очереди-при-openregistered).

- [Перенос дочерних таблиц при замене ключа](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N099-change-key.md#-4561-замена-родителя-с-открытой-вложенной-таблицей) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--4561-замена-родителя-с-открытой-вложенной-таблицей).

- [Регистрация старой базы при общем файле](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42925-общий-файл-при-регистрации-старой-базы-на-windows) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42925-общий-файл-при-регистрации-старой-базы-на-windows).

- [Слияние результатов для одного decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-объединение-результатов-точного-поиска-decimal) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--5102-объединение-результатов-точного-поиска-decimal).

- [Числовой поиск ненулевого decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-поиск-одного-ненулевого-decimal) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--5102-поиск-одного-ненулевого-decimal).

- [Проверка файлов копии с дополнительным именем](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42924-файл-копии-с-дополнительным-именем-на-windows) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42924-файл-копии-с-дополнительным-именем-на-windows).

- [Независимость файлов после восстановления](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N026-missing-donor.md#-492-независимость-файлов-после-восстановления) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--492-независимость-файлов-после-восстановления).

- [Путь своей таблицы при восстановлении](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N026-missing-donor.md#-491-путь-собственной-таблицы-при-восстановлении) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--491-путь-собственной-таблицы-при-восстановлении).

- [Проверка переноса закрытой базы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42923-проверка-переноса-без-доступа-к-исходной-папке) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42923-проверка-переноса-без-доступа-к-исходной-папке).

- [Точечный поиск float и double](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-точечный-поиск-float-и-double) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--5102-точечный-поиск-float-и-double).

- [Ресурсы и очередь при регистрации закрытой базы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42922-ресурсы-и-очередь-при-регистрации-закрытой-базы) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42922-ресурсы-и-очередь-при-регистрации-закрытой-базы).

- [Очередь и условная вставка числа](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5106-очередь-перед-условной-вставкой-числа) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--5106-очередь-перед-условной-вставкой-числа).

- [Режим таблицы при переносе DBreeze](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42921-режим-таблицы-при-смене-регистрации) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42921-режим-таблицы-при-смене-регистрации).

- [Множители decimal в .NET 8](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-510-множители-при-записи-и-чтении-decimal) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--510-множители-при-записи-и-чтении-decimal).

- [Проверка служебных таблиц Windows](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42920-ресурсы-и-очередь-при-запуске-openpinned) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42920-ресурсы-и-очередь-при-запуске-openpinned).

- [Исходный числовой ключ строки](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5105-исходный-ключ-выбранной-строки) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--5105-исходный-ключ-выбранной-строки).

- [Проверка независимости файлов на Windows](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42919-независимые-файлы-копии) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42919-независимые-файлы-копии).

- [Побайтовая сверка с закрытым оригиналом](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42919-сверка-копии-с-закрытым-оригиналом) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42919-сверка-копии-с-закрытым-оригиналом).

- [Проверка копии перед регистрацией](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42918-регистрация-неполного-переноса) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#23-декабря-2026-года--42918-регистрация-неполного-переноса).

- [Чтение ключа при повторной вставке decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5104-одно-чтение-ключа-decimal) · [Замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--5104-одно-чтение-ключа-decimal)

- [Проверка журнала при восстановлении](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42917-журнал-другой-копии-при-восстановлении) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42917-журнал-другой-копии-при-восстановлении).

- [Очистка журнала зарегистрированной базы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42916-очистка-журнала-зарегистрированной-базы) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42916-очистка-журнала-зарегистрированной-базы).

- [Вставка численно равных decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5104-вставка-численно-равных-decimal) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--5104-вставка-численно-равных-decimal).

- [Очистка журналов при запуске](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42915-очистка-большого-файла-отката-при-проверке-размещения) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42915-очистка-большого-файла-отката-при-проверке-размещения).

- [Создание таблиц после OpenPinned](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42914-новые-таблицы-в-открытом-сеансе-openpinned) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42914-новые-таблицы-в-открытом-сеансе-openpinned).

- [Таблицы после OpenPinned](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42913-замена-файлов-после-openpinned) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42913-замена-файлов-после-openpinned).

- [Слияние ветвей decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-последняя-ветвь-диапазона-decimal) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--5102-последняя-ветвь-диапазона-decimal).

- [Все варианты нуля decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-точный-поиск-нуля-в-диапазоне-decimal) и [замеры пяти сборок](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--5102-точный-поиск-нуля-в-диапазоне-decimal).

- [Чтение decimal у нуля](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-диапазон-decimal-с-границей-у-нуля) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--5102-диапазон-decimal-с-границей-у-нуля).

- [Числовые диапазоны в старых таблицах](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5102-числовые-диапазоны-в-существующих-таблицах). № 5.10.2. Обход по значению и чтение коротких строк.

- [Сохранность назначения при RenameTable](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N026-missing-donor.md#-4101-переименование-после-переноса-донора). № 4.10.1. Проверка источника после переноса.

- [Восстановление решения удалённого журнала](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-journal-files.md#-42912-локальная-таблица-при-восстановлении-удалённого-журнала). [Замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42912-локальная-таблица-при-восстановлении-удалённого-журнала) и границы 1.138.

- [Локальная таблица клиента](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-placement.md#-42911-рабочая-папка-клиента-для-локальных-таблиц). [Перезапуск после остановки](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-journal-files.md#-42912-локальная-таблица-при-восстановлении-удалённого-журнала) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42911-рабочая-папка-клиента-для-локальных-таблиц).

- [Создание зарегистрированной базы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-429-создание-зарегистрированной-базы) и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--429-создание-зарегистрированной-базы).

- [Чужие файлы отката](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-42910-проверка-файлов-отката-на-windows). Проверка при запуске на Windows и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--42910-проверка-файлов-отката-на-windows).

- [Освободившийся путь донора](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N026-missing-donor.md#-4102-повторное-использование-номера-донора-другой-базой) и [инкрементальная копия после переноса](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N026-missing-donor.md#-4103-инкрементальная-копия-после-переноса-таблицы). № 4.10.2 и № 4.10.3. [Замеры переноса](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#22-декабря-2026-года--4103-инкрементальная-копия-после-переноса-таблицы).

- [Вставка float и double без округления](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5103-вставка-без-округления-и-замены-ключа). № 5.10.3. Сохранение занятого ключа и совместимость числовых преобразований.

- [Идентификаторы Windows при запуске](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-4299-проверка-файлов-windows-перед-восстановлением). № 4.29.9. Проверка полного комплекта по прежнему пути.

- [Файлы существующей таблицы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-4298-файлы-существующей-таблицы-при-openregistered). № 4.29.8. Недоступный том и перенос из другой таблицы.

- [Обязательная регистрация при запуске](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-4297-обязательная-регистрация-при-запуске). № 4.29.7. Пустая папка и старая копия схемы.

- [Локальная регистрация и RemoteInstance](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-4296-локальная-регистрация-и-remoteinstance). № 4.29.6. Проверка при инициализации клиента.

- [Проверка полных ключей отдельного индекса](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-5101-длина-ключа-при-проверке-числового-индекса). № 5.10.1. Чтение byte[] перед декодированием.

- [Номер таблицы в схеме](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-placement.md#-433-номер-таблицы-из-схемы). № 4.33. Дополнительный исходник приложения для .NET 8.

- [Архив и регистрация размещения](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md#-4295-регистрация-путей-при-инкрементальном-архивировании). № 4.29.5. Восстановление после изменения правил на закрытой базе.

- [Чтение из памяти по маске](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N124-memory-rule.md). № 7.1.4. Кеш подтверждённых узлов и затраты на таблицу.

- [Регистрация путей DISK в DBreeze.Net8](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-registration.md). № 4.29. Добровольная сверка до восстановления.

- [Проверка расположения файлов журнала](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-journal-files.md). № 4.29.4. Восстановление двух независимых баз.

- [Временные массивы в DBreeze.Net8](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N098-temporary-buffers.md). № 7.1, 7.6 и 7.10. Поля, ключи, строки, GZip, слияние и счётчики. Матрица исходников и проверка целевых проектов.

- [Причина ошибки в DBreezeException](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N096-exception-factory.md). № 7.4. Регистрация записи, перегрузки фабрики и слияние таблиц.

- [Глубокое копирование в .NET 8](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N140-deep-copy.md). № 5.25. Ссылки, границы и поиск в хеш-коллекциях.

- [MurMurHash, BloomFilter и FastRandom](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N161-utilities.md). № 7.2 и 7.7. Отдельная проверка изменённых последовательностей и битов фильтра.

- [Проверка дисковой совместимости](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N176-disk-probe.md). № 7.9. Освобождение транзакции, два формата маркера и отдельная историческая проверка.

- [Диапазон JSAdd для ulong](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N134-js-ulong.md). № 5.16. Проверка до приведения и совместимость со старыми сообщениями.

- [Выбор соседей и защищённые связи HNSW](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N174-hnsw-neighbors.md). № 6.25. Первые и последующие корзины, проверка достижимости и точности.

- [Координаты и расстояния HNSW](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N035-finite-vectors.md). № 6.17. Большие векторы, входные ошибки и старые таблицы.

- [Матрицы TurboQuant и входные координаты](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N160-turbo-cache.md). № 6.23 и 6.24. Совместимость сжатых записей, время и память.

- [Частичная запись и вложенные коллекции](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N077-partial-range.md). № 7.3. Размер записи в .rol, ответ WasUpdated и замена коллекций.

- [Поиск строки и вычитание единицы](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N105-byte-order.md). № 5.11 и № 7.8. Влияние на диапазоны фиксированной ширины.

- [Пределы массивов и числовые поля](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N106-numeric-limits.md). № 5.12–5.14. Граница double[], объединение фрагментов и классы исключений.

- [Перечисления с Nullable](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N097-nullable-enum.md). № 5.9. В рабочей DBreeze.Net8 есть встроенный формат E?. Эталон 1.143 сохранён.

- [Загрузка и префиксы MultiKey](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N132-multikey-load.md). № 5.24. Частичная загрузка осталась в историческом режиме воспроизведения 1.143.

- [Копия MultiKey и вставка с null](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N021-multikey-copy.md). № 5.18. Исторический эталон 1.143 и 79 изменившихся результатов в рабочей DBreeze.Net8.

- [Папка пользовательской таблицы после восстановления по журналу](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-placement.md#-4293-размещение-после-восстановления). № 4.29.3 в DBreeze.Net8, включая последующее переименование.

- [Память точечного поиска и проверка вложенных таблиц](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N124-nested-cache.md#-713-память-и-время-поиска-по-ключу). Проверка размещения узлов с двумя вариантами внутреннего кеша .NET.

- [Точные числовые индексы и проверка переноса](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#-510-точные-индексы-и-проверка-переноса). Три типа ключей, совместимость и стоимость построения.

- [Отдельный индекс decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md#отдельная-таблица-для-полного-диапазона-decimal) — опыт № 5.10 на четырёх DLL, без изменения штатного преобразователя.

- [Имена таблиц и UTF-8](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-placement.md#-4292-имена-таблиц-и-utf-8) — № 4.29.2, проверка имён и совместимость со старыми файлами.

- [Срок жизни удалённого открытия](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N168-remote-ownership.md#-423-освобождение-удалённых-таблиц-при-отключении) — № 4.23, новые подключения сервера .NET 8 и ограничения v1.

- [Папки архива и восстановления](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-placement.md#-4291-папки-архива-и-восстановления) — № 4.29.1, проверка 16 пар сборок и повторного запуска восстановления.

- [Пустой элемент и замена HashSet](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N082-empty-key.md) — № 5.22, проверка после № 4.45 и обмен файлами.

- [Вставка, чтение и индекс имён DataAsTree](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N062-data-tree.md) — № 5.19, 5.20 и 5.23, N061, N062, N128 и N181.

- [Инициализация преобразователей и тип счётчика](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N131-converter-init.md) — № 5.15, N131 и N147.

- [Повторное чтение крайних double и выделения decimal](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N100-numeric-keys.md) — № 5.10, N100 и N125.

- [Проверка размещения перед запуском и переименованием](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N023-placement.md) — № 4.25, 4.26 и 4.29, N023 и N138.

- [Ссылки, заголовки и повторная фиксация WABI](net8-wabi-frame.md) — № 6.2, N016.

- [Диапазоны документов, условия и лимит слов WABI](net8-wabi-range.md) — № 6.6 и 6.9, N052, N179 и N137.

- [Удаление слов WABI на границе пары UTF-16](net8-wabi-suffix.md) — № 6.7, N102 и N122.

- [Общие счётчики корзин HNSW](net8-vector-count.md) — № 6.10, N003 и N053.

- [Смена режима хранения координат и размерность запроса HNSW](net8-vector-source.md) — № 6.21 и 6.14, N009, N037, N113 и N115.

- [Повтор ID и мягкое удаление в HNSW](net8-vector-ids.md) — № 6.15 и 6.16, N010, N011, N055, N058 и N173.

- [Границы коллекций и полей Biser](net8-biser-cursor.md) — № 5.7 и 5.8, N091, N093, N095, N121.

- [Беззнаковые числа и коллекции Biser PROTO](net8-biser-unsigned.md) — № 5.17, N152 и N094 из № 5.7.

- [Размер корзины и режим TurboQuant в HNSW](net8-vector-settings.md) — № 6.12, чтение старых корзин и проверка параметров.

- [Удаление векторов и видимость изменений HNSW](net8-vector-remove.md) — № 6.11 и 6.18, принадлежность узлов и чтение черновика.

- [Документ и задание WABI в одной транзакции](net8-wabi-queue.md) — № 6.1, фиксация и повторный запуск после остановки.

- [Восстановление при отсутствии дисковой таблицы](net8-journal-stores.md) — № 4.14, встроенный журнал .NET 8, совместимость и стенды.

- [HNSW. Вставка, откат и повторная фиксация](net8-vector-cycles.md) — № 6.13, 6.19, 6.20 и 6.22, поведение исправленной .NET 8 и стенды.

- [Векторная вставка до исправлений № 6.13 и 6.19](workspace.md#векторная-вставка-до-исправлений--613-и-619) — сверка 1.138, 1.143 и сборки с исправлением WABI.

- [WABI. Повторные правки и очередь индексации](net8-wabi-cycles.md) — № 6.3, 6.4, 6.5 и 6.8. [Проверка](workspace.md#wabi-повторные-правки-и-очередь-индексации).

- [Согласованность объекта и его индексов](net8-object-index.md) — № 5.21. [Проверка](workspace.md#согласованность-объекта-и-его-индексов).

- [Объекты и индексы до исправления № 5.21](workspace.md#проверка--521-до-исправления) — повторное открытие, индекс 0 и повторная вставка.
- [Чтение и запись Biser JSON](net8-biser-json.md) — № 5.5 и 5.6. [Проверка](workspace.md#чтение-и-запись-biser-json).

- [Проверка окончания GZip и Brotli](net8-stream-end.md) — № 5.4. [Сборки и данные](workspace.md#проверка-окончания-gzip-и-brotli).

- [Отмена записи файла Brotli](net8-brotli-file.md) — № 5.3. [Сборки и данные](workspace.md#отмена-записи-файла-brotli).

- [Граничные даты Biser](net8-biser-dates.md) — № 5.2. [Сборки и данные](workspace.md#граничные-даты-biser).

- [Дата и время в пользовательских XML-классах](net8-dbxml-members.md) — № 5.1.1. [Сборки и данные](workspace.md#дата-и-время-в-пользовательских-xml-классах).

- [Пробелы и даты в DbXML](net8-dbxml.md) — № 5.1. [Сборки и данные](workspace.md#пробелы-и-даты-в-dbxml).

- [Чтение DBreezeResources](net8-resource-cursor.md) — № 4.47. [Сборки и данные](workspace.md#чтение-dbreezeresources).

- [Имя файла StorageLayer](net8-storage-name.md) — № 4.46. [Сборки и данные](workspace.md#имя-файла-storagelayer).

- [Диапазон удалённого чтения и длины файлов](net8-remote-read.md) — № 4.44. [Сборки и данные](workspace.md#диапазон-удалённого-чтения-и-длины-файлов).

- [Адреса динамических блоков](net8-block-address.md) — № 4.41. [Сборки и данные](workspace.md#адреса-динамических-блоков).

- [Повтор Dispose у DbReaderWriterLock](net8-lock-dispose.md) — № 4.51. [Сборки и данные](workspace.md#повтор-dispose-у-dbreaderwriterlock).

- [Пустой ключ при чтении и обходе](net8-empty-key.md) — № 4.45. [Сборки и данные](workspace.md#пустой-ключ-при-чтении-и-обходе).

- [Проверка ключа до открытия вложенной таблицы](net8-nested-null.md) — № 4.40. [Сборки и данные](workspace.md#проверка-ключа-до-открытия-вложенной-таблицы).

- [Диапазон номеров вложенных таблиц](net8-slot-index.md) — № 4.55. [Сборки и данные](workspace.md#диапазон-номеров-вложенных-таблиц).

- [Ширина указателей вложенной таблицы](net8-nested-width.md) — № 4.38. [Сборки и данные](workspace.md#ширина-указателей-вложенной-таблицы).

- [Смена LinkToValue и актуальность адреса](net8-row-link.md) — № 4.52. [Сборки и данные](workspace.md#смена-linktovalue-и-актуальность-адреса).

- [Запись пустого массива поверх блока данных](net8-dynamic-empty.md) — № 4.48. [Сборки и данные](workspace.md#запись-пустого-массива-поверх-блока-данных).

- [Запрет перезаписи при InsertPart](net8-partial-overwrite.md) — № 4.43. [Сборки и данные](workspace.md#запрет-перезаписи-при-insertpart).
- [Фаза подготовки StorageLayer](net8-storage-phase.md) — № 4.54. [Сборки и данные](workspace.md#фаза-подготовки-storagelayer).
- [Владение массивом StorageLayer](net8-write-buffer.md) — № 4.53. [Сборки и данные](workspace.md#владение-массивом-storagelayer).
- [Двухфазная фиксация LTrie](net8-itr-commit.md) — № 4.57. [Сборки и данные](workspace.md#двухфазная-фиксация-ltrie).
- [Точечное чтение с диска](net8-point-read.md) — № 7.1.3. [Версии, код и результаты](workspace.md#точечное-чтение-с-диска).
- [Удаление и переименование в Backup](net8-backup.md) — № 4.32, 256 вариантов восстановления. [Версии и испытания](workspace.md#удаление-и-переименование-в-backup).
- [Занятый номер новой таблицы](net8-occupied.md) — № 4.30 и границы смены папки № 4.29. [Версии и испытания](workspace.md#занятый-номер-новой-таблицы).
- [Время жизни конфигурации DBreeze.Net8](net8-configuration.md) — № 4.27, 4.28 и 4.31, повторное открытие и смешанное размещение. [Версии и испытания](workspace.md#время-жизни-конфигурации-dbreezenet8).
- [Привязка транспорта RemoteInstance](net8-remote-binding.md) — № 4.34, транзакции и восстановление на одном сервере, [версии и испытания](workspace.md#привязка-транспорта-remoteinstance).
- [Удалённые участники журнала](net8-remote-participants.md) — № 4.17, восстановление на разных версиях сервера, [версии и испытания](workspace.md#удалённые-участники-журнала).
- [Файлы участников общего Commit](net8-journal-files.md) — № 4.16, неполное содержимое и повторы имён, [версии и испытания](workspace.md#файлы-участников-общего-commit).
- [Схема и журнал при запуске](net8-journal-bindings.md) — № 4.15, неполная схема, обработчики и [результаты](workspace.md#схема-и-журнал-при-запуске).
- [Прерывание замены](net8-restore-replace.md) — № 4.13, 80 остановок процесса и 240 открытий с записью, [сборки и замеры](workspace.md#прерывание-замены).
- [Повторное чтение донора](net8-restore-names.md) — № 4.10, имя и номер после переноса, [сборки и замеры](workspace.md#повторное-чтение-донора).
- [Совпадение файлов перед заменой](net8-restore-paths.md) — № 4.9, жёсткие ссылки, следующий номер, [сборки и замеры](workspace.md#совпадение-файлов-перед-заменой).
- [Проверка структуры перед заменой](net8-restore-data.md) — № 4.8, обрывы строк и узлов, активный откат, [сборки и замеры](workspace.md#проверка-структуры-перед-заменой).
- [Внешний источник замены](net8-external.md) — № 4.7, 54 сочетания версий и стоимость восстановления, [сборки и замеры](workspace.md#внешний-источник-замены).
- [Первое открытие таблицы](net8-creation.md) — № 4.6, проверка после переноса пяти исправлений в DBreeze, [сборки и замеры](workspace.md#создание-новой-таблицы).
- [Кеш обычных таблиц](net8-smallcache.md) — № 7.1.2 в DBreeze, удержание памяти и контроль скорости чтения, [стенд и патчи](workspace.md#кеш-обычных-таблиц).
- [Размещение после смены маски](net8-placement.md) — № 4.5 в DBreeze, относительные папки DISK, результаты проверки № 7.1.2, [стенд и патчи](workspace.md#размещение-после-смены-маски).
- [Обслуживание открытой таблицы](net8-active-table.md) — № 4.4 в DBreeze поверх № 7.1.1, [изолированный стенд](workspace.md#обслуживание-открытой-таблицы), проверка исходных файлов и стоимости транзакций.
- [Вставка в растущую таблицу MEMORY](net8-memory-insert.md) — № 7.1.1 в DBreeze, [стенд и патчи](workspace.md#вставка-в-растущую-таблицу-memory), сравнение с 1.138 и 1.143, цена первого Select.
- [Обрыв при удалённом Commit](workspace.md#обрыв-при-удалённом-commit) — [N169](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N169-remote-commit.md), проверка исхода по номеру операции, поведение 1.138 при прерванном обновлении и [замеры](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).
- [Журнал NET8 и группы участников](workspace.md#журнал-net8-и-группы-участников) — [N068 и N069](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N068-remote-journal.md), [N070](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N070-journal-finish.md), измерения и проверка разных версий.
- [Закрытие RemoteInstance NET8](workspace.md#закрытие-remoteinstance-net8) — [N168](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N168-remote-ownership.md) и N022, потеря ответа, второй читатель, фоновое закрытие и версии обработчика.
- [Размещение и очистка NET8](workspace.md#размещение-и-очистка-net8) — [N022](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N022-remote-storage.md) и N138, сопоставление хранилищ, серверных файлов и архивов.
- [Предварительная инвентаризация](net8-audit-inventory.md) — Указатель N001–N182, группы наблюдений и вопросы для обсуждения.
- [Рабочие каталоги](workspace.md) — Основная документация проекта, временные снимки и результаты проверок.
- [Порядок проверок](workspace.md#порядок-проверок) — Сначала Windows, обе архитектуры Linux после согласования готовности Windows с владельцем.
- [Замечания по .NET 8](net8-observations.md) — Потеря подтверждённой записи при смене писателя, исключение фоновой индексации, нестандартные заголовки WABI и частичная копия массива с ненулевой нижней границей.

## Реализация

- [Копирование графов](deep-copy.md) — Общие ссылки, циклы в массивах объектов, хеширование новых ключей и нижние границы прямоугольных массивов.
- [Повторное копирование после ошибки индекса](deep-copy.md#повторное-копирование-после-ошибки-индекса) — Частично заполненный словарь .NET и [разные ссылки на дочерний массив](net8-observations.md#после-ошибки-родитель-и-словарь-возвращают-разные-дочерние-массивы).
- [Копирование пустого объекта](deep-copy.md#копирование-пустого-объекта) — Повторные ссылки на System.Object и подстановка между двумя копированиями.
- [Журнал транзакций](journal.md) — Решения о фиксации, подготовленные участники, повторное открытие, отказ активного транспорта и старый формат имён.
- [Восстановление отдельного журнала](journal.md#восстановление-отдельного-журнала) — Выбор таблиц по схеме открытого движка, проверка повреждённого XML и [потеря решения при несовпадении схем](net8-observations.md#отдельный-журнал-теряет-решение-при-несовпадении-схем).
- [Порядок восстановления участников](journal.md#порядок-восстановления-участников) — Повторные имена, смена сервера, метки после ошибки и [очистка журнала при отсутствии файла таблицы](net8-observations.md#журнал-считает-отсутствующую-таблицу-успешно-восстановленной).
- [Сброс пустого удалённого журнала](journal.md#сброс-пустого-удалённого-журнала) — Проверка идентификатора RemoteInstance, ошибки фиксации двух таблиц и чтения после повторного открытия.
- [Отказы при сбросе удалённого журнала](journal.md#отказы-при-сбросе-удалённого-журнала) — Последовательность запросов и [остановка владельца до удаления файла](net8-observations.md#отказ-удаления-журнала-останавливает-владельца).
- [Уменьшение отдельного журнала](journal.md#уменьшение-отдельного-журнала) — Порог 10 МиБ, незавершённые решения, последующие участники и отказ пересоздания.
- [Блокировки, счётчики и Brotli](utility-compatibility.md) — Захват и освобождение, таймеры, пределы распаковки и отмена.
- [Проверки Brotli Optimal](brotli-experiments.md) — Точность счётчиков, обмен через границу 4 ГиБ и выделения в 0.56.0 и кандидате 0.57.0.
- [Конфигурация и состояние движка](engine.md) — Носители, состояние после ошибки и наблюдение за закрытием.
- [Управление таблицами](scheme.md) — Имена, пути, удаление и замена из внутренней таблицы при параллельной работе с другими таблицами.
- [Первая запись после замены](scheme.md#первая-запись-после-замены) — Обычное восстановление, воспроизведение устаревшего корня .NET и [размер узлов на диске](storage.md#резерв-дочерних-узлов).
- [Путь записи до замены](scheme.md#путь-записи-до-замены) — Переключение между ветвями при обновлении, пропущенной вставке и откате.
- [Чтение после замены](scheme.md#чтение-после-замены) — Сверка 129 файлов в обе стороны, порядок обхода и [ошибочный минимум в .NET](net8-observations.md#после-замены-обход-видит-ключи-недоступные-точечному-поиску).
- [Повторная замена и разная длина ключей](scheme.md#повторная-замена-и-разная-длина-ключей) — Счётчик читателя и писателя при двух заменах в одной или разных транзакциях.
- [Незавершённые изменения перед заменой](scheme.md#незавершённые-изменения-перед-заменой) — Ошибки завершения транзакции, повтор Count и [ссылка на собственный узел в .NET](net8-observations.md#замена-с-незавершённой-записью-сохраняет-ссылку-на-сам-узел).
- [Вложенные таблицы и коллекции](nested.md) — Чтение, запись, прямые ссылки, словари и множества.
- [Инкрементальные архивы IBP](backup.md) — Запись изменений, ротация, восстановление и уведомления о прогрессе.
- [Формат и транзакции](storage.md) — Как движок читает LianaTrie, фиксирует изменения и восстанавливает базу.
- [Прямой доступ к LianaTrie](direct-trie.md) — Корни, узлы, ключи, частичное чтение и видимость во время двухфазной фиксации.
- [Прямой доступ к StorageLayer](storage-layer.md) — Физические смещения, ширина указателя, [индекс диапазонов](storage-layer.md#индекс-диапазонов-прямой-записи), перекрывающиеся записи и видимость после отката.
- [Удалённое хранение](remote.md) — команды RemoteInstance, время жизни файлов и [предложение о заморозке интеграции](remote.md#предложение-о-заморозке-интеграции).
- [Потеря связи при фиксации через RemoteInstance](remote-failures.md) — Отказ доставки запроса или ответа, работающий сервер и восстановление другим движком.
- [Иерархические данные DataAsTree](data-tree.md) — счётчик и занятые ключи, однократное перечисление, сохранение части пакета, смена культуры, ссылки и обмен файлами с 1.144.
- [Поиск по WABI и правила регистра](text-search.md) — Знаковые маркеры шифрования, метки времени, нумерация слов, формат блоков, [декодирование UTF-8](text-search.md#декодирование-списка-слов), индексация при фиксации, границы суффиксов UTF-16 и диапазоны документов.
- [Повторное использование обработчика WABI](text-search.md#повторное-использование-обработчика-wabi) — Пустые списки слов, прежние ссылки после Commit и отсутствие идентификаторов после Rollback.
- [Фоновая индексация WABI и восстановление заданий](deferred.md) — Формат очереди, обработка заданий, уведомления и поведение при повторном выполнении.
- [Воспроизведение очереди Net8](deferred.md#воспроизведение-очереди-net8) — Смешанные правки одного ID, пустой Commit после отката и чтение очереди после прерывания процесса на одноразовых базах.
- [Векторные таблицы HNSW](vector.md) — [Знаковые счётчики после отката](vector.md#счётчики-после-повторного-удаления), обмен дисковыми таблицами с повтором внешнего ID с разными координатами между исполнителями и повторная обработка MSE, форматы вершин и координат, запись графов с NaN и TurboQuant, [повторная запись точки входа](net8-observations.md) и [выделения памяти при удалении](benchmarks.md).
- [Замена координат и поиск после отката](vector.md#замена-координат-и-поиск-после-отката) — Влияние первого поиска на координаты и ошибка при чтении отсутствующего узла.
- [Повторное использование кеша HNSW](vector.md#повторное-использование-кеша-hnsw) — Пропуск точек в поиске после Commit, возврат отменённых узлов и проверка обоих режимов Rust.
- [Разная длина векторов](vector.md#разная-длина-векторов-в-одном-графе) — Вставка, обмен графами и [неверный ближайший ID после короткого запроса](net8-observations.md#короткий-запрос-hnsw-меняет-ближайший-id-при-следующем-поиске).
- [Фиксация после ошибки вставки](vector.md#фиксация-после-ошибки-вставки) — Прерванное построение HNSW и [узлы без координат после Commit](net8-observations.md#commit-после-ошибки-vectorsinsert-сохраняет-узлы-без-координат).
- [Ошибка на границе порций HNSW](vector.md#ошибка-на-границе-порций) — Сохранение первой тысячи точек и [удаление ещё не заменённого ID](net8-observations.md#ошибка-в-начале-порции-hnsw-удаляет-ещё-не-заменённый-id).
- [Повтор вставки после исключения](vector.md#повтор-вставки-после-исключения) — Повторное использование номера узла, [общий адрес двух ID и их одновременное удаление](net8-observations.md#повтор-vectorsinsert-после-ошибки-связывает-два-id-с-одним-узлом).
- [Отложенные отметки удаления](vector.md#отложенные-отметки-удаления) — Видимость изменений, [удаление после отката](net8-observations.md#после-ошибки-vectorsremove-откат-не-отменяет-удаление) и [ошибка повторного входа при чтении корзины](net8-observations.md#неверный-номер-корзины-оставляет-блокировку-чтения-hnsw).
- [Вставка и смена точности после ошибки удаления](vector.md#вставка-и-смена-точности-после-ошибки-удаления) — Замена ID и [расхождение счётчика с отметками двух графов](net8-observations.md#два-графа-hnsw-записывают-разные-отметки-с-одним-счётчиком).
- [Полнота поиска HNSW и точность TurboQuant](vector-quality.md) — Сравнение с полным перебором и повторная вставка ID.
- [Внешний источник HNSW в 0.36.0](vector-0360.md) — Время чтения и обхода, обращения к загрузчику и память на 10 000 точек.
- [Ресурсы движка](resources.md) — Пакетные операции, кеширование, выборки по префиксу и хранение пустых значений.
- [Объекты и RandomKeySorter](objects.md) — Момент резервирования, буфер индексов, идентификаторы, обычное и ускоренное обновление.
- [Исходные стенды .NET](original-probes.md) — Обмен базами LianaTrie, вложенные таблицы, дисковый сценарий и проверка восстановления.
- [Преобразование значений](data-types.md) — Маркеры nullable, пустые значения и проверка байтов по DLL.
- [Строки, сериализаторы и исключения](serialization.md) — кодировки, MJSON, [пробельный текст и календарные типы DbXML в 1.144](serialization.md#dbxml-в-1144), пользовательские значения и коды ошибок DBreeze.
- [Операции с байтами и строками](bytes.md) — Little-endian, фиксированные колонки, строковые функции, сравнение и арифметика массивов.
- [Координация транзакций](transactions.md) — Резервирование таблиц, ожидание, видимость изменений, общая история адресов MEMORY, SelectDirect после переноса, удаления и очистки до 5 000 строк, частичное чтение крупных записей из снимка.
- [Длинные серии фиксаций MEMORY](transactions.md#длинные-серии-фиксаций-memory) — Хранение границ порций и проверка SelectDirect до 1 026 фиксаций.
- [Нерегулярные удаления и очистки MEMORY](transactions.md#нерегулярные-удаления-и-очистки-memory) — Группы адресов, разделение снимков и прямое чтение после 2 049 пар удалений.
- [Резервирование и прямое чтение](transactions.md#резервирование-и-прямое-чтение) — Выбор корня при точном имени или маске и чтение после Commit и Rollback.
- [Длинные префиксы ключей MEMORY](transactions.md#длинные-префиксы-ключей-memory) — Порядок записи поколений и проверка SelectDirect для ключей до 65 535 байт.
- [Выделения при чтении длинного префикса](benchmarks.md#выделения-при-чтении-длинного-префикса) — Измерения на общей глубине 4 095 до и после изменения структуры узла.
- [Родитель и единственный вложенный корень MEMORY](transactions.md#родитель-и-единственный-вложенный-корень-memory) — Пустые слоты перед корнем, выборка по одному адресу из двух таблиц и поведение при нулевой ссылке.
- [Соседние вложенные корни MEMORY](transactions.md#соседние-вложенные-корни-memory) — Порядок записи ветвей, перенос родителя и проверка указателей при чередовании вставок в два и три слота.
- [Изменения соседних корней MEMORY](transactions.md#изменения-соседних-корней-memory) — Старые версии одинаковых ключей в разных слотах, очистка, повторное заполнение и раздельный запрет перезаписи.
- [Двоичный протокол Biser](biser.md) — Поля, словари, сдвиг однобайтовых коллекций и проверка малых скаляров.
- [Biser JSON](biser-json.md) — Даты, экранирование, исходные единицы UTF-16, форматирование и вложенные объекты.
- [Словари с составными ключами](multikey.md) — Поиск и удаление по префиксу, порядок записей и пользовательский кодек.
- [Хеширование, генератор и фильтр Блума](utilities.md) — Порядок смешивания, состояние генератора и зависимость строковых хешей от процесса.
- [Матрица совместимости](compatibility.md) — Эталон, проверка констант API, воспроизводимые сценарии и границы текущего порта.
- [Слияние таблиц в 0.38.0](merge-0380.md) — От двух до восьмидесяти источников с совпадающими ключами, порядок выдачи и стоимость выбора строки.
- [Windows AMD64 и 1.146](benchmarks-1.146.md) — выделения памяти, стоимость работы с таблицами и кеш TurboQuant.
- [Измерения](benchmarks.md) — Сравнение последовательного и случайного CRUD, проверка полноты отчётов, стоимость истории адресов, выделения при удалении, SelectDirect в MEMORY и изменение 10 000 документов WABI.
- [Параллельная запись и восстановление в 0.23.0](writers-0230.md) — Два участника, один и четыре потока, задержки commit и rollback и проверка после аварий.
- [Дисковая нагрузка в 0.3.0](performance-030.md) — Сравнение чтения из разных транзакций, кеша и потребления памяти на наборах до миллиона строк.
- [Кеши узлов и страниц в 0.4.0](cache-040.md) — Число декодирований и обращений к файлу при разных лимитах и перестановках ключей.
- [Повторное чтение в 0.34.0](nested-0340.md) — Два прохода по одинаковым файлам, число декодирований и выделенные байты.
- [Вложенные таблицы в 0.33.0](nested-0330.md) — Вставка по одной записи, повторное открытие и чтение до миллиона строк.
- [Чтение в 0.32.0](cache-0320.md) — Отдельные счётчики выделений, порядок запуска и исправление распределения страниц.
- [Общий кеш движка 0.5.0](cache-050.md) — Измерения случайного чтения и обходов, задержки и пик памяти для одной и восьми таблиц.
- [Поиск в памяти в 0.13.0](search-0130.md) — Индексация текста, построение HNSW, задержки запросов, выделения памяти и качество top-1.
- [Потоки и буферы GZip](compression.md) и [запись Brotli в 1.144](utility-compatibility.md#запись-и-распаковка-в-1144) — [повторное использование декодера](compression.md#повторное-использование-декодера), обрывы, ограничения размера, отмена и сохранение жёстких ссылок.
- [Поиск в памяти в 0.15.0](search-0150.md) — Сравнение при M = 15, одном потоке и независимых копиях векторов.
