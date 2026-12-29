---
type: report
title: "DBreezeRust 0.118.0 и Python 0.1.0"
description: "Локальная сборка для трёх платформ, проверка пакетов и обмен с DBreeze .NET 1.150."
sources:
  - id: package
    resource: "../../Cargo.toml"
  - id: archives
    resource: "../../tools/release-archives.py"
  - id: verification
    resource: "../../tools/check-package.py"
  - id: signatures
    resource: "../../tools/sign.py"
  - id: python
    resource: "../../PythonCnnector/pyproject.toml"
  - id: python-binding
    resource: "../../PythonCnnector/Cargo.toml"
  - id: python-checks
    resource: "../../PythonCnnector/tests/test_dbreeze.py"
  - id: publishing
    resource: "https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/"
  - id: search
    resource: "text-bm25.md"
  - id: interop
    resource: "interop.md"
  - id: suite
    resource: "../../tools/windows-sqlite/run-release.ps1"
---

# DBreezeRust 0.118.0

Запись относится к ранней локальной сборке. Первая версия коннектора для PyPI описана в [отчёте Python 0.118.0](python-0.118.0.md).

29 декабря 2026 года из рабочего дерева подготовлены исходный пакет Cargo, три двоичных архива и отдельный wheel. Для приёмки использована релизная DLL net8.0 из DBreeze.1.150.2026.1229.nupkg с SHA-256 `BBBEF70CEF58A911D8C430EC7C482B8185ABBA13F54A11C23FDED09AF33286E6`. Публикация в реестры выполняется отдельно.

## Состав и проверка

| Файл | SHA-256 |
|---|---|
| dbreeze-0.118.0.crate | `d61f16a42651e32b547f17959dfcc83f2526286c3b218c0c8729dab137ed118b` |
| dbreeze-0.118.0-x86_64-pc-windows-msvc.zip | `9a0d63bbfb55bb940f5ef6e1befc73f9fe79638e9254d822d6c289b9dcaac012` |
| dbreeze-0.118.0-x86_64-unknown-linux-gnu.zip | `23e2a6ed517cc06cf0299bfa1668c8a837e4da9dac226c3472353cebeb9e317e` |
| dbreeze-0.118.0-aarch64-unknown-linux-gnu.zip | `e9e531a35c0bc815213fef366289d2a8395b1801510e1b4216e73c6e5ddf9e44` |
| dbreeze-0.1.0-cp313-cp313-win_amd64.whl | `4f15a16792ef310f8cd1925b2a5dcf03afbdf0963e2f0e08189d2c5087458ea9` |

Для воспроизведения подготовьте отдельный исходный каталог с текущими Cargo.toml, Cargo.lock, README.md, LICENSE, LICENSE-DBreeze и папками src, tests, examples, benches. Упакуйте через `cargo package --locked --offline --allow-dirty --manifest-path <путь-к-Cargo.toml>`. Для этого выпуска использован снимок без служебной записи Git. После успешной проверки Cargo поместите .crate в `.artifacts/dist/0.118.0`, выполните `python -B tools/release-archives.py` и `python -B tools/check-package.py --source-snapshot`. После проверки содержимого владелец подтвердил подпись через локальное окно. Для .crate и трёх ZIP созданы подписи Ed25519. Повторный запуск `python -B tools/sign.py verify` успешно проверил все четыре подписи открытым ключом. Файл wheel не входит в этот набор.

Компилятор rustc 1.101.0 работал в Windows x64 MSVC. При прямой линковке .rlib указывайте ту же версию, хост, нужный target и каталог deps. Компилятор загружает serde_derive на хосте даже при сборке программ для Linux. Первая пробная упаковка пропускала эту DLL. В проверенных архивах она включена как зависимость компилятора. Приложение на Linux не загружает её при исполнении. Для сборки непосредственно на Linux используйте исходный пакет Cargo.

Пример из [руководства](../human/DBreeze%20Rust.%20Human%20Documentation.docx) слинкован с библиотеками из распакованных ZIP. Программа выполнена в Windows x64, Linux x64 через WSL и Linux ARM64 через QEMU. Во всех трёх средах получены ID 101 и 102 с оценками 0,048916 и 0,048652. Общая проверка дала 1 014 тестов Rust, 192 примера rustdoc из справочника и 244 строки PASS [обмена](interop.md). Проверки форматирования и Clippy прошли. С распакованной Windows-библиотекой и каждой из двух DLL net8.0 и net11.0 из NuGet прошла ещё 21 проверка поиска, включая обмен 9 000 ожидающих изменений.

## Python

В [коннекторе](../../PythonCnnector/README.md) сохранена собственная версия 0.1.0. В Cargo.lock используется DBreezeRust 0.118.0. Под стандартным CPython 3.13 x64 на Windows собран wheel через maturin с параметрами `build --release --locked --offline`. После установки в отдельную виртуальную среду прошли пять тестов. Подготовлены [справочник](../../PythonCnnector/_docs/DBreeze_Python_skill.md) и [руководство](../../PythonCnnector/_docs/DBreeze%20Python.%20Human%20Documentation.docx). Они описывают работу с ключами, транзакции, постраничное чтение, поиск, обслуживание и обработку ошибок.

### Проверка перед первой публикацией Python

29 декабря 2026 года публичные запросы `/pypi/dbreeze/json` на PyPI и TestPyPI и `/simple/dbreeze/` на PyPI вернули HTTP 404. Это не гарантирует [доступность имени](https://docs.pypi.org/project-management/choosing-a-name/). [Предварительная настройка Trusted Publisher](https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/) сама по себе не резервирует имя. Ничего в реестры не загружалось.

После перехода на Unicode1 проверен отдельный локальный sdist. Из PythonCnnector выполнен `maturin sdist`. Архив содержит движок, Unicode1, лицензии и Cargo.lock коннектора. Из архива в пустом рабочем каталоге выполнен `python -m pip wheel --no-index --no-deps --no-build-isolation --no-cache-dir` с установленными maturin и Rust, с локальным кешем зависимостей Cargo. Полученный wheel установлен в отдельную виртуальную среду Windows x64 CPython 3.13. Все шесть тестов прошли, включая проверку Unicode1. Linux, macOS и другие версии Python в этом опыте не проверялись.

У локальных сборок до и после замены анализатора одинаковое имя файла wheel. Для выпуска собирайте один набор из зафиксированной ревизии в новом каталоге. Убедитесь, что Git отслеживает исходники PythonCnnector. Сверьте README, ссылки проекта и лицензионные файлы в итоговых дистрибутивах. Согласуйте `requires-python` с проверенной матрицей. В штатной сборке расширения [PyO3 0.23.5](https://github.com/PyO3/pyo3/blob/v0.23.5/pyo3-ffi/build.rs) ограничивает CPython сверху версией 3.13.

## Повторяемый замер

[Сценарий запуска](../../tools/windows-sqlite/run-release.ps1) использует архив Windows, DLL последнего локального NuGet-пакета и проверенную библиотеку SQLite. Исходные данные сверяются до первого измерения. После всех шести повторов на движок [генератор](../../tools/windows-sqlite/release_report.py) заменяет один [документ в репозитории DBreeze](https://github.com/hhblaze/DBreeze/blob/master/Documentation/benchmarks/DBreezeVsSQLite.md). Частичная серия не заменяет предыдущий отчёт.
