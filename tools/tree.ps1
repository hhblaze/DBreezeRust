param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $cases="$folder/tree_cases"
}else{
    $folder=".artifacts/tree/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Tree library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/tree.rs -o "$folder/tree.exe"
    if($LASTEXITCODE){throw 'Tree test build failed'}
    $prefix=@()
    $cases="$folder/tree_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/tree_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Tree case build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if(!$LinuxFolder){
    dotnet $oracle tree-contract $folder
    if($LASTEXITCODE){throw 'DataAsTree 1.149 contract failed'}
}
function Invoke-TreeProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle tree $Action $Path $fast
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/tree" $Action $Path $fast
    }else{
        & "$folder/tree.exe" $Action $Path $fast
    }
    $expected=0
    if($LASTEXITCODE -ne $expected){throw "Tree test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-TreeResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        throw "Tree mismatch for $TestName in $folder"
    }
}
foreach($fast in 'false','true'){
    foreach($case in 'NNR','NRN','RNR','RRN'){
        $db="$folder/tree-$fast-$case"
        $base=Invoke-TreeProbe $case[0] create $db
        $undo=Invoke-TreeProbe $case[1] rollback $db
        $edits=Invoke-TreeProbe $case[1] extend $db
        $final=Invoke-TreeProbe $case[2] verify $db
        if($base.Count -ne 12 -or $final.Count -ne 12 -or $edits.Count -ne 24){throw 'Missing tree rows'}
        if($case -eq 'NNR'){$before=$base; $after=$edits[12..23]}
        Compare-TreeResult "$case-$fast-create" $before $base
        Compare-TreeResult "$case-$fast-rollback" $before $undo
        Compare-TreeResult "$case-$fast-extend" ($before+$after) $edits
        Compare-TreeResult "$case-$fast-verify" $after $final
    }
    Write-Output "PASS DataAsTree fast=$fast, four exchanges, rename, delete by IDs and node, update, rollback"
}
python tools/tree_cases.py $oracle $cases @prefix
if($LASTEXITCODE){throw "Tree cases differ in $folder"}
function Invoke-TreeExchange([char]$Engine,[string]$Mode,[string]$Path,[string]$Fast) {
    if($Engine -eq 'N'){
        dotnet $oracle tree-exchange $Mode $Path $Fast
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader $cases $Mode $Path $Fast
    }else{
        & $cases $Mode $Path $Fast
    }
    if($LASTEXITCODE){throw "Tree replay failed $Engine $Mode $Path"}
}
$enumeration=dotnet $oracle tree-enumeration
if($LASTEXITCODE -or $enumeration -cne 'passes 1 a11,a12,a13'){throw "Check DataAsTree.AddNodes enumeration, got $enumeration"}
foreach($fast in 'false','true'){
    $expected=@{}
    foreach($code in 'NNN','NNR','NRN','RNR','RRN'){
        $source="$folder/interrupted-$fast-$code"
        $step=0
        foreach($phase in 'write','change','check'){
            $observed=@(Invoke-TreeExchange $code[$step] $phase $source $fast)
            if($code -eq 'NNN'){
                $required=if($phase -eq 'check'){3}else{6}
                if($observed.Count -ne $required){throw 'Missing DataAsTree observation'}
                $expected[$phase]=$observed
            }else{
                Compare-TreeResult "interrupted-$phase-$fast-$code" $expected[$phase] $observed
            }
            $step++
        }
    }
    Write-Output "PASS DataAsTree four exchanges after caught failures and manual ID collisions, fast=$fast"
}
foreach($fast in 'false','true'){
    foreach($from in 'tr-TR','en-US'){
        foreach($to in 'tr-TR','en-US'){
            $expected = if($from -eq 'tr-TR'){'2 1 8000000000000000800000000000000280000000000000008000000000000001'}
                        else{'1 2 8000000000000000800000000000000180000000000000008000000000000002'}
            foreach($case in 'NNR','NRN','RNR','RRN'){
                $db="$folder/names-$fast-$from-$to-$case"
                Invoke-TreeProbe $case[0] "names-seed-$from" $db
                Invoke-TreeProbe $case[1] "names-edit-$to" $db
                $rows=Invoke-TreeProbe $case[2] "names-check-$to" $db
                if($rows -cne $expected){throw "DataAsTree name index $case $from $to $fast got $rows"}
            }
        }
    }
    Write-Output "PASS DataAsTree 16 cross-culture exchanges with raw name index, fast=$fast"
}
