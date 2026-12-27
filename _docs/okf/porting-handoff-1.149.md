---
type: report
title: "Эталон DBreezeRust — DBreeze.Net8 1.149.2026.1227"
description: "Выбор точной сборки 1.149, контрольные суммы стендов и порядок проверки совместимости."
sources:
  - id: timing
    resource: "benchmarks-1.149.md"
  - id: verify
    resource: "../../tools/verify-reference.ps1"
  - id: oracle
    resource: "../../tools/build-oracle.ps1"
  - id: hooks
    resource: "../../tools/build-hooks.ps1"
  - id: history
    resource: "porting-handoff-1.148.md"
---

# Переход на DBreeze.Net8 1.149

27 декабря 2026 года владелец назначил DBreeze .NET 1.149 эталоном API, поведения, файлового формата и новых измерений. Во время перехода появился пакет **DBreeze.1.149.2026.1227.nupkg**. Для приёмки закреплена его DLL `lib/net8.0/DBreeze.dll`, SHA-256 начинается на `1E5AF7B3`. Замеры скорости в существующем отчёте сделаны с кандидатом `1.149.2026.1226`, SHA-256 `A1465834…`. [Результаты сравнения](benchmarks-1.149.md)

Минимальная версия DBreeze для обмена файлами — 1.144. Исходный проект DBreeze используется для чтения. За основу сценариев берутся уже принятые контракты. Доказательства совместимости 1.148 относятся к той сборке. [История 1.148](porting-handoff-1.148.md)

## Контрольные суммы

Снимок `.artifacts/dbreeze-net8-reference-1.149.2026.1227-1e5af7b3/` содержит пакет из `../DBreeze/Deployment/Nuget/`, извлечённые DLL, инструментированную копию и манифест `reference.sha256`. DLL net8.0 побайтно совпадает с `../DBreeze/DBreeze.Net8/bin/Release/net8.0/DBreeze.dll`. Сохраняй снимок при очистке.

| Файл | Назначение | SHA-256 |
|---|---|---|
| `DBreeze.1.149.2026.1227.nupkg` | Релизный пакет | `0F3C277D1061781F64668FF607E7305B33DE3A47B3A5C11A2E4E9DF8B8F47057` |
| `DBreeze.dll` | Эталон net8.0 | `1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A` |
| `net11.0/DBreeze.dll` | Сборка net11.0 из пакета | `062B0B22842FE1372B4C1865939098A3A80529C8294E0757D4DE172BD5359E4F` |
| `hooks/DBreeze.dll` | Инструментированная net8.0 для аварийных сценариев | `C135FF42F46CFFF190205D835D5BFA776835A6E3B51CE0F6724DF8282AF705EF` |

Oracle и Probes по умолчанию загружают DLL net8.0 из пакета. Для аварийных сценариев `build-hooks.ps1` берёт инструментированную DLL из снимка, проверяет SHA-256 и готовит отдельный стенд `.artifacts/hooks-1.149.2026.1227/`. Инструментированная DLL собрана из исходников 1.149.2026.1227 с `DBreezeDurabilityTestHooks=true` и `SignAssembly=false`, результаты сборки находятся под `.artifacts`.

## Порядок проверки

```powershell
& ./tools/dotnet-env.ps1
./tools/verify-reference.ps1
./tools/build-oracle.ps1
./tools/build-probes.ps1
python -B tools/api.py --surface
./tools/visibility.ps1
./tools/file-history.ps1
./tools/interop.ps1
```

Для старого снимка используй `./tools/verify-reference.ps1 -Reference 1.148` или `./tools/build-oracle.ps1 -Reference 1.148`. Исторические сравнительные прогоны SQLite сохраняют собственные сборки и настройки.

## Проверки при переходе

На релизной DLL 1.149.2026.1227 сверены 1 271 элемент публичного API и 128 методов доступа. Проверки видимости дали 60 304 совпадения. Для вложенных таблиц совпали 73 наблюдения в памяти и 73 на диске. Проверены чтение и изменение баз 1.144 обоими движками и четыре сценария восстановления исходных файлов 1.144 после остановки процесса.

Стандартный тест обмена и восстановления `interop.ps1` прошёл, включая RemoteInstance и вложенные таблицы. В отдельных проверках Oracle отклонил DLL кандидата 1.149.2026.1226 и подмену инструментированной DLL обычной релизной. Журналы находятся в `.artifacts/accept-149-release/`.
