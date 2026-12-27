param([string]$LinuxFolder,[string[]]$Loader,[switch]$BlocksOnly,[switch]$IndexesOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $sorter="$folder/sorter_cases"
    $identity="$folder/identity_cases"
    $members="$folder/object_members"
    $blockLinks="$folder/block_links"
}else{
    $folder=".artifacts/objects/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Object library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/objects.rs -o "$folder/objects.exe"
    if($LASTEXITCODE){throw 'Object test build failed'}
    $prefix=@()
    if (!$BlocksOnly) {
        if (!$IndexesOnly) {
            $sorter="$folder/sorter_cases.exe"
            rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/sorter_cases.rs -o $sorter
            if($LASTEXITCODE){throw 'Sorter case build failed'}
            $identity="$folder/identity_cases.exe"
            rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/identity_cases.rs -o $identity
            if($LASTEXITCODE){throw 'Identity case build failed'}
        }
        $members="$folder/object_members.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/object_members.rs -o $members
        if($LASTEXITCODE){throw 'Object member build failed'}
    }
    $blockLinks="$folder/block_links.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/block_links.rs -o $blockLinks
    if($LASTEXITCODE){throw 'Block link build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Invoke-ObjectProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        if($Action.StartsWith('numeric-')){
            dotnet $oracle numeric $Action.Substring(8) $Path
        }elseif($Action.StartsWith('keys-')){
            dotnet $oracle key-types $Action.Substring(5) $Path
        }else{
            dotnet $oracle objects $Action $Path
        }
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/objects" $Action $Path
    }else{
        & "$folder/objects.exe" $Action $Path
    }
    if($LASTEXITCODE){throw "Object test failed $Engine $Action $Path"}
}
function Compare-ObjectResult([string]$CaseName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$CaseName-reference.txt"
        $Actual | Set-Content "$folder/$CaseName-result.txt"
        throw "Objects differ for $CaseName in $folder"
    }
}
$phases='seed','edit','read'
if (!$BlocksOnly) {
    dotnet $oracle object-index $folder
    if($LASTEXITCODE){throw 'ObjectIndexTests failed'}
    Write-Output 'PASS DBreeze 1.149 ObjectIndexTests'
    $net=Invoke-ObjectProbe N sorter "$folder/sorter-net"
    $rust=Invoke-ObjectProbe R sorter "$folder/sorter-rust"
    Compare-ObjectResult sorter $net $rust
    Write-Output 'PASS deferred sorter, six identity types, wrapping and visibility'
    $net=Invoke-ObjectProbe N repeat "$folder/repeat-net"
    $rust=Invoke-ObjectProbe R repeat "$folder/repeat-rust"
    Compare-ObjectResult repeat $net $rust
    Write-Output 'PASS buffered replacement, buffered delete, rollback and editing by address'
    $actions='create','extend','verify'
    $expected=@{}
    foreach($action in $actions){
        $expected[$action]=Invoke-ObjectProbe N $action "$folder/objects-net"
    }
    foreach($case in 'NRN','RNR','RRN','NNR'){
        for($i=0;$i -lt $actions.Count;$i++){
            $action=$actions[$i]
            $actual=Invoke-ObjectProbe $case[$i] $action "$folder/objects-$case"
            Compare-ObjectResult "$case-$action" $expected[$action] $actual
        }
        Write-Output "PASS $case object indexes, old entity, fixed and replacement addresses"
    }
    $cases=@{}
    foreach($phase in $phases){
        $cases[$phase]=@(Get-Content "tests/objects-$phase.txt")
        if(($cases[$phase] | Where-Object {$_ -like 'blocks *'}).Count -lt 1){throw "Missing block reference $phase"}
    }
    foreach($engine in 'N','R'){
        $memory=Invoke-ObjectProbe $engine cases-memory '-'
        Compare-ObjectResult "cases-memory-$engine" ($cases.seed+$cases.edit+$cases.read) $memory
        Write-Output "PASS $engine object cases in memory, $($memory.Count) results"
    }
    foreach($case in 'NRN','RNR','RRN','NNR'){
        $path="$folder/cases-$case"
        for($i=0;$i -lt $phases.Count;$i++){
            $phase=$phases[$i]
            $actual=Invoke-ObjectProbe $case[$i] "cases-$phase" $path
            Compare-ObjectResult "cases-$case-$phase" $cases[$phase] $actual
        }
        Write-Output "PASS $case 21 object cases including raw fields, sorter operations and block capacity"
    }
}
if (!$LinuxFolder) {
    dotnet $oracle empty-blocks $folder
    if ($LASTEXITCODE) {throw "DynamicEmptyBlockTests failed in $folder"}
    dotnet $oracle block-address $folder
    if ($LASTEXITCODE) {throw "DynamicBlockAddressTests failed in $folder"}
    Write-Output 'PASS DBreeze 1.149 empty updates and block descriptor contracts'
}
$memory=Get-Content tests/blocks-memory.txt
$blocks=@{}
foreach($phase in $phases){$blocks[$phase]=Get-Content "tests/blocks-$phase.txt"}
if($memory.Count -ne 55 -or $blocks.seed.Count -ne 15 -or $blocks.edit.Count -ne 37 -or $blocks.read.Count -ne 3){throw 'Block fixtures incomplete'}
foreach($engine in 'N','R'){
    $result=Invoke-ObjectProbe $engine cases-block-memory '-'
    Compare-ObjectResult "blocks-memory-$engine" $memory $result
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    $path="$folder/blocks-$case"
    for($i=0;$i -lt $phases.Count;$i++){
        $phase=$phases[$i]
        $actual=Invoke-ObjectProbe $case[$i] "cases-block-$phase" $path
        Compare-ObjectResult "blocks-$case-$phase" $blocks[$phase] $actual
    }
    Write-Output "PASS $case nullable blocks, capacity and empty updates"
}
$expected=@()
$reopened=@()
foreach($name in 'main-commit','main-rollback','child-commit','child-rollback','child-close','child-dispose','other-commit'){
    foreach($round in 0,1){
        $expected+="$name $round 1 1 1"
        $reopened+="$name $round 1 1 1"
    }
}
foreach($engine in 'N','R'){
    $observed=Invoke-ObjectProbe $engine cases-policy '-'
    Compare-ObjectResult "policy-$engine-memory" $expected $observed
    $path="$folder/policy-$engine"
    $observed=Invoke-ObjectProbe $engine cases-policy $path
    Compare-ObjectResult "policy-$engine-disk" $expected $observed
    foreach($reader in 'N','R'){
        $observed=Invoke-ObjectProbe $reader cases-policy-check $path
        Compare-ObjectResult "policy-$engine-$reader" $reopened $observed
    }
    Write-Output "PASS $engine independent overwrite policy across transactions and both reopenings"
}
foreach($storage in 'memory','disk'){
    $memory=$storage -eq 'memory'
    $expected='dictionary-default 222 1','dictionary-locked 222 1','child-replace 0 1','child-flush 0 1','child-move 1 1','child-rename 1 1',
        'main-remove 0 1','main-clear 0 1','main-replace 1 1','main-recreate 0 1','main-rename 1 1',
        'child-recreate 0 1','child-rolled 1 1'
    foreach($writer in 'N','R'){
        $path=if($memory){'-'}else{"$folder/lifetime-$writer"}
        $observed=Invoke-ObjectProbe $writer cases-lifetimes $path
        Compare-ObjectResult "lifetime-$storage-$writer" $expected $observed
    }
    Write-Output "PASS $storage overwrite policy for replacement, change key, rename and recreation"
}
python -B tools/block_links.py $oracle $blockLinks @prefix
if($LASTEXITCODE){throw "Block observations failed in $folder"}
if ($BlocksOnly) { return }
function Get-ParentResults([bool]$Read){
    foreach($action in 'remove','clear','recreate','replace','remove-close','clear-close','remove-flag','clear-flag','child-only','control'){
        $normal=if($action -eq 'control'){'count=2 old=1 next=1'}else{'count=1 old=0 next=1'}
        if($Read){"$action reopened row=1 $normal"}
        else{"$action before $normal";"$action after row=1 $normal"}
    }
}
foreach($writer in 'N','R'){
    $expected=Get-ParentResults $false
    $checked=Get-ParentResults $true
    $path="$folder/parent-$writer"
    foreach($pathName in '-',$path){
        $result=Invoke-ObjectProbe $writer cases-readd $pathName
        Compare-ObjectResult "parent-$writer" $expected $result
    }
    foreach($reader in 'N','R'){
        $observed=Invoke-ObjectProbe $reader cases-readd-check $path
        Compare-ObjectResult "parent-$writer-$reader" $checked $observed
    }
}
Write-Output 'PASS nested inserts after parent removal. Both readers checked 10 scenarios per writer'
python -B tools/object_members.py $oracle $members @prefix
if($LASTEXITCODE){throw "Object member observations failed in $folder"}
if ($IndexesOnly) { return }
$keyWrite=Get-Content tests/key-types.txt
$keyRead=Get-Content tests/key-read.txt
foreach($writer in 'N','R'){
    $memory=Invoke-ObjectProbe $writer keys-memory '-'
    Compare-ObjectResult "keys-memory-$writer" $keyWrite $memory
    $path="$folder/keys-$writer"
    $observed=Invoke-ObjectProbe $writer keys-write $path
    Compare-ObjectResult "keys-write-$writer" $keyWrite $observed
    foreach($reader in 'R','N'){
        $reopened=Invoke-ObjectProbe $reader keys-read $path
        Compare-ObjectResult "keys-read-$writer-$reader" $keyRead $reopened
    }
    Write-Output "PASS $writer key types and table rollback, $($observed.Count) observations in memory and on disk, $($keyRead.Count) after reopen by both engines"
}
if (!$LinuxFolder) {
    dotnet $oracle numeric-keys $folder
    if ($LASTEXITCODE) {throw 'NumericKeyTests failed'}
    Write-Output 'PASS DBreeze 1.149 NumericKeyTests'
}
$first=Get-Content tests/numeric-first.txt
$edited=Get-Content tests/numeric-edited.txt
if($first.Count -ne 61 -or $edited.Count -ne 57){throw 'Numeric key fixture incomplete'}
foreach($engine in 'N','R'){
    $result=Invoke-ObjectProbe $engine numeric-memory '-'
    Compare-ObjectResult "numeric-memory-$engine" ($first+$edited) $result
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    $path="$folder/numeric-$case"
    $actions='numeric-seed','numeric-edit','numeric-read'
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $result=Invoke-ObjectProbe $case[$i] $action $path
        $expected=if($i -eq 0){$first}else{$edited}
        Compare-ObjectResult "$case-$action" $expected $result
    }
    Write-Output "PASS $case numeric keys, raw bytes, typed scans, aliases and ranges"
}
python tools/sorter_cases.py $oracle $sorter @prefix
if($LASTEXITCODE){throw "CLR sorter observations failed in $folder"}
python tools/identity_cases.py $oracle $identity @prefix
if($LASTEXITCODE){throw "Identity observations failed in $folder"}
