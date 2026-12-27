param([switch]$UseExistingHooks)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if(!$UseExistingHooks){ & ./tools/build-hooks.ps1 }
$root="$PWD/.artifacts/bench/$([guid]::NewGuid())"
$previous=$env:DBREEZE_REFERENCE_SHA256
try {
    $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
    $rows=dotnet .artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll writer-flushes $root
    if($LASTEXITCODE){throw 'Cannot determine flush counts'}
    $rows | Set-Content "$root/flushes.csv"
    $rows
    # Keys and physical write operations are different units.
    $expected='100,0,0,0','498,0,0,0','499,0,0,0','500,2,2,2','501,2,2,2',
        '997,2,2,2','998,2,2,2','999,4,4,4','1000,4,4,4','1001,4,4,4','1002,4,4,4','10000,40,40,40'
    if(($rows -join '|') -cne ($expected -join '|')){throw "Review storage flush counts in $root"}
    Write-Output 'PASS DBreeze.Net8 write buffer flush thresholds and rollback'
}finally{
    $env:DBREEZE_REFERENCE_SHA256=$previous
}
