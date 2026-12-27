# Historical file exchange only. The acceptance oracle remains the current release.
param([switch]$Prepared)
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
if (!$Prepared) {
    & ./tools/build-oracle.ps1 -Reference 1.144
    & ./tools/build-oracle.ps1 -Reference 1.149
    & ./tools/build-hooks.ps1
    cargo build --locked --offline --example interop --features crash-tests
    if ($LASTEXITCODE) { throw 'Cannot build Rust exchange probe' }
}
$root = "$PWD/.artifacts/file-history/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $root | Out-Null
Write-Output "HISTORICAL file exchange $root"
$probes = @{
    Old = "$PWD/.artifacts/oracle-1.144/bin/Oracle/release/Oracle.dll"
    Net = "$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
    Hooks = "$PWD/.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll"
    Rust = "$PWD/.artifacts/target/debug/examples/interop.exe"
}
$hookHash = (Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
$expected = @{
    Old = '1.144.2026.1223 5A09F024B3C169601AE75BCCC133A20835A0E6B393D7EE6A72E3699A68BAE4B3 release'
    Net = '1.149.2026.1227 1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A release'
    Hooks = "1.149.2026.1227 $hookHash hooks"
}

function Invoke-HistoryProbe([string]$Engine, [string]$Action, [string]$Database, [string]$Crash) {
    $wanted = if ($Crash) { 86 } else { 0 }
    $env:DBREEZE_REFERENCE_SHA256 = if ($Engine -eq 'Hooks') { $hookHash } else { $null }
    $env:DBREEZE_NET_CRASH_AT = if ($Engine -eq 'Hooks') { $Crash } else { $null }
    $env:DBREEZE_CRASH_AT = if ($Engine -eq 'Rust') { $Crash } else { $null }
    if ($Engine -eq 'Rust') {
        & $probes.Rust $Action $Database
    } else {
        dotnet $probes[$Engine] $Action $Database
    }
    if ($LASTEXITCODE -ne $wanted) {
        throw "$Engine $Action $Crash returned $LASTEXITCODE, expected $wanted in $Database"
    }
}

$previousHash = $env:DBREEZE_REFERENCE_SHA256
$previousRust = $env:DBREEZE_CRASH_AT
$previousNet = $env:DBREEZE_NET_CRASH_AT
try {
    foreach ($engine in 'Old','Net','Hooks') {
        $identity = Invoke-HistoryProbe $engine reference
        if ($identity -cne $expected[$engine]) { throw "Unexpected $engine identity $identity" }
        Write-Output $identity
    }
    # Keep one immutable seed. Neither current engine opens the other engine's
    # input before the first write or the first recovery.
    $seed = "$root/seed"
    foreach ($action in 'create','nullable-create','deep-create','trie-seed','indexes') {
        Invoke-HistoryProbe Old $action $seed
    }
    foreach ($writer in 'Net','Rust') {
        $other = if ($writer -eq 'Net') { 'Rust' } else { 'Net' }
        $db = "$root/change-$writer"
        Copy-Item -LiteralPath $seed -Destination $db -Recurse
        foreach ($action in 'base','nullable-check','check-indexes','extend','deep-edit','trie-edit','mutate-indexes') {
            Invoke-HistoryProbe $writer $action $db
        }
        foreach ($reader in $other,$writer,'Old') {
            foreach ($action in 'verify','nullable-check','deep-verify','trie-verify','changed') {
                Invoke-HistoryProbe $reader $action $db
            }
        }
        Write-Output "PASS 1.144 files changed by $writer, verified by $other, $writer and historical reader"
    }

    # Stop on both sides of the durable multi-table decision. The first
    # reader must recover the right version before a later reader sees it.
    foreach ($writer in 'Hooks','Rust') {
        $reader = if ($writer -eq 'Hooks') { 'Rust' } else { 'Net' }
        $points = if ($writer -eq 'Hooks') {
            'journal.before-commit-marker','journal.committed'
        } else {
            'data','journal'
        }
        for ($i = 0; $i -lt 2; $i++) {
            $db = "$root/crash-$writer-$i"
            Copy-Item -LiteralPath $seed -Destination $db -Recurse
            Invoke-HistoryProbe $writer extend $db $points[$i]
            $check = if ($i -eq 0) { 'base' } else { 'verify' }
            Invoke-HistoryProbe $reader $check $db
            if ($i -eq 0) { Invoke-HistoryProbe $reader extend $db }
            foreach ($engine in 'Net','Rust','Old') {
                Invoke-HistoryProbe $engine verify $db
                Invoke-HistoryProbe $engine check-indexes $db
            }
            Write-Output "PASS 1.144 files interrupted at $writer $($points[$i]), recovered by $reader ($check)"
        }
    }
} finally {
    $env:DBREEZE_REFERENCE_SHA256 = $previousHash
    $env:DBREEZE_CRASH_AT = $previousRust
    $env:DBREEZE_NET_CRASH_AT = $previousNet
}
