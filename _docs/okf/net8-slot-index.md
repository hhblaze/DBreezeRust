---
type: report
title: "DBreeze.Net8. Диапазон номеров вложенных таблиц"
description: "№ 4.55 и N078. Проверка полного слота родительского значения."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N078-nested-slot-index.md"
---

# DBreeze.Net8. Диапазон номеров вложенных таблиц

Исправлено. [Разбор № 4.55](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N078-nested-slot-index.md). Конец 64-байтового слота должен помещаться в представимой длине родительского значения. Допустимы номера от 0 до 33 554 430 включительно. Запись вне диапазона отклоняется с `ArgumentOutOfRangeException` для `tableIndex`, чтение возвращает отсутствующую вложенную таблицу. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--455-диапазон-номеров-вложенных-таблиц).
