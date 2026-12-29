param([ValidateSet("objects","nested","vector","partial","clean")][string]$Scenario,[switch]$Prepared,[switch]$VectorDrafts,
      [ValidateSet('commit','rollback')][string]$PriorCycle, $Interop)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
if($VectorDrafts -and $Scenario -ne 'vector'){throw 'VectorDrafts requires -Scenario vector'}
if($PriorCycle -and $Scenario -ne 'clean'){throw 'PriorCycle requires -Scenario clean'}
if(!$Prepared -and !$Interop){
    & ./tools/build-hooks.ps1
}
$oracle = if ($Interop) { $Interop.Release.Runner } else { '.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll' }
$target = if ($Interop) { $env:CARGO_TARGET_DIR } else { '.artifacts/target' }
$isVector=$Scenario -eq 'vector'
$isPartial=$Scenario -eq 'partial'
$isNested=$Scenario -eq 'nested'
$isClean=$Scenario -eq 'clean'
$probe=if($isClean){'tools/restore_guard.rs'}elseif($isPartial){'tools/partial_cases.rs'}elseif($isVector){'tools/vector.rs'}elseif($isNested){'tools/nested_probe.rs'}else{'tools/objects.rs'}
$root=".artifacts/$Scenario-crash/$([guid]::NewGuid())"
New-Item -ItemType Directory $root | Out-Null
Write-Output $root
. ./tools/rust-deps.ps1
$deps = Get-DBreezeRustDependencies -BuildOptions @('--features','crash-tests')
$rust="$root/$Scenario.exe"
rustc --edition 2024 --extern "dbreeze=$target/debug/libdbreeze.rlib" @deps $probe -o $rust
if($LASTEXITCODE){throw 'Crash probe build failed'}

