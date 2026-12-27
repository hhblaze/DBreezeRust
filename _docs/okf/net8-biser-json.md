---
type: report
title: "DBreeze.Net8. Чтение и запись Biser JSON"
description: "№ 5.5 и 5.6, N088–N090, N155 и N156. Границы исторического Biser JSON."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N089-biser-json.md"
---

# DBreeze.Net8. Чтение и запись Biser JSON

[Решение](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N089-biser-json.md). SkipValue учитывает скобки в строках. Пустые контейнеры не выдают фиктивный элемент. Prettify сохраняет пробелы. JsonEncoder перечисляет IEnumerable один раз, а GetJSON показывает последующие добавления и не меняет общие настройки. Декодер распознаёт стандартные escape-последовательности. Включайте AppContext-параметр DBreeze.Biser.Json.EscapeControlCharacters до первого использования только после обновления всех читателей. Старые DLL теряют обратную косую черту в таких последовательностях. По умолчанию запись управляющих символов прежняя, включая ограничение совместимости со строгими читателями JSON. Разбор Guid сохраняет правила CLR.

Сохранить эталон 1.143 при возобновлении порта. Сравнить отдельно прежнюю запись, запись с экранированием, чтение старых данных и повторный GetJSON. [Стенд](workspace.md#чтение-и-запись-biser-json).
