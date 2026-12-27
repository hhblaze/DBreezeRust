param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $cases="$folder/resource_cases"
}else{
    $folder=".artifacts/resources/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll resource-cursor $folder
    if($LASTEXITCODE){throw "ResourceCursorTests failed in $folder"}
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Resource library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/resource_probe.rs -o "$folder/resource_probe.exe"
    if($LASTEXITCODE){throw 'Resource test build failed'}
    $cases="$folder/resource_cases.exe"
    $prefix=@()
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/resource_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Resource cases build failed'}
}
$net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll resources "$folder/resources-net"
if($LASTEXITCODE -or $net.Count -ne 160){throw "Resource reference failed in $folder"}
$rust=if($LinuxFolder){
    wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/resource_probe" "$folder/resources-rust"
}else{
    & "$folder/resource_probe.exe" "$folder/resources-rust"
}
if($LASTEXITCODE -or ($net -join "`n") -cne ($rust -join "`n")){
    $net | Set-Content "$folder/resources-net.txt"
    $rust | Set-Content "$folder/resources-rust.txt"
    throw "Resource mismatch in $folder"
}
Write-Output 'PASS 32 resource settings combinations, 160 snapshots including reopen'
python -B tools/resource_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $cases @prefix
if($LASTEXITCODE){throw "Resource cases failed in $folder"}
