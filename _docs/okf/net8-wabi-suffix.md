---
type: report
title: "DBreeze.Net8. Удаление слов WABI на границе пары UTF-16"
description: "Сопоставление введённых слов WABI с ключами, прочитанными из UTF-8."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N102-wabi-suffix.md"
  - id: oracle
    resource: "../../tools/oracle/SearchProbe.cs"
---

# Удаление слов WABI на границе пары UTF-16

[Решение и проверки № 6.7](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N102-wabi-suffix.md). TextRemove удаляет слово с непарным суррогатом по исходной строке. TextInsert и TextAppend сравнивают слова в том же виде, в каком WABI читает их из UTF-8. Целые пары UTF-16 сохраняются. Непарная половина в слове, части слова или суффиксе эквивалентна U+FFFD. Правила разбиения по длине, публичный API и формат файлов сохранены.

В .artifacts/net8-wabi-suffix-20261222 сверить Probe.cs и probe.log, 48 цепочек cross1.log, сравнения hist1, hist2, hist3, скорость и память в perf1/raw.tsv и repeat1/raw.tsv. Для 1.138 адаптированы имена полей ожидания фонового обработчика только в локальной копии SearchProbe.cs. При записи обновлённой DLL в units после удаления в документах 1, 3 и 14 слов нет. В suffix результат marker равен 12, 8, 6, 4, 2.

После возобновления порта Rust сверка с 1.144 и исходной 1.143 выполняется раздельно. См. [результаты по № 6.7](porting-results-1.144.md#повторные-правки-wabi), включая сравнение сохранённых слов и ссылок.
