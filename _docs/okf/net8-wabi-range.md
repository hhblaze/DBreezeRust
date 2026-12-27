---
type: report
title: "DBreeze.Net8. Диапазоны документов, условия и лимит слов WABI"
description: "Проверка внешних границ, составных фильтров и ограниченной выдачи WABI."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N052-wabi-range.md"
  - id: oracle
    resource: "../../tools/oracle/QueryBlocks.cs"
---

# Диапазоны документов, условия и лимит слов WABI

[Решение и проверки № 6.6 и 6.9](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N052-wabi-range.md). № 6.6. GetDocumentIDs учитывает текущие границы внешних ключей при каждом перечислении и сохраняет порядок добавления документов. Составное непустое условие применяется и при ignoreOnEmptyParameters. № 6.9. Сохранено действие NoisyQuantity на число слов в порядке словаря. При SearchCriteriaIsNoisy повторите поиск на новом TextSearchTable с большим лимитом, если нужна полная выдача. API и формат файлов сохранены.

В .artifacts/net8-wabi-range2-20261222 сверены old2, fixed2, cross2.log, proof1.log, perf1/raw.tsv и repeat1/raw.tsv. Для 1.138 общий QueryBlocks прекращает работу при null в перечислении слов. В отдельных дисковых сценариях его поздние границы могли вызывать NullReferenceException. После № 6.6 сравнение с 1.143 меняет 28 строк late и 40 join из 1 502 наблюдений. Ограничение префикса по порядку словаря осталось прежним.

Портирование на паузе. Исходная DLL 1.143 остаётся эталоном воспроизведения. При возобновлении сохранить режим старой DLL отдельно от исправленного выбора документов WABI. Инструменты и код Rust в этом блоке не менялись.
