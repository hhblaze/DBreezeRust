---
type: report
title: "DBreeze Python 0.118.0 на PyPI"
description: "API, двоичные пакеты, проверка описаний и выпуск из отдельной ветки DBreezeRust."
sources:
  - id: binding
    resource: "../../PythonCnnector/Cargo.toml"
  - id: metadata
    resource: "../../PythonCnnector/pyproject.toml"
  - id: guide
    resource: "../../PythonCnnector/_docs/DBreeze_Python_skill.md"
  - id: tests
    resource: "../../PythonCnnector/tests/test_dbreeze.py"
  - id: examples
    resource: "../../PythonCnnector/tools/check_examples.py"
  - id: archive-checks
    resource: "../../PythonCnnector/tools/check_release.py"
  - id: workflow
    resource: "https://github.com/hhblaze/DBreezeRust/blob/python-v0.118.0/.github/workflows/release-python.yml"
  - id: pypi
    resource: "https://pypi.org/project/dbreeze/0.118.0/"
  - id: tag-build
    resource: "https://github.com/hhblaze/DBreezeRust/actions/runs/52542833293"
  - id: pypi-files
    resource: "https://pypi.org/pypi/dbreeze/0.118.0/json"
  - id: publisher
    resource: "https://docs.pypi.org/trusted-publishers/using-a-publisher/"
---

# Python 0.118.0

