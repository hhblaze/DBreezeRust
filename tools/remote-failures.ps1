param([switch]$UseExistingOracle,[switch]$JournalOnly,[switch]$ReplayJournal)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($ReplayJournal -and !$JournalOnly){throw 'Use -JournalOnly -ReplayJournal on disposable copies'}
if(!$UseExistingOracle){ & ./tools/build-oracle.ps1 -Reference 1.149 }
$folder=".artifacts/remote-failures/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $folder | Out-Null
Write-Output $folder
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if($UseExistingOracle){
    $identity=dotnet $oracle reference
    if($LASTEXITCODE -or $identity -cne '1.149.2026.1227 1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A release'){throw 'Unexpected remote failure reference'}
    Write-Output $identity
}
if(!$JournalOnly){
    dotnet $oracle remote-contract "$folder/contract"
    if($LASTEXITCODE){throw 'RemoteInstance 1.149 reference contract failed'}
    dotnet $oracle commander-loss "$folder/commander"
    if($LASTEXITCODE){throw 'Review the RemoteInstanceCommander transport failure cases'}
}
cargo build --offline --locked --lib
if($LASTEXITCODE){throw 'RemoteInstance library build failed'}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/remote-failures.rs -o "$folder/failures.exe"
if($LASTEXITCODE){throw 'RemoteInstance failure probe build failed'}
if($JournalOnly){
    $action=if($ReplayJournal){'--journal-replay'}else{'--journal-only'}
    & "$folder/failures.exe" $oracle "$folder/server" $action
}else{
    & "$folder/failures.exe" $oracle "$folder/server"
}
if($LASTEXITCODE){throw "RemoteInstance recovery failed in $folder"}
