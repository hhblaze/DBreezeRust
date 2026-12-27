---
type: report
title: "DBreeze.Net8. Повтор Dispose у DbReaderWriterLock"
description: "№ 4.51 и N144. Повтор освобождения после отказа."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N144-lock-dispose.md"
---

# DBreeze.Net8. Повтор Dispose у DbReaderWriterLock

Исправлено. [Разбор № 4.51](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N144-lock-dispose.md). Если `Dispose` завершился исключением, повторный вызов снова обращается к внутренней блокировке. Одновременные попытки освобождения выполняются последовательно. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--451-повтор-dispose-у-dbreaderwriterlock).
