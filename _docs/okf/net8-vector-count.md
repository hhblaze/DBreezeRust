---
type: report
title: "DBreeze.Net8. Общие счётчики корзин HNSW"
description: "Счётчики HNSW в одной таблице при разных типах векторных вызовов."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N003-vector-count.md"
  - id: oracle
    resource: "../../tools/oracle/VectorMembers.cs"
---

# Общие счётчики корзин HNSW

[Решение и проверки № 6.10](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N003-vector-count.md). У одной таблицы HNSW один набор счётчиков и отметок удаления. VectorsCount и VectorsRemove через float[] и double[] видят одни изменения. Подсчёт проходит по корзинам без параллельных задач. После непустой вставки обращение к координатам другой точности в том же объекте транзакции вызывает InvalidOperationException до изменения графа. Смена типа при активном обходе также отклоняется. Commit сохраняет привязку, Rollback снимает её. Существующие ошибочные счётчики не пересчитываются автоматически. Публичный API и файлы совместимы.

Стенд в .artifacts/net8-vector-count-20261222. Пример N003 в Count.cs и Reopen.cs, варианты из VectorMembers в Cycles.cs и cross-count.py. Восемь таблиц для каждой пары писателя и читателя и результаты Lifetimes и RemovalChain находятся в matrix1.log и каталоге matrix1. После публикации проверить python -B verify.py --published и python -B check-count.py --complete. Для просмотра измерений использовать python -B bench.py perf1 и python -B bench.py repeat1 control.

Портирование на паузе. Исходная DLL 1.143 остаётся эталоном воспроизведения. При возобновлении сохранить режим старой DLL отдельно от общего состояния счётчиков внутри таблицы. Инструменты и код Rust в этом блоке не менялись.
