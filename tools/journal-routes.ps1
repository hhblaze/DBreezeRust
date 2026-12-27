param([switch]$UseExistingHooks)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
$root="$PWD/.artifacts/journal-routes/$([guid]::NewGuid())"
New-Item -ItemType Directory $root | Out-Null
Write-Output $root
& ./tools/build-oracle.ps1 -Reference 1.149
if(!$UseExistingHooks){ & ./tools/build-hooks.ps1 }
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
$hook='.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll'
$rust="$root/schema_exchange.exe"
cargo build --offline --locked --lib --features crash-tests
if($LASTEXITCODE){throw 'Cannot build Rust library'}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/schema_exchange.rs -o $rust
if($LASTEXITCODE){throw 'Cannot build Rust schema probe'}
function Invoke-JournalRoute($RuntimeName,$Action){
    if($RuntimeName -eq 'N'){dotnet $oracle journal-routes $folder $mode $Action}
    else{& $rust journal-routes $folder $mode $Action}
    if($LASTEXITCODE){throw "Journal $RuntimeName $Action $folder exit $LASTEXITCODE"}
}
function Get-JournalSnapshot {
    Get-ChildItem -LiteralPath $folder -File -Recurse | Sort-Object FullName | ForEach-Object {
        "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)"
    }
}
$oldHash=$env:DBREEZE_REFERENCE_SHA256
$oldRust=$env:DBREEZE_CRASH_AT
try {
    $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
    $env:DBREEZE_CRASH_AT=$null
    foreach($mode in 'disk','remote'){
        foreach($writer in 'N','R'){
            $reader=if($writer -eq 'N'){'R'}else{'N'}
            $folder="$root/$writer-$mode"
            New-Item -ItemType Directory $folder | Out-Null
            if($writer -eq 'N'){
                dotnet $hook journal-routes $folder $mode write
            }else{
                $env:DBREEZE_CRASH_AT='journal'
                & $rust journal-routes $folder $mode write
                $env:DBREEZE_CRASH_AT=$null
            }
            if($LASTEXITCODE -ne 86){throw "Missed journal decision in $folder"}
            $data="$folder/зал-ß-ı-µ-ſ-簡-ƛ-ᾀ"
            Copy-Item -LiteralPath $data -Destination "$folder/other" -Recurse
            $before=@(Get-JournalSnapshot)
            foreach($action in 'reject-default','reject-other','reject-memory','reject-cache'){
                foreach($check in $reader,$writer){
                    Invoke-JournalRoute $check $action
                    if(Compare-Object $before @(Get-JournalSnapshot) -CaseSensitive){
                        throw "Files changed on $check $action $folder"
                    }
                }
            }
            Invoke-JournalRoute $reader read
            Invoke-JournalRoute $writer read
            Write-Output "PASS $mode $writer $reader $writer including 8 placement rejections with unchanged files"
        }
    }
    foreach($mode in 'main','alt'){
        foreach($writer in 'N','R'){
            $base="$root/binding-$writer-$mode"
            New-Item -ItemType Directory $base | Out-Null
            if($writer -eq 'N'){
                dotnet $hook bound-routes $base $mode write
            }else{
                $env:DBREEZE_CRASH_AT='journal'
                & $rust bound-routes $base $mode write
                $env:DBREEZE_CRASH_AT=$null
            }
            if($LASTEXITCODE -ne 86){throw "Missing published decision $base"}
            foreach($action in 'read','edit','delete'){
                $folder="$base-$action"
                Copy-Item -LiteralPath $base -Destination $folder -Recurse
                $folderBase=$folder
                $folder="$folderBase/other"
                $before=@(Get-JournalSnapshot)
                if($writer -eq 'N'){
                    & $rust bound-routes $folderBase $mode $action
                    if($LASTEXITCODE){throw "Rust recovery failed $folderBase"}
                    dotnet $oracle bound-routes $folderBase $mode "check-$action"
                }else{
                    dotnet $oracle bound-routes $folderBase $mode $action
                    if($LASTEXITCODE){throw ".NET recovery failed $folderBase"}
                    & $rust bound-routes $folderBase $mode "check-$action"
                }
                if($LASTEXITCODE){throw "Reopen failed $folderBase"}
                if(Compare-Object $before @(Get-JournalSnapshot) -CaseSensitive){throw "Neighbor changed $folder"}
            }
            Write-Output "PASS $mode $writer recovered binding across read, write, rename, delete and name reuse"
        }
    }
}finally{
    $env:DBREEZE_CRASH_AT=$oldRust
    $env:DBREEZE_REFERENCE_SHA256=$oldHash
}
