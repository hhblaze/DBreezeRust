---
type: report
title: "DBreeze.Net8. Граничные даты Biser"
description: "№ 5.2, N040, N092, N157. Двоичные даты, JSON и часовые пояса."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N040-biser-dates.md"
---

# DBreeze.Net8. Граничные даты Biser

Исправлено. [Разбор № 5.2](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N040-biser-dates.md). Biser читает прежние предельные значения JSAdd и числовые даты до 1970 года. На границах ISO момент больше не переносится на другой час того же дня. В JSON Default и EpochTime дробная часть миллисекунды отбрасывается целочисленно. У отдельных дат это меняет результат повторного кодирования на одну миллисекунду. Для обмена до 1970 года со старыми DLL используйте ISO с UTC. При явном смещении на границе календаря возможен результат UTC вместо Local или FormatException, если оба представления невозможны. Формат файлов и обычный двоичный Add(DateTime) сохранены. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--52-граничные-даты-biser).

Не менять эталон 1.143 при проверке Rust. При возобновлении порта раздельно проверить js-fields, json-reads и json-writes старой и исправленной DLL. Данные и формат Rust в этом изменении не затрагивались.
