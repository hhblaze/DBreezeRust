param([string]$LinuxFolder,[string[]]$Loader,[switch]$LiveOnly,[switch]$InputsOnly,[switch]$WithHistory,[switch]$RenameOnly,[switch]$UnlinkOnly,[switch]$CacheOnly,[switch]$MembersOnly)
if ($MembersOnly -and ($CacheOnly -or $LiveOnly -or $InputsOnly -or $RenameOnly -or $UnlinkOnly -or $WithHistory)) {
    throw 'Use -MembersOnly separately.'
}
if ($CacheOnly -and ($LiveOnly -or $InputsOnly -or $RenameOnly -or $UnlinkOnly -or $LinuxFolder -or $WithHistory)) {
    throw 'Use -CacheOnly separately on Windows.'
}
if ($UnlinkOnly -and ($LiveOnly -or $InputsOnly -or $RenameOnly -or $LinuxFolder -or $WithHistory)) {
    throw 'Use -UnlinkOnly separately on Windows.'
}
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if ($InputsOnly -and ($LiveOnly -or $LinuxFolder)) { throw 'Use -InputsOnly separately on Windows.' }
if ($InputsOnly -or $CacheOnly) {
    & ./tools/build-oracle.ps1 -Reference 1.149
    $folder=".artifacts/nested/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
}
elseif($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $members="$folder/nested_members"
}else{
    $folder=".artifacts/nested/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    if ($WithHistory -and !$LiveOnly) { & ./tools/build-oracle.ps1 -Reference 1.143 }
    & ./tools/build-oracle.ps1 -Reference 1.149
    . ./tools/rust-deps.ps1
    $deps = Get-DBreezeRustDependencies
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/nested_probe.rs -o "$folder/nested.exe"
    if($LASTEXITCODE){throw 'Nested test build failed'}
    $prefix=@()
    $members="$folder/nested_members.exe"
    if (!$LiveOnly -and !$RenameOnly -and !$UnlinkOnly) {
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/nested_members.rs -o $members
        if($LASTEXITCODE){throw 'Nested member build failed'}
    }
}
$current='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
$oracle=$current
$history='.artifacts/oracle/bin/Oracle/release/Oracle.dll'
function Invoke-NestedProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle nested $Action $Path
    }elseif($Engine -eq 'C'){
        dotnet $current nested $Action $Path
    }elseif($Engine -eq 'H'){
        dotnet $history nested $Action $Path
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/nested_probe" $Action $Path
    }else{
        & "$folder/nested.exe" $Action $Path
    }
    if($LASTEXITCODE){throw "Nested test failed $Engine $Action $Path"}
}
function Invoke-NestedMembers([switch]$Historical) {
    $modeArgs=@()
    $known='root 5 3 True 1=112,2=222,3=333','child 5 3 True 1=112,2=222,3=333'
    $label='current'
    if ($Historical) {
        $modeArgs=@('--history')
        $known='root 3 2 False 1=111,3=333','child 5 2 True 1=112,2=222,3=333'
        $label='history'
    }
    python -B tools/nested_members.py @modeArgs $oracle $members @prefix
    if($LASTEXITCODE){throw "Nested member observations differ in $folder"}
    function Invoke-NestedFailure([char]$Engine,[string]$Mode,[string]$Path) {
        if($Engine -eq 'N'){
            dotnet $oracle nested-persist $Mode $Path
        }elseif($LinuxFolder){
            wsl.exe -d Ubuntu-24.04 --exec @Loader $members @modeArgs $Path $Mode
        }else{
            & $members @modeArgs $Path $Mode
        }
        if($LASTEXITCODE){throw "Nested failure test $Engine $Mode $Path"}
    }
    foreach($writer in 'N','R'){
        $db="$folder/null-key-$label-$writer"
        Compare-NestedResult "null-key-$label-$writer" $known (Invoke-NestedFailure $writer write $db)
        foreach($reader in 'R','N'){
            Compare-NestedResult "null-key-$label-$writer-$reader" $known (Invoke-NestedFailure $reader read $db)
        }
    }
    if ($Historical) {
        Write-Output 'HISTORICAL 1.143 GetTable(null) followed by Commit can store two as the count for three keys.'
    } else {
        Write-Output 'PASS 1.149 rejected null keys preserve the parent, count and three committed child rows, both writers and readers'
    }
}
function Compare-NestedResult([string]$CaseName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$CaseName-reference.txt"
        $Actual | Set-Content "$folder/$CaseName-result.txt"
        throw "Nested snapshots differ for $CaseName in $folder"
    }
}
if ($MembersOnly) {
    Invoke-NestedMembers
    return
}
if (!$LiveOnly -and !$InputsOnly -and !$LinuxFolder -and !$RenameOnly -and !$UnlinkOnly) {
    dotnet $current read-cache "$folder/read-cache"
    if ($LASTEXITCODE) {throw 'CommittedReadCacheLifetimeTests failed'}
    Write-Output 'PASS DBreeze 1.149 on-demand primary and nested caches, FIFO order, version changes and disposal'
    if ($CacheOnly) {
        cargo test --locked --offline --all-features --lib --test nested point_cache
        if ($LASTEXITCODE) {throw 'Nested point cache regressions failed'}
        return
    }
}
if (!$LiveOnly -and !$InputsOnly -and !$LinuxFolder -and !$RenameOnly) {
    $referenceUnlink = Invoke-NestedProbe C unlink-memory "$folder/unlink-control"
    # V1-002 and V1-003 now share every observation, including retained handles.
    $original = '1/111/0/0 1/112/0/0 1/111/0/0'
    $restored = '2/111/0/99 1/112/0/0 2/111/0/99'
    if ($referenceUnlink.Count -ne 96 -or
        @($referenceUnlink -cmatch " before $original$").Count -ne 24 -or
        @($referenceUnlink -cmatch ' after stale stale stale$').Count -ne 10 -or
        @($referenceUnlink -cmatch " after $restored$").Count -ne 12 -or
        @($referenceUnlink -cmatch ' after 2/111/222/0 1/112/0/0 2/111/222/0$').Count -ne 2 -or
        @($referenceUnlink -cmatch ' reopen 64 1/0/222/0 0/0/0/0 0/0/0/0$').Count -ne 10) {throw 'Review nested unlink contract'}
    $reopened = @($referenceUnlink -cmatch ' reopen ')
    $actualUnlink = Invoke-NestedProbe R unlink-memory "$folder/unlink-rust"
    Compare-NestedResult 'unlink-memory' $referenceUnlink $actualUnlink
    foreach($writers in 'CR','RC','RR','CC'){
        $path="$folder/unlink-$writers"
        Invoke-NestedProbe $writers[0] unlink-seed $path
        $edited=Invoke-NestedProbe $writers[1] unlink-edit $path
        Compare-NestedResult "unlink-$writers-edit" $referenceUnlink $edited
        foreach($reader in 'C','R'){
            $read=Invoke-NestedProbe $reader unlink-read $path
            Compare-NestedResult "unlink-$writers-$reader" $reopened $read
        }
    }
    Write-Output 'PASS DBreeze 1.149 nested unlink MEMORY and A-D, 96 shared results including V1-002 and V1-003, 24 reopen results per reader and file'
    if ($UnlinkOnly) {return}
}
if (!$LiveOnly -and !$InputsOnly -and !$LinuxFolder) {
    dotnet $current write-validation "$folder/validation"
    if ($LASTEXITCODE) {throw 'WriteValidationTests failed'}
    $expectedRename = Invoke-NestedProbe C rename-memory "$folder/rename-control"
    if ($expectedRename.Count -ne 108 -or @($expectedRename -match ' before 11 22 11 22 14 25$').Count -ne 18 -or
        @($expectedRename -match ' after 11 stale 11 stale stale stale$').Count -ne 6 -or
        @($expectedRename -match ' after stale stale stale stale stale stale$').Count -ne 3 -or
        @($expectedRename -match ' after 11 22 11 22 14 25$').Count -ne 9) {throw 'Review nested rename contract'}
    $actualRename = Invoke-NestedProbe R rename-memory "$folder/rename-rust"
    Compare-NestedResult 'rename-memory' $expectedRename $actualRename
    foreach($writers in 'CR','RC','RR','CC'){
        $path="$folder/rename-$writers"
        Invoke-NestedProbe $writers[0] rename-seed $path
        $edited=Invoke-NestedProbe $writers[1] rename-edit $path
        Compare-NestedResult "rename-$writers-edit" $expectedRename $edited
        foreach($reader in 'C','R'){
            $read=Invoke-NestedProbe $reader rename-read $path
            Compare-NestedResult "rename-$writers-$reader" @($expectedRename -notmatch ' (before|after) ') $read
        }
    }
    Write-Output 'PASS DBreeze 1.149 WriteValidationTests, 108 nested rename results MEMORY and A-D, 72 reopen results per reader and file'
    if ($RenameOnly) { return }
    dotnet $current nested-reopen "$folder/reopen"
    if ($LASTEXITCODE) {throw 'NestedReopenTests or nested expansion rollback failed'}
    Write-Output 'PASS DBreeze 1.149 NestedReopenTests, RollbackRestoresNestedAddress and RollbackRestoresLateNestedAddress'
}
if (!$LiveOnly) {
    dotnet $current nested-inputs "$folder/inputs"
    if ($LASTEXITCODE) {throw "1.149 nested input tests failed in $folder"}
    Write-Output 'PASS DBreeze 1.149 NestedWriteKeyTests and NestedSlotIndexTests'
    if ($InputsOnly) {
        cargo test --locked --offline --test nested --test raw_nested --test typed_rows
        if ($LASTEXITCODE) {throw 'Nested input regressions failed'}
        return
    }
}
dotnet $current live-reads "$folder/live-reads"
if($LASTEXITCODE){throw "1.149 read visibility checks failed in $folder"}
Write-Output 'PASS DBreeze 1.149 LiveNestedReads, FreshSelectAfterRecreation, WriterPointReads'
if(!$LiveOnly){
    $net=Invoke-NestedProbe N memory "$folder/ram-net"
    $rust=Invoke-NestedProbe R memory "$folder/ram-rust"
    if($net -cnotcontains 'partial True 01050604'){throw 'Review 1.149 NestedTable.InsertPart out parameter'}
    Compare-NestedResult memory $net $rust
    Write-Output "PASS memory Nested $($net.Count) observations"
}
foreach($storage in 'memory','disk'){
    $total=0
    $controls=@{}
    foreach($variant in 'live','live-grow','live-same','live-twice','live-other','live-twice-same','live-twice-same-fresh'){
        $mode="$variant-$storage"
        $reference=Invoke-NestedProbe C $mode "$folder/$mode-current"
        $actual=Invoke-NestedProbe R $mode "$folder/$mode-rust"
        Compare-NestedResult $mode $reference $actual
        $total+=$reference.Count
        if($variant.Contains('-same') -and $reference -cnotcontains 'same x,-,d,longer,e,f,x,-,d,longer,e'){
            throw 'The previously opened slot did not refresh after commit'
        }
        if ($LiveOnly -or !$WithHistory) {continue}
        for($attempt=0;$attempt -lt 3;$attempt++){
            $expected=Invoke-NestedProbe H $mode "$folder/$mode-net-$attempt"
            $collision=$expected -cmatch '^admission [0-9]+ [0-9,]+ [0-9,]+ True$'
            if(!$collision){break}
            # An independently diagnosed collision predicts exactly the
            # unwarmed result. Verify it as well as a noncolliding epoch.
            $control=$controls[$variant.Replace('-twice','')]
            Compare-NestedResult "$mode-collision-$attempt" $control ($expected -cnotmatch '^admission ')
            Write-Output "PASS $mode .NET $collision"
        }
        if($collision){throw "No collision-free epoch for $mode"}
        $controls[$variant]=$expected
        if($variant -eq 'live-grow' -and !($expected -cmatch '^parent count 3 .* scan 1=x,3=d,7=longer,8=e reverse ')){
            throw 'Review the displaced parent root and its committed nodes'
        }
        if($variant -eq 'live-twice-same' -and $expected -cnotcontains 'same x,b,-,c,-,-,x,b,-,c,-'){
            throw 'Review the behavior after two readers visit the same path'
        }
        if($variant -in 'live-same','live-twice-same-fresh' -and $expected -cnotcontains 'same x,b,-,c,-,-,x,-,d,longer,e'){
            throw 'Review the shared prefix after the committed epoch changes'
        }
    }
    if($total -ne 73){throw "Missing live nested observations $storage"}
    Write-Output "PASS $storage Nested $total observations after a concurrent commit on 1.149"
}
if ($LiveOnly) {return}
$actions='create','edit','verify'
$expected=@{}
foreach($action in $actions){
    $expected[$action]=Invoke-NestedProbe N $action "$folder/nested-net"
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $actual=Invoke-NestedProbe $case[$i] $action "$folder/nested-$case"
        Compare-NestedResult "$case-$action" $expected[$action] $actual
    }
    Write-Output "PASS $case Nested queries, scopes, collections, updates, rollback, direct access and blocks"
}

