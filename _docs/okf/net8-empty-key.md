---
type: report
title: "DBreeze.Net8. Пустой ключ при чтении и обходе"
description: "№ 4.45, N082 и N111. Ключ нулевой длины и начальная граница."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N082-empty-key.md"
---

# DBreeze.Net8. Пустой ключ при чтении и обходе

Исправлено. [Разбор № 4.45](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N082-empty-key.md). DBreeze.Net8 возвращает пустой массив при ленивом чтении пустого ключа с полным заголовком в конце файла. `StartFrom` и `SkipFrom` принимают пустой массив как начальную границу. Для `SkipFrom` граница исключается до применения пропуска. Пустой префикс даёт пустой результат, а граница `null` сохраняет отложенный отказ. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--445-пустой-ключ-при-чтении-и-обходе).
