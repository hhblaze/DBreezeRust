---
type: report
title: "DBreeze.Net8. Повтор ID и мягкое удаление в HNSW"
description: "Повтор внешнего ID, мягкое удаление и повторная вставка в HNSW."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N010-vector-ids.md"
  - id: oracle
    resource: "../../tools/oracle/VectorProbe.cs"
  - id: collections
    resource: "../../tools/oracle/VectorMembers.cs"
---

# Повтор ID и мягкое удаление в HNSW

[Решение и проверки № 6.15 и 6.16](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N010-vector-ids.md). В одном VectorsInsert последнее вхождение внешнего ID определяет координаты и позицию в списке вставки. Поиск проходит через мягко удалённые вершины, оставляя места в выдаче доступным ID. Проверяются все входные массивы. Пропущенные ранние вхождения не нормализуются. При ignoreDeleted=false удалённый ID доступен до замены, после замены возвращается только текущий узел. Ранее записанные дубли автоматически не исправляются. Такие графы следует перестроить из исходных векторов. Формат и публичные сигнатуры сохранены.

В .artifacts/net8-vector-ids-20261222 сохранены Probe.cs, Lookup.cs, Entry.cs, Repeats.cs и Bench.cs. Проверка состояния выполняется командами python -B verify.py --published и python -B check-vectors.py. Для просмотра замеров выполнить python -B bench.py perf1 и python -B bench.py repeat1 control. Исходные данные находятся в raw.tsv и hits.txt. Сценарии использовали отдельные базы. В копии VectorProbe результаты повторов сверены с исторической DLL и списком без повторов, а требования к корректным результатам разделены по версиям.

Портирование на паузе. Исходная DLL 1.143 остаётся эталоном воспроизведения. При возобновлении сохранить режим старой DLL отдельно от правил повторной вставки и поиска по живым ID. Инструменты и код Rust в этом блоке не менялись.
