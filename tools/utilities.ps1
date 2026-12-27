param([string]$LinuxFolder,[string[]]$Loader,[switch]$HnswOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $cases="$folder/utility_cases"
}else{
    $folder=".artifacts/utilities/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Utility library build failed'}
    $cases="$folder/utility_cases.exe"
    $prefix=@()
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/utility_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Utility cases build failed'}
}
python -B tools/utility_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $cases --hnsw @prefix
if($LASTEXITCODE){throw "HNSW level comparison failed in $folder"}
if($HnswOnly){return}
if(!$LinuxFolder){
    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll utility-bounds
    if($LASTEXITCODE){throw 'UtilityBoundsTests failed'}
    Write-Output 'PASS DBreeze.Net8 1.149 UtilityBoundsTests'
    $copies=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll copies
    if($LASTEXITCODE -or ($copies -join "`n") -cne ((Get-Content tests/copy-145.txt) -join "`n")){throw '1.149 copy or conversion checks differ from the archived 1.145 fixture'}
    Write-Output 'PASS 11 optional copy, delegate and object results on 1.149'
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/utility.rs -o "$folder/utility.exe"
    if($LASTEXITCODE){throw 'Utility test build failed'}
}
$hashes="$folder/strings.txt"
$reference=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll utilities $hashes
if($LASTEXITCODE -or $reference.Count -ne 738){throw "Utility reference failed in $folder"}
$rust=if($LinuxFolder){
    wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/utility" $hashes
}else{
    & "$folder/utility.exe" $hashes
}
if($LASTEXITCODE -or ($reference -join "`n") -cne ($rust -join "`n")){
    $reference | Set-Content "$folder/net.txt"
    $rust | Set-Content "$folder/rust.txt"
    throw "Utility mismatch in $folder"
}
Write-Output "PASS 76 MurmurHash inputs, 448 FastRandom rounds and 214 Bloom filter states"
python -B tools/utility_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $cases @prefix
if($LASTEXITCODE){throw "Utility comparisons failed in $folder"}
