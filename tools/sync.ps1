param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $cases="$folder/sync_cases"
}else{
    $folder=".artifacts/sync/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll sync-contract
    if($LASTEXITCODE){throw 'Lock and counter contract tests failed'}
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Synchronization library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/sync.rs -o "$folder/sync.exe"
    if($LASTEXITCODE){throw 'Synchronization test build failed'}
    $cases="$folder/sync_cases.exe"
    $prefix=@()
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/sync_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Synchronization cases build failed'}
}
$net=@(dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll sync)
if($LASTEXITCODE -or $net.Count -ne 1563 -or $net[-1] -cne 'zero: 0; Time: 0 ms; 0 ticks '){
    throw "Synchronization reference changed in $folder"
}
$rust=if($LinuxFolder){
    wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/sync"
}else{
    & "$folder/sync.exe"
}
if($LASTEXITCODE -or ($net -join "`n") -cne ($rust -join "`n")){
    $net | Set-Content "$folder/sync-net.txt"
    $rust | Set-Content "$folder/sync-rust.txt"
    throw "Synchronization mismatch in $folder"
}
Write-Output 'PASS 1552 DBreeze lock sequences, nine counter observations and two console lines'
python -B tools/sync_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $cases @prefix
if($LASTEXITCODE){throw "Synchronization comparisons failed in $folder"}
