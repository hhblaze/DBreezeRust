param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $cases="$folder/collection_cases"
}else{
    $folder=".artifacts/collections/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Collections library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/collections_probe.rs -o "$folder/collections.exe"
    if($LASTEXITCODE){throw 'Collections test build failed'}
    $prefix=@()
    $cases="$folder/collection_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/collection_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Collection case build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Invoke-CollectionsProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle collections $Action $Path
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/collections_probe" $Action $Path
    }else{
        & "$folder/collections.exe" $Action $Path
    }
    if($LASTEXITCODE){throw "Collections test failed $Engine $Action $Path"}
}
function Compare-CollectionsResult([string]$CaseName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$CaseName-reference.txt"
        $Actual | Set-Content "$folder/$CaseName-result.txt"
        throw "Collections snapshots differ for $CaseName in $folder"
    }
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    $db="$folder/empty-set-$case"
    $actions='seed-empty-set','edit-empty-set','clear-empty-set'
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $observed=Invoke-CollectionsProbe $case[$i] $action $db
        if($observed -cne "$action ok"){throw "Empty set failed $case $action"}
    }
    foreach($reader in 'N','R'){
        $observed=Invoke-CollectionsProbe $reader read-empty-set $db
        if($observed -cne 'read-empty-set ok'){throw "Empty set reopen failed $case $reader"}
    }
    Write-Output "PASS $case empty set, empty string, rollback and reopen in both readers"
}
foreach($side in 'N','R'){
    $snapshot=Invoke-CollectionsProbe $side memory-reset "$folder/ram-reset-$side"
    if($snapshot -cne 'reset 1 new'){throw "Recreate failed in memory $side"}
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    $db="$folder/reset-$case"
    Invoke-CollectionsProbe $case[0] create-reset $db
    Invoke-CollectionsProbe $case[1] apply-reset $db
    $snapshot=Invoke-CollectionsProbe $case[2] check-reset $db
    if($snapshot -cne 'reset 1 new'){throw "Recreate mismatch $case"}
    Write-Output "PASS $case physical recreation and logical clear across rollback"
}
$net=Invoke-CollectionsProbe N memory "$folder/ram-net"
$rust=Invoke-CollectionsProbe R memory "$folder/ram-rust"
Compare-CollectionsResult memory $net $rust
Write-Output "PASS memory Collections $($net.Count) observations"
$actions='create','edit','verify'
$expected=@{}
foreach($action in $actions){
    $expected[$action]=Invoke-CollectionsProbe N $action "$folder/collections-net"
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $actual=Invoke-CollectionsProbe $case[$i] $action "$folder/collections-$case"
        Compare-CollectionsResult "$case-$action" $expected[$action] $actual
    }
    Write-Output "PASS $case Collections merge, replace, links, direct access, partial writes and blocks"
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    $db="$folder/replace-$case"
    Invoke-CollectionsProbe $case[0] create-replace $db
    Invoke-CollectionsProbe $case[1] apply-replace $db
    $first=Invoke-CollectionsProbe $case[2] check-replace $db
    $second=Invoke-CollectionsProbe $case[1] check-replace $db
    if($first -cne 'replacement internal external 000102FF' -or $second -cne $first){throw "Replacement mismatch $case"}
    Write-Output "PASS $case incoming file and same-engine replacements across rollback"
}
python tools/collection_cases.py $oracle $cases @prefix
if($LASTEXITCODE){throw "CLR collection observations failed in $folder"}
