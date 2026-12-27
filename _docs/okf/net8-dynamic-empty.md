---
type: report
title: "DBreeze.Net8. Запись пустого массива поверх блока данных"
description: "№ 4.48 и N117. Логическая длина блока и сохранение резерва."
sources:
  - id: observation
    resource: "net8-observations.md#запись-пустого-массива-поверх-блока-данных-зависит-от-носителя"
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N117-dynamic-empty-block.md"
---

# DBreeze.Net8. Запись пустого массива поверх блока данных

Исправлено. [Разбор № 4.48](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N117-dynamic-empty-block.md). Пустой массив задаёт логическую длину ноль. При повторном использовании резерва сохраняются адрес и ёмкость блока. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--448-запись-пустого-массива-поверх-блока-данных).
