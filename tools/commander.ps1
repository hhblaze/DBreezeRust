param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
    $cases="$folder/commander_cases"
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
}else{
    $folder=".artifacts/commander/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Commander library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/commander.rs -o "$folder/commander.exe"
    if($LASTEXITCODE){throw 'Commander probe build failed'}
    $prefix=@()
    $cases="$folder/commander_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/commander_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Commander compatibility build failed'}
}
$net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll commander "$folder/commander-net"
if($LASTEXITCODE -or $net.Count -ne 31){throw "Commander reference failed in $folder"}
$rust=if($LinuxFolder){
    wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/commander" "$folder/commander-rust"
}else{
    & "$folder/commander.exe" "$folder/commander-rust"
}
if($LASTEXITCODE -or ($net -join "`n") -cne ($rust -join "`n")){
    $net | Set-Content "$folder/commander-net.txt"
    $rust | Set-Content "$folder/commander-rust.txt"
    throw "Commander protocol mismatch in $folder"
}
Write-Output 'PASS RemoteInstanceCommander, 31 packets and state observations'
python -B tools/commander_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $cases @prefix
if($LASTEXITCODE){throw 'Commander compatibility comparison failed'}
