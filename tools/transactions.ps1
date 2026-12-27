param([switch]$OwnersOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
$dir="$PWD/.artifacts/transactions/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir | Out-Null
& ./tools/build-oracle.ps1 -Reference 1.149
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
dotnet $oracle owners $dir
if($LASTEXITCODE){throw "1.149 transaction owner checks failed in $dir"}
Write-Output 'PASS DBreeze 1.149 owners, participant order, writers, sessions, masks and active tables'
if ($OwnersOnly) {
    & ./tools/build-hooks.ps1
    $previous=$env:DBREEZE_REFERENCE_SHA256
    try {
        $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash .artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll).Hash
        dotnet .artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll owner-maintenance $dir
        if($LASTEXITCODE){throw "Read during maintenance failed in $dir"}
        Write-Output 'PASS DBreeze 1.149 read during maintenance and late registration'
    } finally {
        $env:DBREEZE_REFERENCE_SHA256=$previous
    }
}
cargo build --offline --locked --lib
if($LASTEXITCODE){throw 'Rust build failed'}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/transactions.rs -o "$dir/transactions.exe"
if($LASTEXITCODE){throw 'Transaction probe build failed'}
function Invoke-OwnerPhase([char]$Engine, [string]$Path, [string]$Phase) {
    if ($Engine -eq 'N') {
        dotnet $oracle owner-files $Path $Phase
    } else {
        & "$dir/transactions.exe" $Path $Phase
    }
    if ($LASTEXITCODE) {throw "Transaction owner exchange failed, $Engine $Phase $Path"}
}
foreach($pair in 'NR','RN','RR','NN'){
    $folder="$dir/owner-$pair"
    Invoke-OwnerPhase $pair[0] $folder seed
    Invoke-OwnerPhase $pair[1] $folder initial
    Invoke-OwnerPhase $pair[1] $folder edit
    Invoke-OwnerPhase N $folder changed
    Invoke-OwnerPhase R $folder changed
    Write-Output "PASS $pair owners, abandoned drafts, rename and nested reads"
}
if ($OwnersOnly) {
    cargo test --locked --offline --all-features --lib engine::locks::tests
    if($LASTEXITCODE){throw 'Rust writer queue tests failed'}
    cargo test --locked --offline --all-features --test concurrency --test advanced --test table_patterns --test participants --test scheme
    if($LASTEXITCODE){throw 'Rust transaction ownership checks failed'}
    return
}
foreach($mode in 'memory','disk'){
    $netPath=if($mode -eq 'memory'){'memory'}else{"$dir/net"}
    $rustPath=if($mode -eq 'memory'){'memory'}else{"$dir/rust"}
    $net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll transactions $netPath
    if($LASTEXITCODE -or $net.Count -ne 111){throw "Reference transaction probe failed $mode"}
    $rust=& "$dir/transactions.exe" $rustPath
    if($LASTEXITCODE){throw "Rust transaction probe failed $mode ($LASTEXITCODE)"}
    $net | Set-Content "$dir/net-$mode.txt"
    $rust | Set-Content "$dir/rust-$mode.txt"
    if(($net -join "`n") -cne ($rust -join "`n")){
        Compare-Object $net $rust -CaseSensitive
        throw "Different transaction results $mode in $dir"
    }
    Write-Output "PASS $mode transactions, patterns, visibility, 2/3-way deadlocks ($($net.Count) comparisons)"
}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/engine_status.rs -o "$dir/engine_status.exe"
if($LASTEXITCODE){throw 'Engine status probe build failed'}
python tools/engine_status.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll "$dir/engine_status.exe"
if($LASTEXITCODE){throw 'Engine status comparison failed'}
rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/table_masks.rs -o "$dir/table_masks.exe"
if($LASTEXITCODE){throw 'Table mask probe build failed'}
python tools/table_masks.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll "$dir/table_masks.exe"
if($LASTEXITCODE){throw 'Table mask comparison failed'}
