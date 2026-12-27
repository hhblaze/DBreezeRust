---
type: report
title: "DBreeze.Net8. Имя файла StorageLayer"
description: "№ 4.46 и N084. Имя файла и режим Backup при открытии."
sources:
  - id: decision
    resource: "../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N084-storage-name.md"
---

# DBreeze.Net8. Имя файла StorageLayer

Исправлено. [Разбор № 4.46](../../../DBreeze/Documentation/LLM/okf/net8-audit/findings/N084-storage-name.md). На DISK и RemoteInstance прямой StorageLayer принимает текстовое имя файла при выключенном Backup. С активным Backup проверка имени происходит до открытия. Старым DLL для прямого чтения требуется числовое имя. [Измерения](../../../DBreeze/Documentation/LLM/okf/net8-audit/measurements.md#21-декабря-2026-года--446-имя-файла-storagelayer).
