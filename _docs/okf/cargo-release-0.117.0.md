---
type: guide
title: "Сборка и публикация DBreezeRust 0.117.0"
description: "Один исходный пакет Cargo, три архива библиотек и порядок подписи и публикации."
sources:
  - id: manifest
    resource: "../../Cargo.toml"
  - id: reference
    resource: "porting-handoff-1.149.md"
  - id: packaging
    resource: "https://doc.rust-lang.org/stable/cargo/commands/cargo-package.html"
  - id: registry
    resource: "https://doc.rust-lang.org/stable/cargo/reference/publishing.html"
  - id: releases
    resource: "https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository"
---

# DBreezeRust 0.117.0

Имя пакета — `dbreeze`, версия — `0.117.0`, лицензия — BSD-2-Clause. В Cargo-пакет входят исходники, примеры, тесты, `Cargo.lock` и лицензионные уведомления DBreezeRust и исходного DBreeze. Эталон приёмки — DBreeze.Net8 1.149.2026.1227. [Контрольная точка](porting-handoff-1.149.md)

## Артефакты выпуска

Каталог подготовки — `.artifacts/dist/0.117.0/`. У каждого архива есть файл `.sha256`.

| Артефакт | Назначение |
|---|---|
| `dbreeze-0.117.0.crate` | Исходный пакет для всех платформ |
| `dbreeze-0.117.0-x86_64-pc-windows-msvc.zip` | Windows x64, MSVC |
| `dbreeze-0.117.0-x86_64-unknown-linux-gnu.zip` | Linux x64, glibc |
| `dbreeze-0.117.0-aarch64-unknown-linux-gnu.zip` | Linux ARM64, glibc |

Архивы содержат `libdbreeze.rlib`, библиотеки зависимостей, их лицензионные уведомления, `Cargo.lock`, точную версию компилятора и пример подключения. Для подключения готовой `.rlib` используй тот же rustc 1.101.0 и соответствующий target. При обычной установке через Cargo пользователь получает исходники и собирает библиотеку своим компилятором. [Формат Cargo-пакета](https://doc.rust-lang.org/stable/cargo/commands/cargo-package.html)

## Проверки выпуска

27 декабря 2026 года Cargo проверил сборку после распаковки исходного пакета из 272 файлов. Три библиотеки собраны rustc 1.101.0 в Release. Из каждого распакованного ZIP слинкован пример. Он создал, изменил и повторно открыл тестовую базу на Windows x64, на Linux x64 в Ubuntu 24.04 через WSL и на Linux ARM64 через QEMU в WSL. Проверены архитектура исполняемых файлов, содержимое архивов и четыре SHA-256. Журналы сборок и сверки сохранены в `.artifacts/release-0.117.0/`. Все четыре артефакта подписаны Ed25519, подписи проверены открытым ключом.

## Подпись при подготовке крейта

При подготовке выпуска агент проверяет архивы, запускает локальное окно подписи и затем проверяет подписи. Владелец вводит пароль в открывшемся окне. Инструмент использует существующую пару `dbreezerust-release.key` и `dbreezerust-release.pub` из соседнего каталога `Keys`. Точный путь закреплён в правилах проекта. [AGENTS.md](../../AGENTS.md)

## crates.io

27 декабря 2026 года опубликован `dbreeze 0.117.0`. Cargo упаковал проверенную копию исходников из `.artifacts/release-0.117.0/source/`. SHA-256 пробного пакета, пакета при отправке и скачанной из реестра копии совпал с SHA-256 локально подписанного `.crate` — `40DCCAA6291799A7E516D8F7F6E8BA5032669BF6B25DB545786398F790937363`. [Версия в реестре](https://crates.io/crates/dbreeze/0.117.0)

### Процедура для следующего выпуска

Зафиксируй исходники следующей версии в релизном коммите. Для выпуска нужна учётная запись владельца `dbreeze` и токен с правом публикации обновлений для этого крейта. Запусти команды из корня проекта. При необходимости введи токен в приглашении Cargo. [Пошаговая инструкция Cargo](https://doc.rust-lang.org/stable/cargo/reference/publishing.html)

```powershell
cargo login
cargo publish --locked --dry-run
cargo publish --locked
```

Для потребителей после появления версии в реестре.

```powershell
cargo add dbreeze@0.117.0
```

## GitHub Releases

Если выпускаешь готовые библиотеки, поставь тег `v0.117.0` на тот же релизный коммит. Подготовка выпуска включает локальную подпись и проверку следующими командами. [Инструмент подписи](../../tools/sign.py)

```powershell
python -B tools/sign.py sign
python -B tools/sign.py verify
```

Создай черновик GitHub Release для этого тега. Приложи три ZIP, их файлы `.sha256` и `.sig`, а также `dbreezerust-release.pub`. Исходный пакет распространяется через crates.io. При публикации исходного архива как дополнительного файла GitHub Release используй точный файл, который хочешь распространять, вместе с рассчитанным для него SHA-256 и подписью. Опубликуй черновик после проверки файлов. [Справка GitHub Releases](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository)
