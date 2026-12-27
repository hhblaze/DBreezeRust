---
type: report
title: "DBreeze.Net8. Чтение DBreezeResources"
description: "№ 4.47, N085 и N086. Обход после записи и ошибки преобразования значений."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N085-resource-cursor.md"
---

# DBreeze.Net8. Чтение DBreezeResources

Исправлено. [Разбор № 4.47](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N085-resource-cursor.md). SelectStartsWith учитывает текущее значение в памяти для сохранённого имени. После записи в дерево обход продолжается строго за последним выданным ключом в том же направлении. Ошибки преобразования в Select, пакетном чтении и SelectStartsWith теперь дают DBreezeException с исходной причиной в InnerException. Снимок на весь обход не создаётся. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--447-чтение-dbreezeresources).