function Invoke-PairAction([string]$RuntimeName,[string]$Action,[string]$Folder,[int]$Exit=0) {
    if($isVector){
        $op=switch($Action){'create'{'seed'};'base'{'before'};'edit'{'edit'};'verify'{'after'}}
        $rustOp=if($VectorDrafts -and $op -in 'seed','edit'){"ext-draft-$op"}else{"ext-$op"}
        $observed=if($RuntimeName -eq 'net'){dotnet $oracle vector "ext-$op" $Folder false}else{& $rust $rustOp $Folder false}
        if($LASTEXITCODE -ne $Exit){throw "Unexpected vector exit $LASTEXITCODE for $RuntimeName $op"}
        if($Exit -or $Action -in 'create','edit'){return}
        $raw=if($RuntimeName -eq 'net'){dotnet $oracle vector ext-raw $Folder false}else{& $rust ext-raw $Folder false}
        if($LASTEXITCODE){throw "Raw graph read failed $Folder"}
        if(($observed -join "`n") -cne $logical[$op] -or ($raw -join "`n") -cne $records[$op]){
            throw "Recovered vectors differ for $RuntimeName $Action $Folder"
        }
        return
    }
    $mode=if($isClean){"clean-$Action"}elseif($isPartial){"pair-$Action"}elseif($isNested){"bulk-pair-$Action"}else{"cases-pair-$Action"}
    if($isClean -and $PriorCycle -and $Action -eq 'edit'){$mode+='-'+$PriorCycle.ToLowerInvariant()}
    $runner = if ($Interop -and $Exit -eq 86) { $Interop.Hooks.Runner } else { $oracle }
    $observed=if($RuntimeName -eq 'net'){dotnet $runner $Scenario $mode $Folder}else{& $rust $mode $Folder}
    if($LASTEXITCODE -ne $Exit){throw "$Scenario action $RuntimeName $Action $Folder exit $LASTEXITCODE expected $Exit"}
    if($Exit){return}
    $old=$Action -in 'base','create'
    $expected=if($isClean){
        if($old){'clean 11 33'}else{'clean 11 77'}
    }elseif($isPartial){
        if($old){'partial 131072 base'}else{'partial 131072 edited'}
    }elseif($isNested){
        if($old){'bulk 4096 0 4095 39850'}else{'bulk 3510 1 8183 81693'}
    }else{
        if($old){'fixed 2 24 pink'}else{'fixed 2 24 blue'}
    }
    if(($observed -join "`n") -cne $expected){throw "Unexpected $RuntimeName result $Action $Folder $observed"}
}
function Confirm-CleanParticipant([string]$Seed,[string]$Database,[bool]$Decision) {
    # The seed creates aClean first, in its own transaction. No group
    # record exists before the interrupted update of zDirty.
    $files=@(Get-ChildItem -LiteralPath $Seed -File | Where-Object { $_.Name -match '^[0-9]+$' } | Sort-Object Name)
    if($files.Count -ne 2){throw "Unexpected table set in $Seed"}
    foreach($suffix in '','.rol','.rhp'){
        $relative=$files[0].Name+$suffix
        $before=(Get-FileHash -LiteralPath (Join-Path $Seed $relative)).Hash
        $after=(Get-FileHash -LiteralPath (Join-Path $Database $relative)).Hash
        if($before -ne $after){throw "Clean participant $relative was rewritten in $Database"}
    }
    if($Decision){
        $data=[Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes((Join-Path $Database '_DBreezeTranJrnl')))
        foreach($table in 'aClean','zDirty'){
            if(!$data.Contains("<string>$table</string>")){throw "Missing $table in decision in $Database"}
        }
    }
}
$priorHash=$env:DBREEZE_REFERENCE_SHA256
$priorNet=$env:DBREEZE_NET_CRASH_AT
$priorRust=$env:DBREEZE_CRASH_AT
try{
    $env:DBREEZE_REFERENCE_SHA256 = if ($Interop) { $Interop.Hooks.Hash } else {
        (Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
    }
    $env:DBREEZE_NET_CRASH_AT=$null
    $env:DBREEZE_CRASH_AT=$null
    if($isVector){
        # Build both control states from successful commits in the pinned DLL.
        $logical=@{}
        $records=@{}
        foreach($op in 'before','after'){
            $write=if($op -eq 'before'){'seed'}else{'edit'}
            dotnet $oracle vector "ext-$write" "$root/control" false
            if($LASTEXITCODE){throw "Vector reference $write failed"}
            $observed=dotnet $oracle vector "ext-$op" "$root/control" false
            if($LASTEXITCODE -or $observed.Count -ne 58){throw "Vector reference $op failed"}
            $logical[$op]=$observed -join "`n"
            $raw=dotnet $oracle vector ext-raw "$root/control" false
            $count=if($op -eq 'before'){266}else{334}
            if($LASTEXITCODE -or $raw.Count -ne $count){throw "Vector reference rows differ $op"}
            $records[$op]=$raw -join "`n"
        }
    }
    foreach($runtime in 'net','rust'){
        $other=if($runtime -eq 'net'){'rust'}else{'net'}
        $late=if($runtime -eq 'net'){'journal.committed','journal.participant-finalized'}else{'journal','finalized'}
        $early=if($runtime -eq 'net'){
            'storage.rollback.flushed','storage.active-marker.flushed','transaction.participant-prepared','journal.before-commit-marker'
        }else{'undo','marker','patch','root','data'}
        $source="$root/$runtime-source"
        Invoke-PairAction $other create $source
        Invoke-PairAction $runtime base $source
        $noCrash="$root/$runtime-normal"
        Copy-Item -LiteralPath $source -Destination $noCrash -Recurse
        Invoke-PairAction $runtime edit $noCrash
        Invoke-PairAction $other verify $noCrash
        Write-Output "PASS $runtime $Scenario normal commit read by $other"
        if($isPartial){
            $single="$root/$runtime-single"
            Invoke-PairAction $runtime create $single
            Invoke-PairAction $runtime edit $single
            Invoke-PairAction $other verify $single
            Write-Output "PASS $runtime $Scenario created and edited read by $other"
        }
        foreach($phase in $early+$late){
            $folder="$root/$runtime-$phase"
            Copy-Item -LiteralPath $source -Destination $folder -Recurse
            if($runtime -eq 'net'){$env:DBREEZE_NET_CRASH_AT=$phase}else{$env:DBREEZE_CRASH_AT=$phase}
            Invoke-PairAction $runtime edit $folder 86
            $env:DBREEZE_NET_CRASH_AT=$null
            $env:DBREEZE_CRASH_AT=$null
            if($isClean){Confirm-CleanParticipant $source $folder ($phase -in 'journal','journal.committed')}
            $check=if($late -contains $phase){'verify'}else{'base'}
            Invoke-PairAction $other $check $folder
            Invoke-PairAction $runtime $check $folder
            if($isClean){Confirm-CleanParticipant $source $folder $false}
            Write-Output "PASS $runtime $Scenario crash $phase $check"
        }
    }
    foreach($phase in 'restore-record','restore-synced'){
        $folder="$root/resume-$phase"
        Copy-Item -LiteralPath "$root/net-source" -Destination $folder -Recurse
        $env:DBREEZE_NET_CRASH_AT='journal.before-commit-marker'
        Invoke-PairAction net edit $folder 86
        $env:DBREEZE_NET_CRASH_AT=$null
        $env:DBREEZE_CRASH_AT=$phase
        Invoke-PairAction rust base $folder 86
        $env:DBREEZE_CRASH_AT=$null
        Invoke-PairAction net base $folder
        Invoke-PairAction rust base $folder
        Write-Output "PASS .NET crash, interrupted Rust recovery $phase, .NET recovery"
    }
}finally{
    $env:DBREEZE_REFERENCE_SHA256=$priorHash
    $env:DBREEZE_NET_CRASH_AT=$priorNet
    $env:DBREEZE_CRASH_AT=$priorRust
}
