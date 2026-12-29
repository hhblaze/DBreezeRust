---
type: report
title: Rust random insertion on Windows x64, 0.117.0 and the working tree
description: Alternating tests separate single-transaction insertion costs, commit latency and sensitivity to background CPU activity.
sources:
  - id: report
    resource: "../benchmarks/windows-random-insert-ab-0.117.0-2026-12-29.md"
  - id: samples
    resource: "../benchmarks/windows-random-insert-ab-0.117.0-2026-12-29-trials.csv"
  - id: suite
    resource: "../benchmarks/windows-random-insert-ab-0.117.0-2026-12-29-classic.csv"
  - id: builds
    resource: "../benchmarks/windows-random-insert-ab-0.117.0-2026-12-29-builds.json"
  - id: driver
    resource: "../../tools/insert-check/random_ab.rs"
  - id: controller
    resource: "../../tools/insert-check/random_ab.py"
  - id: classic
    resource: "../../tools/insert-check/random_suite.py"
  - id: changes
    resource: "../../src/transactions.rs"
  - id: trie
    resource: "../../src/disk_trie.rs"
---

# Rust random bulk insertion

29 December 2026. The earlier reports differed by 15.0% in throughput. In one session the unrestricted isolated comparison gave −0.67% from median times across 24 pairs. The pre-start CPU check gave +1.51% across 20 pairs. Six pairs of full classic processes gave −9.87% with substantial differences in outside CPU activity. The release arm was rebuilt from the published crate. The historical Windows library was unavailable and the rebuilt library had a different hash. The current library and original suite executable matched the 28 December repeat.

The evidence supports sensitivity to operating conditions. It does not isolate a code regression. The original measurements have no host CPU counter for this interval. See the [full report, chart and raw trials](../benchmarks/windows-random-insert-ab-0.117.0-2026-12-29.md).

For future comparisons, alternate the order of the builds, preserve every result and record time in the insert loop and commit separately. For batch imports with unique keys and flexible order, consider sorting key/reference pairs outside the engine. With sorting included, the median fell from 731.11 to 422.74 ms and process peak private commit increased by about 18.8 MiB. Keep writes in caller order if intermediate results, address order or repeated-key semantics matter. No engine implementation or format was changed.
