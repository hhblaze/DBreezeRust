---
type: report
title: "DBreeze.Net8. Диапазон удалённого чтения и длины файлов"
description: "№ 4.44 и N079. Проверка результата чтения и свойств удалённого файла."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N079-remote-read.md"
---

# DBreeze.Net8. Диапазон удалённого чтения и длины файлов

Исправлено. [Разбор № 4.44](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N079-remote-read.md). RemoteInstance проверяет, что фактически прочитанные байты укладываются в запрос и не выводят позицию за диапазон Int64. Длины файлов проверяются до обновления свойств клиента. Сохраняются частичное чтение, пустой результат за концом файла и действующие правила неподтверждённых операций. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--444-диапазон-удалённого-чтения-и-длины-файлов).
