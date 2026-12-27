---
type: report
title: "DBreeze.Net8. HNSW. Вставка, откат и повторная фиксация"
description: Отмена незавершённой записи и повторное использование графа HNSW в исправленной сборке .NET 8.
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N006-vector-cycles.md"
  - id: cases
    resource: "../../tools/oracle/VectorMembers.cs"
---

# HNSW. Вставка, откат и повторная фиксация

[Решение и проверки № 6.13, 6.19, 6.20 и 6.22](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N006-vector-cycles.md). Точки с null, нулевой или несовместимой размерностью отклоняются до изменения графа. Rollback освобождает отменённый граф. Повторный Commit сохраняет новые связи точки входа. Для внешнего ID 4294967295 сохраняется полноценный узел. После ошибки внутри записи выполните Rollback перед продолжением. Повторно передайте параметры таблицы после отката. Ранее повреждённые индексы автоматически не перестраиваются. Формат записей и публичные сигнатуры сохранены.

В каталоге [.artifacts/net8-vector-insert-20261222](../../.artifacts/net8-vector-insert-20261222/audit.py) сохранены независимые ожидания и результаты. Перепроверка готовых данных командами `python -B audit.py results1 quality`, `python -B quality.py`, `python -B neighbors.py`. [Матрица](../../.artifacts/net8-vector-insert-20261222/matrix.py) использует сценарии VectorMembers, VectorProbe и VectorQuality. Для 1.138 отдельно применён [вариант чтения по ID](../../.artifacts/net8-vector-insert-20261222/quality138.py). [Замеры](../../.artifacts/net8-vector-insert-20261222/perf1/raw.tsv) и [контроль](../../.artifacts/net8-vector-insert-20261222/repeat1/raw.tsv) выполнялись последовательно на Windows AMD64.

Эталонные сценарии 1.143 и режим воспроизведения в Rust оставлены без изменений. Для сравнения с исправленной .NET 8 проверяйте граф относительно подтверждённых данных. Не требуйте повторять дефекты 1.143.
