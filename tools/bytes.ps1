param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/bytes/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Byte library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/bytes.rs -o "$folder/bytes.exe"
    if($LASTEXITCODE){throw 'Byte test build failed'}
}
$net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll bytes
if($LASTEXITCODE -or $net.Count -ne 3369){throw "Bytes reference failed in $folder"}
$rust=if($LinuxFolder){
    wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/bytes"
}else{
    & "$folder/bytes.exe"
}
if($LASTEXITCODE -or ($net -join "`n") -cne ($rust -join "`n")){
    $net | Set-Content "$folder/bytes-net.txt"
    $rust | Set-Content "$folder/bytes-rust.txt"
    for($i=0;$i -lt $net.Count;$i++){
        if($i -ge $rust.Count -or $net[$i] -cne $rust[$i]){throw "Bytes mismatch on line $($i+1) in $folder"}
    }
    throw "Bytes probe failed in $folder"
}
Write-Output 'PASS 3369 BytesProcessing and StringProcessing results'
