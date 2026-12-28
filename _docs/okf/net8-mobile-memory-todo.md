---
type: follow-up
title: "DBreeze .NET mobile memory review"
description: "Evaluate memory use on Android and iOS before deciding whether DBreeze needs optional cache budgets or a way to release idle memory."
sources:
  - id: baseline
    resource: "porting-handoff-1.149.md"
  - id: principles
    resource: "engine-principles.md"
  - id: views
    resource: "../../../DBreeze/DBreeze.Net8/Storage/CommittedReadDiagnostics.cs"
  - id: idle
    resource: "../../../DBreeze/DBreeze.Net8/Engine/Scheme.cs"
  - id: nodes
    resource: "../../../DBreeze/DBreeze.Net8/LianaTrie/CommittedReadNodeCache.cs"
  - id: branches
    resource: "../../../DBreeze/DBreeze.Net8/LianaTrie/LTrieRootNode.Branches.cs"
  - id: sorter
    resource: "../../../DBreeze/DBreeze.Net8/Transactions/RandomKeySorter.cs"
  - id: android
    resource: "https://developer.android.com/topic/performance/memory/guide/concepts"
  - id: ios
    resource: "https://developer.apple.com/documentation/xcode/identifying-high-memory-use-with-jetsam-event-reports"
---

# TODO — DBreeze .NET memory on mobile devices

**Open for investigation.** Start with Android and iOS phones already running DBreeze. Assess constrained IoT devices separately. No release is assigned. Keep the current defaults while collecting evidence.

## What to verify

- [ ] Record the device, RAM, OS, runtime, selected NuGet asset and published application settings. Test the [1.149.2026.1227 baseline](porting-handoff-1.149.md) on physical devices, including low-memory models. Identify older mobile targets that use a different storage implementation.
- [ ] Prioritize transactions with 1, 10 and 100 operations. Compare dispersed reads, range scans, streaming versus retaining values, large imports, multiple engines and concurrent writers. Include explicit `RandomKeySorter.Flush(tableName)`, WABI indexing and vector workloads where used.
- [ ] Measure managed allocations, retained heap, resident file pages, private memory, GC pauses and operation latency separately. Observe idle release after transaction disposal, backgrounding, memory pressure and resume. Check Android low-memory kills and iOS jetsam reports.
- [ ] Compare default read mapping with a smaller shared `DBreeze.MappedReadBudgetBytes` and with mapping disabled. The 256 GiB per configuration covers virtual file ranges. It does not bound physical RAM. Do not infer a suitable mobile budget from total device RAM alone.
- [ ] Evaluate an opt-in `MemoryProfile.Mobile` and a possible `engine.TrimMemory()` for releasing unused resources on memory warnings. These are proposals, not APIs in 1.149. Test active readers, pending writes, Commit, Rollback and recovery during memory pressure. Check the cost of reopening tables.

## Starting points for experiments

| Resource | Current | Mobile trial | Later IoT trial |
|---|---:|---:|---:|
| Read nodes per table | 8 MiB | 2 MiB | 512 KiB |
| Read nodes per configuration | 64 MiB | 16 MiB | 4 MiB |
| Detached branches per transaction | 16 MiB | 4 MiB | 1 MiB |
| WABI query block | 2 MiB | 512 KiB | 128 KiB |
| TurboQuant matrix cache per precision | 64 MiB | 8 MiB | 2 MiB |
| Idle disk tables | 8 | 4 | 1 |

These are independent budgets, not upfront allocations. The trial values are hypotheses.

## Evidence and decision

The Linux x64 WSL control used the signed net8.0 release, a 69.54 MiB table and three processes per setting. The mapped database pages resident in the process rose from about 1 MiB after ten reads to 69.55 MiB after 25,000 dispersed reads. With the engine still open, the user table mapping was gone 1.25 seconds after transaction disposal. A full scan took 160 ms by default, 356 ms with a 32 MiB cap and 483 ms with mapping disabled. Retaining all values in a list left about 77 MiB more process RSS after disposal than streaming them. These measurements do not establish phone behavior.

Close this item with device results and a recommendation to retain the current behavior or introduce a measured opt-in policy. Preserve existing application behavior, file compatibility and transaction guarantees. Report any latency or battery cost alongside the memory savings.
