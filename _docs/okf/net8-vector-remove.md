---
type: report
title: "DBreeze.Net8. Удаление векторов и видимость изменений HNSW"
description: "Проверки повторной записи и видимости при работе с графами в старых и исправленных файлах."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N004-vector-remove.md"
  - id: oracle
    resource: "../../tools/oracle/VectorMembers.cs"
  - id: parallel
    resource: "../../tools/oracle/VectorScheduling.cs"
---

# Удаление векторов и видимость изменений HNSW

[Решение и проверки № 6.11 и 6.18](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N004-vector-remove.md). HNSW проверяет принадлежность узла внешнему ID при чтении, удалении и замене. Параллельный поиск и обновление связей видят изменения своей транзакции. Удалённые соседи больше не возвращаются при последующей замене. Несогласованный адрес в старом индексе вызывает InvalidDataException. После ошибки изменения графа требуется Rollback. Автоматического восстановления повреждённых данных нет. Формат файлов и публичный API сохранены.

Windows AMD64, 22 декабря 2026 года. Стенды, журналы и патч расположены в `.artifacts/net8-vector-remove-20261222/`. Текущая DLL находится в `final/release/lib`, первая промежуточная сборка в `repo/release/lib` воспроизводит N038. Контрольные журналы `before-worker2.log`, `worker3.log`, `workers1.log`–`workers4.log`, `io3.log`, `matrix2`, `matrix1`, `matrix138`, `reference.log`. В исходных сценариях Oracle для сравнения с рабочей DLL добавлен перехват ожидаемого отказа Commit и повторных обращений до отката. На исходной 1.143 выполнена `./tools/vector.ps1 -RemovalsOnly`, исторические отклонения воспроизведены. Прошли 79 проверок hnsw и 3 проверки vector::removal. Отчёт о скорости и памяти доступен в [измерениях](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md).

Портирование на паузе. Исходная DLL 1.143 остаётся эталоном воспроизведения. При возобновлении проверить соответствие внешнего ID узлу, различие отсутствующего ID и неверного адреса, видимость скрытых узлов при обновлении связей после удаления. Код Rust в этом блоке не менялся.
