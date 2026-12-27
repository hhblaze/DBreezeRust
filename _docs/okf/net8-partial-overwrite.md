---
type: report
title: "DBreeze.Net8. Запрет перезаписи при InsertPart"
description: "№ 4.43, N076 и N118. Старые ссылки после частичной записи и область настройки."
sources:
  - id: original
    resource: "net8-observations.md"
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N076-partial-overwrite.md"
  - id: node
    resource: "../../../DBreeze/DBreeze.Net8/LianaTrie/LTrieGenerationNode.cs"
  - id: tests
    resource: "../../../DBreeze/DBreeze.Net8.Tests/PartialOverwriteTests.cs"
---

# DBreeze.Net8. Запрет перезаписи при InsertPart

[Разбор № 4.43](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N076-partial-overwrite.md) · [Сравнение времени, памяти и совместимости](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--443-частичные-обновления-при-запрете-перезаписи) · [Сборки и материалы](workspace.md#запрет-перезаписи-при-insertpart)

В исправленной DLL активный запрет переносит существующую запись при InsertPart. Незатронутые байты сохраняются. По прежнему адресу читается старое значение, по ключу доступно новое. Dispose транзакции сбрасывает настройку. Оба вида завершения цикла сохраняют её в том же объекте Transaction. Настройка вложенного слота независима, а существующий объект чтения отклоняет её смену. В исторических сценариях N076 и N118 сохраняются исходные результаты.

При дисковой проверке 1.138 сокращение значения через живой вложенный объект после промежуточного многотабличного Commit отсутствовало после нового открытия. В файловом обмене использованы отдельные транзакции. Это наблюдение дополняет [проверки вложенных объектов](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N119-nested-lifetime.md).
