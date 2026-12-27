param([switch]$WithHistory, [switch]$RegisteredRecovery, [switch]$TransferRecovery, [switch]$PinnedOnly, [switch]$ClosedOnly, [switch]$OpeningOnly)
if ($OpeningOnly -and ($WithHistory -or $RegisteredRecovery -or $TransferRecovery -or $PinnedOnly -or $ClosedOnly)) {
    throw 'Use -OpeningOnly separately on Windows.'
}
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dir = "$PWD/.artifacts/audit-144/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir | Out-Null
Write-Output $dir
& ./tools/build-oracle.ps1 -Reference 1.149
. ./tools/rust-deps.ps1
if ($WithHistory) {
    & ./tools/build-oracle.ps1 -Reference 1.143
    & ./tools/build-oracle.ps1 -Reference 1.138
}
if ($RegisteredRecovery -or $TransferRecovery) {
    & ./tools/build-hooks.ps1
    $deps=Get-DBreezeRustDependencies -BuildOptions @('--features','crash-tests')
} else {
    $deps=Get-DBreezeRustDependencies
}
if ($LASTEXITCODE) {throw 'Cannot build Rust library'}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/schema_exchange.rs -o "$dir/schema_exchange.exe"
if ($LASTEXITCODE) {throw 'Cannot build Rust schema probe'}
if ($OpeningOnly) {
    python -B -u tools/audit_144.py $dir --opening
    if ($LASTEXITCODE) {throw "Ordinary table and donor checks failed in $dir"}
    cargo test --locked --offline --all-features --test disk_trie --test storage_layer --test recreation --test registered --test journal_concurrency
    if ($LASTEXITCODE) {throw 'Disk and journal regressions failed'}
    return
}
if ($ClosedOnly) {
    python -B -u tools/audit_144.py $dir --closed
    if ($LASTEXITCODE) {throw "Offline registration checks failed in $dir"}
    cargo test --locked --offline --test registered --test live_backup
    if ($LASTEXITCODE) {throw 'Closed placement and backup regressions failed'}
    return
}
if ($PinnedOnly) {
    python -B -u tools/audit_144.py $dir --pinned
    if ($LASTEXITCODE) {throw "Pinned Windows file checks failed in $dir"}
    cargo test --locked --offline --lib storage::registered::
    if ($LASTEXITCODE) {throw 'Locked file identity checks failed'}
    return
}
if ($TransferRecovery) {
    python -B -u tools/audit_144.py $dir --transfer-crashes
    if ($LASTEXITCODE) {throw "Transfer recovery failed in $dir"}
    return
}
if ($RegisteredRecovery) {
    python -B -u tools/audit_144.py $dir --registered-crashes
    if ($LASTEXITCODE) {throw "Registered database recovery failed in $dir"}
    return
}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/journal_cases.rs -o "$dir/journal_cases.exe"
if ($LASTEXITCODE) {throw 'Cannot build Rust journal probe'}
$options = @()
if ($WithHistory) { $options += '--history' }
python -B -u tools/audit_144.py $dir @options
if ($LASTEXITCODE) {throw "Audit 1.149 failed in $dir"}
cargo test --locked --offline --test remote_schema --test scheme --test table_creation --test journal_concurrency --test lifecycle --test remote_idle --test recreation --test registered --test live_backup
if ($LASTEXITCODE) {throw 'Rust schema regressions failed'}
cargo test --locked --offline --lib storage::create_new_never_claims_an_intervening_file
if ($LASTEXITCODE) {throw 'Late file conflict was not handled safely'}
