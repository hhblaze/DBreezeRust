param([switch]$Release,[switch]$WithHistory,[switch]$TableMaintenanceOnly)
if($TableMaintenanceOnly -and ($Release -or $WithHistory)){
    throw 'Use -TableMaintenanceOnly by itself with the current reference.'
}
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
$head=git -C ../DBreeze rev-parse HEAD
if($LASTEXITCODE){throw 'Cannot read the reference revision'}
$before=git -C ../DBreeze status --porcelain=v1 -uall
if($LASTEXITCODE){throw 'Reference status failed'}
function Test-TableMaintenance {
    & ./tools/vector-ownership.ps1
    & ./tools/vector.ps1 -DraftClearOnly
    & ./tools/queue-names.ps1
    & ./tools/search.ps1 -DraftClearOnly
    & ./tools/restore-guard.ps1 -All
    Write-Output 'PASS Windows table maintenance: HNSW ownership and clear, WABI queue and edits, restore admission, retry, blocks, overwrite policy, clean commits and repeated transfers'
}
try {
    if($TableMaintenanceOnly){
        Test-TableMaintenance
        return
    }
    & ./tools/build-oracle.ps1 -Reference 1.149
    python -B tools/test_audit_144.py
    if($LASTEXITCODE){throw 'Windows audit ledger regression'}
    python -B tools/test_api_evidence.py
    if($LASTEXITCODE){throw 'API evidence regression'}
    python -B tools/test_type_contracts.py
    if($LASTEXITCODE){throw 'Public type regression'}
    python -B tools/test_status.py
    if($LASTEXITCODE){throw 'Progress report regression'}
    python -B tools/test_workload.py
    if($LASTEXITCODE){throw 'Workload reporting regression'}
    cargo fmt --check
    if($LASTEXITCODE){throw 'Formatting failed'}
    $sources=Get-ChildItem -LiteralPath tools -File -Filter '*.rs' | ForEach-Object {$_.FullName}
    rustfmt --edition 2024 --check @sources
    if($LASTEXITCODE){throw 'Tool formatting failed'}
    cargo test --locked --offline --all-features
    if($LASTEXITCODE){throw 'Integration tests failed'}
    cargo clippy --locked --offline --all-targets -- -D warnings
    if($LASTEXITCODE){throw 'Clippy failed'}
    Test-TableMaintenance
    & ./tools/audit-144.ps1 -WithHistory:$WithHistory
    & ./tools/interop.ps1
    # The historical journal checks own their archived hook dependency.
    & ./tools/journal-routes.ps1
    & ./tools/commander.ps1
    $accessors=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll accessors
    if($LASTEXITCODE -or ($accessors -join "`n") -cne ((Get-Content tests/accessors.txt) -join "`n")){throw 'Property, link or event behavior differs'}
    $ordinal=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll ordinal
    if($LASTEXITCODE -or ($ordinal -join "`n") -cne ((Get-Content tests/ordinal.txt) -join "`n")){throw 'OrdinalIgnoreCase classes differ'}
    & ./tools/remote-failures.ps1 -UseExistingOracle
    & ./tools/queries.ps1
    & ./tools/transactions.ps1
    & ./tools/biser.ps1
    & ./tools/utilities.ps1 -HnswOnly
    & ./tools/sync.ps1
    & ./tools/brotli.ps1
    & ./tools/bytes.ps1
    & ./tools/objects.ps1
    & ./tools/paired-crash.ps1 -Scenario objects -Prepared
    & ./tools/paired-crash.ps1 -Scenario clean -Prepared
    & ./tools/paired-crash.ps1 -Scenario partial -Prepared
    & ./tools/nested-crash.ps1 -Prepared
    & ./tools/storage.ps1
    & ./tools/trie.ps1
    & ./tools/journal.ps1
    & ./tools/scheme.ps1
    & ./tools/collections.ps1
    & ./tools/nested.ps1
    & ./tools/writer-flushes.ps1 -UseExistingHooks
    & ./tools/raw-nested.ps1 -WithHistory:$WithHistory
    & ./tools/search.ps1 -HandoffOnly
    & ./tools/search.ps1 -UseExistingHooks
    & ./tools/tree.ps1
    & ./tools/vector.ps1
    & ./tools/paired-crash.ps1 -Scenario vector -Prepared
    $cases=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll vector-quality cases
    if($LASTEXITCODE -or ($cases -join "`n") -cne ((Get-Content tests/vector-cases.txt) -join "`n")){throw 'TurboQuant bytes or tie ordering differ from .NET'}
    & ./tools/vector-quality.ps1 -Quick -UseExistingOracle
    & ./tools/wrappers.ps1
    & ./tools/backup.ps1
    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll memory-files
    if($LASTEXITCODE){throw 'Table placement or MEMORY file isolation failed'}
    $lifecycle=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll lifecycle
    if($LASTEXITCODE -or ($lifecycle -join "`n") -cne ((Get-Content tests/lifecycle.txt) -join "`n")){throw 'Lifecycle output differs'}
    $values=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll copies values
    $expected=Get-Content tests/copy-145.txt | Select-Object -Skip 4
    if($LASTEXITCODE -or $values.Count -ne 7 -or ($values -join "`n") -cne ($expected -join "`n")){throw 'Bloom delegate or object conversion differs'}
    $errors=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll errors
    if($LASTEXITCODE -or ($errors -join "`n") -cne ((Get-Content tests/errors.txt) -join "`n")){throw 'Exception factory output differs'}
    & ./tools/resources.ps1
    & ./tools/original-probes.ps1
    rustdoc --edition 2024 --test _docs/DBreezeRust_skill.md --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps
    if($LASTEXITCODE){throw 'Skill examples failed'}
    $codecs=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll codecs
    if($LASTEXITCODE -or (Compare-Object -CaseSensitive (Get-Content tests/codec-vectors.txt) $codecs)){throw 'Codec fixtures differ'}
    $scalars=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll scalars
    if($LASTEXITCODE -or ($scalars -join "`n") -cne ((Get-Content tests/scalar-vectors.txt) -join "`n")){throw 'Scalar fixtures differ'}
    python -u tools/api.py --mapped
    if($LASTEXITCODE){throw 'API inventory failed'}
    python tools/api.py --summary
    if($LASTEXITCODE){throw 'API summary failed'}
    python tools/sign.py test
    if($LASTEXITCODE){throw 'Signing self-test failed'}
    if($Release){
        python tools/sign.py verify
        if($LASTEXITCODE){throw 'Release verification failed'}
        python tools/check-package.py
        if($LASTEXITCODE){throw 'Release contents differ from the working tree'}
    }
} finally {
    $after=git -C ../DBreeze status --porcelain=v1 -uall
    if($LASTEXITCODE -or ($after -join "`n") -cne ($before -join "`n")){throw 'Reference repository status changed'}
    $finalHead=git -C ../DBreeze rev-parse HEAD
    if ($LASTEXITCODE -or $head -ne $finalHead) {throw 'Reference repository revision changed during verification'}
}
