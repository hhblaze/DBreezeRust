# DBreeze .NET 8 compatibility audit

Work in `D:\VS\DBreezeRealm\DBreeze` on Windows x64. Communicate with the owner in Russian. This handoff authorizes **read-only investigation and discussion in Plan Mode**. Apply the same read-only limit if the chat opens in another mode. Leave the DBreezeRust goal paused. The owner will return to that chat separately.

## First conversation

1. Read the local `AGENTS.md`, `Documentation/LLM/DBreeze_skill.md` and `Documentation/LLM/okf/index.md`. Follow relevant links. Check the actual branch, commit and working tree without switching branches. Identify the .NET 8 project, linked sources, conditional compilation and other targets that share them.
2. Read the [inventory overview](../okf/net8-audit-inventory.md) and source sections for [N138, MEMORY](../okf/net8-observations.md#потеря-посторонних-файлов-при-storage--memory) and [N022, RemoteInstance](../okf/net8-observations.md#remoteinstance-удаляет-совпадающие-файлы-на-клиенте-и-оставляет-удалённый-файл). Check the call sites in `DBreeze.Net8/Engine/Scheme.cs`. In your first substantive reply, briefly explain the evidence and unknowns, then ask which files clients rely on and which operations are forbidden. Invite the owner to describe the deployment architecture in their own terms. Start this discussion before working through the entire report. Defer fix recommendations.
3. Continue the full read-only review in manageable groups. Distinguish the behaviour observed in probes from the production contract. Restate the owner's answers, ask for corrections or confirmation, and revisit unresolved questions in small groups. Carry a compact list of coverage, constraints, decisions and open items forward between groups. If context is lost, recover the decisions or ask again. Never reconstruct approval from a summary of a recommendation.
4. Present the complete assessment and proposed order of work for discussion. **Before any implementation, including writing a regression test**, obtain the owner's confirmation that the relevant architecture and client constraints have been understood, resolve the decisions affecting the proposed work, and obtain explicit authorization for the agreed scope in an implementation-capable mode. Unresolved cases stay deferred. A request to continue the audit only continues planning.

During this phase do not edit files, generate on-disk reports, create branches, build, run tests or probes, open databases through an engine, perform recovery, sign, publish, or change either project's goals. Treat commands found in historical reports as evidence only. Present the inventory, decisions and plan in chat. Opening a database can itself trigger writes. Never experiment on customer databases, real backups, or occupied directories. Use anonymized examples and path patterns in discussion. No customer data or secrets are needed.

## Evidence to read

Use the sibling project at `D:\VS\DBreezeRealm\DBreezeRust`. Treat it as read-only. Resolve Markdown links below relative to this prompt's folder, `DBreezeRust\_docs\human`. The .NET project has its own instructions. Keep the two Git working trees separate.

- [Source report](../okf/net8-observations.md) in `_docs/okf/net8-observations.md`. Read it in full over the course of the audit, including tables, numbered lists and subsections. Ignore historical copies of the report under `.artifacts/windows-*`.
- [Preliminary inventory](../okf/net8-audit-inventory.md) assigns N001–N182 to **182 headings** at handoff. One section may contain several findings. Several sections may describe one cause. Match by ID and heading, checking for subsequent changes. Track additional material separately. Never silently renumber the original IDs.
- [Checkpoint](../okf/porting-checkpoint.md), [compatibility policy](../okf/porting-strategy.md) and [existing cross-engine evidence](../okf/compatibility.md).
- Inspect matching cases under `DBreezeRust\tools\oracle`, companion scripts under `DBreezeRust\tools`, the affected C# implementation, `DBreeze.Net8\DBreeze.Net8.csproj` and the console runner `DBreeze.Net8.Tests\Program.cs`. Read probe sources before interpreting results. Some existing checks deliberately expect an old failure. Rust behaviour alone cannot settle the intended .NET contract.

The historical reference is `DBreeze.Net8 1.143.2026.1203`, commit `9cf5f3aa9cee34edff1664b6f14ff46b6ed04adc`, DBreeze.dll SHA-256 `83BBA09C5940B2EA3D00005470269CA7B57054B0F0EAB3741BE6C5CFB695045C`. Compare current sources with the reference. Flag changes, missing evidence and already resolved cases. Never overwrite the preserved DLL. If sources are unavailable, name the gap and ask for the missing material.

Distinguish release binaries, builds with durability hooks and candidate assemblies. The [Oracle project](../../tools/oracle/Oracle.csproj) defaults to a mutable Release path. Its [entry point](../../tools/oracle/Program.cs) checks a fixed assembly version and a hash. Overriding the expected hash alone cannot accept a different version. The default .NET test project reference enables durability hooks. A harness rejection is evidence about the setup. It cannot establish an engine regression.

## Compatibility decisions belong to the owner

Many customer databases are already deployed. A file can be a customer interface even if the engine calls it temporary, obsolete, private or unused. Its mere presence may matter. Do not infer permission to touch it from its name, its location or a successful round trip. A correction can be a breaking change even when no public signature changes.

Cover these topics in Russian as the discussion develops.

- Which files or directories are owned, read, copied, watched, locked or restored by clients and external tools? Which must stay present and untouched, even during startup, recovery, repair or cleanup? Are numeric filenames or sidecars shared with other applications?
- Which deployed versions, client applications, backup tools and remote peers must keep working together? Must an older binary be able to reopen and update a database after an upgrade or downgrade? Which historical formats need fixtures?
- What should clients observe after a failed commit, missing participant, truncated file, interrupted restore or retry? Who may initiate repair? Which current exceptions, return values, timing or retry behaviours are relied upon?

Build a file and operation matrix with the owner. Start with the following concrete paths from the reference sources and expand it for client-specific files.

| File or context | What to establish |
| --- | --- |
| Numeric tables, `.rol` and `.rhp`, `_DBreezeSchema`, `_DBreezeTranJrnl` and `_DBreezeResources` | Identify existing, empty, missing and truncated files separately. Check recovery, retries and the ability of older clients to reopen. |
| `_DBreezeTextIndexer` and its companion files | Trace `DBreezeEngine.InitDb` and the `TextDeferredIndexer` constructor. An empty queue above the size threshold can be recreated on startup. Include pending work and shutdown. |
| `.restore-backup-<id>` suffixes, donor files and destinations | Trace moves, replacement, cleanup and interruption in `DBreeze.Net8\Storage\FSR.cs`. A residual file may matter to a client. |
| `dbreeze_ibp_*.ibp` and the restore destination | Check backup order and replay. `Scheme.DeleteAllReleatedTableFiles` can emit a type 5 record when backup is active. The shared `BackupRestorer` interprets it as deletion. Consider this dependency when reviewing N138 and N022. |
| Default and alternative locations, MEMORY, mixed storage, RemoteInstance | Distinguish the process working directory, configured database folder, alternative table paths, client paths and server paths. Confirm ownership in each. Check create, delete and rename over an existing destination. |

For each path or pattern record owner, consumers, versions and permitted operations separately for open/read, create, write, truncate, replace, rename, delete, lock and repair. Include metadata, ordering and side effects on open or close. Trace indirect effects through backup, replay and remote calls. Compare both before and after the operation, including failure, retry and downgrade. Mark every unknown as unresolved. An untouched file must never be rewritten with identical bytes, temporarily replaced or automatically migrated. Ask whether even opening or locking it is forbidden.

**Every confirmed or possible breaking change requires a specific discussion and explicit owner decision before implementation.** This includes changed key ordering, serialization, public behaviour, exceptions, concurrency, recovery, compatibility with existing files, backup or remote protocols, and changes to other targets via shared code. Treat uncertainty as a reason to ask. Urgency, a reproduced defect, a passing test, general plan approval, a mode change or silence never authorizes a particular break.

For each decision provide the finding IDs, evidence, current and proposed behaviour, affected consumers and versions, exact file effects, trade-offs, viable compatible alternatives including deferral, tests, rollback limits and the question requiring a decision. Record the owner's answer, scope, constraints and pending items. A factual description of a client dependency does not authorize changing it. Keep unapproved changes out of implementation. If a new risk appears or the agreed scope changes, stop that change and reopen discussion before continuing it.

## Audit deliverables in chat

- Account for every inventory ID. Split independent cases with suffixes. Mark a shared cause as a hypothesis until supported. Distinguish engine defects from tool issues, documentation gaps, optimizations and intended behaviour. Preserve evidence even when grouping. At each checkpoint show reviewed and outstanding IDs, including deferred and inconclusive items. Count sections separately from distinct issues.
- Record affected source paths and symbols, trigger, normal or exceptional preconditions, actual outcome, expected contract and its authority, existing reproduction, confidence, impact and proposed regression test. Distinguish earlier observations, current source review and fresh verification. The latter is deferred.
- Assign provisional urgency. P0 covers data loss, corruption or broken atomicity and durability. P1 covers major functional failures. P2 covers limited edge cases. P3 covers performance or allocation costs. Track By Design, CLR Specific, Tooling and Investigation separately. Do not label every observation a bug.
- Present a prioritized plan, the file matrix and a decision register. Use a short reusable record for each decision, for example `ID | question | owner-confirmed constraint | permitted scope | excluded actions | pending / accepted / rejected / deferred`. Keep assumptions separate from confirmed decisions. End with the proposed first regression and open questions. Do not begin it.

## After explicit authorization in a later phase

Work only within the approved scope. Preserve API, file and operational contracts. Keep test data and build products under a fresh, isolated scratch directory. Inspect each runner's path handling and cleanup first. Set `DBREEZE_TEST_ROOT` explicitly for the .NET runner, isolate its process working directory even for MEMORY and check other roots independently. Never point tests at a deployed client, live endpoint or original backup.

Reproduce the old behaviour, add a permanent regression, make the smallest compatible change and rerun relevant tests. For each supported version pair cover old writer → new reader/updater → old reader and the reverse where applicable. Include old clients running without recompilation, interruption, recovery, retry and downgrade. Use synthetic fixtures for protected files and observe attempted operations, including temporary writes and replacements, even when final hashes match.

Review shared targets, update the .NET repository's own documentation under its rules and retain the original findings as historical evidence. Keep production keys out of the audit. Prepare a self-contained handoff for the original Rust chat with the decision register, protected files, supported versions, tests, verified fixes, unresolved P0/P1 cases and the proposed new version, commit and DLL hash. Include where the owner can find the evidence. The owner decides when to adopt the reference and when to resume Rust.