29 декабря 2026 года опубликован [dbreeze 0.118.0](https://pypi.org/project/dbreeze/0.118.0/). [Ветка проверки](https://github.com/hhblaze/DBreezeRust/actions/runs/52541681621) и [запуск по тегу](https://github.com/hhblaze/DBreezeRust/actions/runs/52542833293) успешно завершены. Тег [python-v0.118.0](https://github.com/hhblaze/DBreezeRust/tree/python-v0.118.0) указывает на `d0ef44d2e67133c3484dab20ac4a0a24d56b2cfe`. Исходники движка и привязок совпадают с `main` в коммите владельца `993ee38`. Ветка выпуска дополнительно содержит workflow и обновления документации, тестов и проверок пакета. В `main` эти правки автоматически не переносились.

## Состав и совместимость

Первая публичная версия Python синхронизирована с Rust. Ранний номер 0.1.0 относился к локальным экспериментам. В `PythonCnnector` версия берётся из Cargo.toml коннектора, зависимость на родительский движок требует точного совпадения. Отдельный `publish = false` исключает публикацию вспомогательного крейта в Cargo. В wheel встроен движок с Unicode1 и PretokenizedV1. Внешнего сервера и зависимостей времени исполнения для Python нет.

PyO3 0.30.1 использует `abi3-py310` и `Python::detach`. Нижняя граница CPython 3.10 нужна в том числе для синтаксиса типов Python. Буферы преобразуются через Python memoryview до отправки задания. Пакеты предназначены для стандартного CPython с GIL. Для каждой архитектуры и ОС нужен свой файл. PyPy и свободнопоточные сборки в эту матрицу не входят.

## Проверки

- В сигнатурах восстановлены размер буфера, параметр отложенной индексации для четырёх операций, методы pending и verify_summary. Убраны из публичного пространства подсказок два служебных псевдонима типов. Проверки `mypy.stubtest` и `mypy --strict --python-version 3.10` выполняются отдельно.
- Один и тот же wheel установлен в чистые среды Windows x64 CPython 3.10, 3.11, 3.12, 3.13, 3.14 и 3.15. Восемь проверок на интерпретатор. Linux x64 дополнительно проверен в WSL с CPython 3.12. Тест выгрузки при буфере 1024 байта учитывает удаление имени файла сразу на Unix и при закрытии на Windows. После фиксации проверяются все 32 ID и частота термина.
- Установленный wheel проверяется командой `python -I -B -m unittest discover -s tests -v` из PythonCnnector. Для доверенного дерева исходников запустите `python -I -B tools/check_examples.py`. Сценарий исполняет 22 программы из PYPI.md, README, справочника и DOCX. При миграции импортируется 1001 строка порциями по 1000.
- Сборщик maturin переносит корневой README Rust в архив исходников. Для PyPI используем отдельный PYPI.md. Проверяем совпадение описаний, версии и лицензий прямой сборки и сборки из sdist. Исходники коннектора, тесты, лицензии и скрипты остаются в репозитории после очистки .artifacts.

## Публикация

Владелец выбрал только основной PyPI. Доверенный издатель привязан к `hhblaze/DBreezeRust`, файлу `release-python.yml` и окружению `pypi`. Право OIDC получает только шаг публикации в отдельном задании после проверки полного набора. При выпуске 0.118.0 workflow отслеживался в ветке выпуска. На момент первого выпуска владелец исключил его в main. При подготовке следующих версий сохраняйте workflow в ветке, на которую ставится тег. Существующий HTTPS-токен не мог добавлять workflow. Первый файл сохранён через редактор GitHub.

Для новой версии обновите версию коннектора и точную зависимость на движок, Cargo.lock, инструкции установки и ссылки на тег. Обновите THIRD-PARTY-NOTICES.txt через `python tools/notices.py` и сверьте лицензии. Ветка `python/**` запускает проверки без публикации. После успешной проверки ставьте тег `python-v<версия>` на проверенный коммит. Публикация запускается по отправке тега. Перед повтором после сбоя сверьте уже принятые PyPI имена файлов и SHA-256. Установка в чистую среду с `--only-binary=:all:` проверяет выбор готового пакета без локальной компиляции.

## Проверка после публикации

Из PyPI без кеша в чистую среду Windows x64 CPython 3.13 установлен `dbreeze==0.118.0` с `--only-binary=:all:`. Пройдены восемь тестов, 22 программы и `pip check`. Для конечного файла из реестра повторно пройдены все 48 проверок на Windows и восемь на Linux x64 в WSL. До публикации на локальных сборках дополнительно проверен перенос одной закрытой базы Windows 3.10 → Linux 3.12 → Windows 3.15 с обновлением строки и индекса Unicode1. Исходный архив проверялся в изолированной сборке pip и на GitHub Actions.

На четырёх скачанных wheel `abi3audit --strict` не выявил нарушений. Для пяти файлов прошли `twine check --strict` и `tools/check_release.py --complete`. Указанные SHA-256 совпали с хешами файлов, JSON PyPI и значениями в отчётах о происхождении PyPI. В них указан издатель hhblaze/DBreezeRust с release-python.yml и окружением pypi.

| Файл PyPI | SHA-256 |
| --- | --- |
| dbreeze-0.118.0-cp310-abi3-macosx_10_12_x86_64.whl | 72e4a9289680a8b474de5e853c0b4a1e05be9997642c328dbc9b6d2c8cacc566 |
| dbreeze-0.118.0-cp310-abi3-manylinux2014_aarch64.manylinux_2_17_aarch64.whl | c369298be13bdc07bb1dc6804b837484e116d1982ac1494d55fe3959afa6e5ac |
| dbreeze-0.118.0-cp310-abi3-manylinux2014_x86_64.manylinux_2_17_x86_64.whl | bb10efd314b60bfb8a4687ccc371f20e2de0d4a60d2a8cb2fb4b2517290585f0 |
| dbreeze-0.118.0-cp310-abi3-win_amd64.whl | 5c6f3b0a36414ded0ce70a18491a6d431d1fcd48dcb6bfcb307973d424542920 |
| dbreeze-0.118.0.tar.gz | c76d107964cb8d3c12987a9c3d679fc555ab0bca4f542d591062e428763f8c14 |

## Выпуск из main

Начиная с [Python 0.118.1](python-0.118.1.md), коннектор может выпускаться отдельно внутри той же серии с точной зависимостью на существующий движок. При этом версию крейта менять не требуется.

29 декабря 2026 года после публикации Python 0.118.0 владелец синхронизировал файлы коннектора в main. [Коммит f20522d](https://github.com/hhblaze/DBreezeRust/commit/f20522d6cd14208fe7e465212dfa87d556799828) перенёс неизменённый [workflow](../../.github/workflows/release-python.yml) в основную ветку. Все 19 файлов коннектора и сам workflow сверены с тегом. Временная ветка удалена, тег сохранён. Условия выпуска действуют в main. Для следующей версии отдельная ветка не нужна.

Совмещайте подготовку Python с [выпуском Rust](cargo-release-0.118.0.md#повторяемый-выпуск). Проверьте оба реестра, закрепите один коммит main и запустите в GitHub Actions → DBreeze Python → Run workflow на main. Это проверит сборку без публикации. Обычный push в main также ничего не публикует. После успешной проверки и поручения на выпуск отправьте тег `python-v<версия>` на этот же коммит. Не перемещайте прежний тег. После успешной загрузки проверьте версию, контрольные суммы и установку через pip из чистого окружения. Если версия уже есть в PyPI, проверьте её и не загружайте повторно.

## Отложенная платформа

- [ ] Добавить отдельный wheel macOS ARM64 для Apple Silicon после нативного запуска тестов на этой архитектуре. У GitHub не хватало исполнителей ARM64. Владелец выбрал выпуск без этого wheel. Перед добавлением к той же версии нужно сохранить состав исходников, проверить текущие файлы на PyPI и настроить загрузку только нового файла. Существующий workflow публикует полный комплект по новому тегу.

Сборка для Linux ARM64 проходит на нативном исполнителе и входит в первый выпуск. Под macOS готовый пакет предназначен только для Intel x64.
