---
type: report
title: "DBreeze.Net8. Смена LinkToValue и актуальность адреса"
description: "№ 4.52, N145 и N165. Замена физической ссылки строки."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N145-row-link.md"
---

# DBreeze.Net8. Смена LinkToValue и актуальность адреса

Исправлено. [Разбор № 4.52](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N145-row-link.md). Переназначение физической ссылки `LTrieRow` сбрасывает загруженное значение, его смещение и длину. Последующее чтение использует новый адрес. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--452-смена-linktovalue-и-актуальность-адреса).
