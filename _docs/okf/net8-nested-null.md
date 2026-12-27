---
type: report
title: "DBreeze.Net8. Проверка ключа до открытия вложенной таблицы"
description: "№ 4.40 и N060. Ранний отказ для недопустимого ключа вложенной записи."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N060-nested-write-key.md"
---

# DBreeze.Net8. Проверка ключа до открытия вложенной таблицы

Исправлено. [Разбор № 4.40](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N060-nested-write-key.md). Преобразованный ключ проверяется до получения писателя и поиска родителя. Отклоняются `null` и ключи длиннее 65 535 байтов. Ошибки `KEY_CANT_BE_NULL` и `KEY_IS_TOO_LONG` сохраняют прежние правки в черновике. Для чтения с ключом `null` возвращается отсутствующая вложенная таблица. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--440-проверка-ключа-до-открытия-вложенной-таблицы).
