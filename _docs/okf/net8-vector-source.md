---
type: report
title: "DBreeze.Net8. Смена режима хранения координат и размерность запроса HNSW"
description: "Смена представления координат и повторный поиск после ошибки в HNSW."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N113-vector-source.md"
  - id: oracle
    resource: "../../tools/oracle/VectorModes.cs"
  - id: collections
    resource: "../../tools/oracle/VectorMembers.cs"
---

# Смена режима хранения координат и размерность запроса HNSW

[Решение и проверки № 6.21 и 6.14](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N113-vector-source.md). При явной замене ID HNSW удаляет прежние представления координат в той же транзакции. При ошибке поиска очищаются расстояния текущего запроса. Для расчёта нужны непустые векторы одинаковой размерности. Для чтения TurboQuant укажите параметры таблицы с исходным RandomSeed. Старые файлы с несколькими представлениями одного ID требуют проверки по исходным данным. GetItem остаётся приоритетным. Если координат нет, чтение по ID и обход возвращают null для обеих точностей, расчёт расстояния завершается ошибкой. Публичный API и формат сохранены.

Материалы в .artifacts/net8-vector-source-20261222/. Стенд Probe.cs, сравнение четырёх сборок cross.py и cross1.log, записи через старые и новые DLL в frames1.log, проверка размерностей width.py. Для проверки итогового состояния запустить python -B verify.py --published. Для просмотра измерений использовать python -B bench.py perf1 и python -B bench.py repeat1 control. Исходные данные в raw.tsv, calls.txt и hits.txt. Проверка файлов четырёх DLL, результатов чтения и вызовов GetItem выполняется через python -B check-source.py --complete.

Портирование на паузе. Исходная DLL 1.143 остаётся эталоном воспроизведения. При возобновлении сохранить режим старой DLL отдельно от проверок размерности и выбора координат. Инструменты и код Rust в этом блоке не менялись.
