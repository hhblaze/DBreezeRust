---
type: report
title: "DBreeze.Net8. Пробелы и даты в DbXML"
description: "№ 5.1, N039 и N112. Пробельный текст, даты и время при обмене XML."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N039-dbxml.md"
---

# DBreeze.Net8. Пробелы и даты в DbXML

Исправлено. [Разбор № 5.1](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N039-dbxml.md). DbXML сохраняет пробельный текст. Корневые DateOnly и TimeOnly, одномерные массивы и List этих типов с обычными и nullable-элементами сохраняют дату и время. Содержимое XML для этих значений и кодирование переводов строк изменились. Старые пустые теги не содержат исходной даты. Перед записью дат обновите все читатели. Старые DLL читают новые даты как минимальные. Для полей пользовательских классов см. № 5.1.1. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--51-пробелы-и-даты-в-dbxml).