foreach($mode in "slot-control","slot-existing","slot-first","slot-prior"){
    foreach($runtime in "R","N"){
        $db="$folder/$mode-$runtime"
        $data=Invoke-NestedProbe $runtime $mode $db
        $expect=if($mode -eq "slot-existing"){"top 1 rows=2=22,3=33"}
            else{"top 1 rows=2=22"}
        Compare-NestedResult "$mode-$runtime" $expect $data
        foreach($reader in "R","N"){
            $checked=Invoke-NestedProbe $reader slot-read $db
            Compare-NestedResult "$mode-$runtime-$reader" $expect $checked
        }
    }
}
Write-Output 'PASS DBreeze 1.149 and Rust preserve the first insertion after rollback'
foreach($mode in "slot-close-before","slot-close-after","slot-dispose-before","slot-dispose-after"){
    $db="$folder/$mode"
    Compare-NestedResult $mode 'top 1 rows=2=22' (Invoke-NestedProbe N $mode $db)
    foreach($reader in "R","N"){
        Compare-NestedResult "$mode-$reader" 'top 1 rows=2=22' (Invoke-NestedProbe $reader slot-read $db)
    }
}
Write-Output 'PASS CloseTable or Dispose around the initial .NET rollback preserves the next insert'

$actions='bulk-create','bulk-edit','bulk-verify'
$expected=@{}
foreach($action in $actions){
    $expected[$action]=Invoke-NestedProbe N $action "$folder/bulk-net"
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $actual=Invoke-NestedProbe $case[$i] $action "$folder/bulk-$case"
        Compare-NestedResult "$case-$action" $expected[$action] $actual
    }
    Write-Output "PASS $case Nested $($expected['bulk-create']) / $($expected['bulk-verify'])"
}
Invoke-NestedMembers
if (!$WithHistory) {return}
$oracle=$history
foreach($mode in "slot-first","slot-prior"){
    $db="$folder/$mode-history"
    Compare-NestedResult "$mode-history" 'top 1 rows=' (Invoke-NestedProbe H $mode $db)
    foreach($reader in 'R','H'){
        Compare-NestedResult "$mode-history-$reader" 'top 1 rows=' (Invoke-NestedProbe $reader slot-read $db)
    }
}
Write-Output 'HISTORICAL 1.143 initial nested rollback loses the next insert'
Invoke-NestedMembers -Historical
