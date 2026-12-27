param([string]$LinuxFolder,[string[]]$Loader,[ValidateRange(1,8)][int[]]$Widths=(1..8),[switch]$LongBatchesOnly,[switch]$RestoreOnly,[switch]$PrefixesOnly,[switch]$RemovalsOnly,[switch]$SiblingsOnly,[switch]$ClearOnly,[switch]$DirectOnly,[switch]$RowsOnly,[switch]$PartialOnly,[switch]$BlockAddressesOnly,[switch]$CrudOnly,[switch]$ParticipantsOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
function Test-RowLinks {
    if (!$LinuxFolder) {
        dotnet $oracle row-links $folder
        if ($LASTEXITCODE) {throw "RowLinkReassignmentTests failed in $folder"}
        $accessors = dotnet $oracle accessors
        if ($LASTEXITCODE -or ($accessors -join "`n") -cne ((Get-Content tests/accessors.txt) -join "`n")) {
            throw 'Property, link or event behavior differs'
        }
        Write-Output 'PASS DBreeze 1.149 RowLinkReassignmentTests and accessors'
        $cases="$folder/row_cases.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/row_cases.rs -o $cases
        if($LASTEXITCODE){throw 'Row comparison build failed'}
    }
    python -B tools/row_cases.py $oracle $cases @prefix
    if($LASTEXITCODE){throw "Row observations failed in $folder"}
}
if($DirectOnly) {
    & ./tools/build-oracle.ps1 -Reference 1.149
    $folder="$PWD/.artifacts/trie/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    $observed=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll direct-reads $folder
    if ($LASTEXITCODE) {throw "Direct read reference failed in $folder"}
    $expected=foreach($storage in 'MEMORY','DISK'){
        foreach($protocol in 0,1){
            foreach($phase in 'draft','committed'){
                "$storage $protocol $phase EE EE short short"
            }
        }
    }
    if (($observed -join "`n") -cne ($expected -join "`n")) {
        $observed | Set-Content "$folder/direct-reads.txt"
        throw "Unexpected partial or repeated full read in $folder"
    }
    Write-Output 'PASS DBreeze 1.149 DirectReadContracts, DirectTruncatedValue and 8 partial read cases'
    cargo test --locked --offline --test direct_reads
    if ($LASTEXITCODE) {throw 'Rust direct read regressions failed'}
    return
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if($LinuxFolder){
    $folder=$LinuxFolder
    $cases="$folder/row_cases"
    $iterations="$folder/iteration_cases"
    $participants="$folder/participant_cases"
    $mutation="$folder/mutation_cases"
    $partial="$folder/partial_cases"
    $crud="$folder/crud_cases"
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
}else{
    $folder=".artifacts/trie/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Trie library build failed'}
    $prefix=@()
}
function Test-ManualParticipants {
    if (!$LinuxFolder) {
        $participants="$folder/participant_cases.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/participant_cases.rs -o $participants
        if($LASTEXITCODE){throw 'Participant comparison build failed'}
        $order="$folder/order"
        dotnet $oracle transaction-order "$order/release"
        if($LASTEXITCODE){throw "TransactionalCommitOrderTests failed in $folder"}
        if ($ParticipantsOnly) {
            & ./tools/build-hooks.ps1
            $previous=$env:DBREEZE_REFERENCE_SHA256
            try {
                $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash .artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll).Hash
                dotnet .artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll transaction-order "$order/hooks"
                if($LASTEXITCODE){throw "Interrupted manual commit tests failed in $folder"}
            } finally {
                $env:DBREEZE_REFERENCE_SHA256=$previous
            }
        }
        python -B tools/participant_cases.py --files $oracle $participants $order
        if($LASTEXITCODE){throw "Participant exchange failed in $folder"}
    }
    python -B tools/participant_cases.py $oracle $participants @prefix
    if($LASTEXITCODE){throw "Participant observations failed in $folder"}
}
if($ParticipantsOnly){
    Test-ManualParticipants
    if (!$LinuxFolder) {
        cargo test --locked --offline --all-features --lib storage::manual_failure
        if($LASTEXITCODE){throw 'Manual commit retry tests failed'}
        cargo test --locked --offline --all-features --test participants --test direct_trie --test journal_concurrency --test raw_nested --test storage_layer
        if($LASTEXITCODE){throw 'Participant tests failed'}
    }
    return
}
function Test-PartialUpdates {
    if (!$LinuxFolder) {
        dotnet $oracle partial-overwrite $folder
        if ($LASTEXITCODE) {throw "PartialOverwriteTests failed in $folder"}
        Write-Output 'PASS DBreeze 1.149 partial overwrite, reservation, parent migration and writer lifetime'
        $partial="$folder/partial_cases.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/partial_cases.rs -o $partial
        if($LASTEXITCODE){throw 'Partial comparison build failed'}
    }
    python -B tools/partial_cases.py $oracle $partial @prefix
    if($LASTEXITCODE){throw "Partial observations failed in $folder"}
}
function Test-RawCrud([switch]$Blocks) {
    if (!$LinuxFolder) {
        $crud="$folder/crud_cases.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/crud_cases.rs -o $crud
        if($LASTEXITCODE){throw 'CRUD comparison build failed'}
    }
    if (!$Blocks) {
        dotnet $oracle write-validation $folder
        if($LASTEXITCODE){throw 'WriteValidationTests failed'}
        dotnet $oracle empty-keys $folder
        if($LASTEXITCODE){throw 'EmptyKeyTraversalTests failed'}
        Write-Output 'PASS DBreeze 1.149 WriteValidationTests and EmptyKeyTraversalTests'
    }
    $options=@()
    if($Blocks){$options+='--blocks'}
    python -B tools/crud_cases.py @options $oracle $crud @prefix
    if($LASTEXITCODE){throw "CRUD observations failed in $folder"}
}
if ($CrudOnly) {
    Test-RawCrud
    return
}
if ($BlockAddressesOnly) {
    Test-RawCrud -Blocks
    return
}
if ($PartialOnly) {
    Test-PartialUpdates
    return
}
if ($RowsOnly) {
    Test-RowLinks
    return
}
if (!$LinuxFolder) {
    $mutation="$folder/mutation_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/mutation_cases.rs -o $mutation
    if($LASTEXITCODE){throw 'Mutation comparison build failed'}
}
if($ClearOnly){
    python -B tools/mutation_cases.py --clear $oracle $mutation @prefix
    if($LASTEXITCODE){throw "Recreation comparison failed in $folder"}
    return
}
if($SiblingsOnly){
    python -B tools/mutation_cases.py --siblings $oracle $mutation @prefix
    if($LASTEXITCODE){throw "SelectDirect sibling comparison failed in $folder"}
    return
}
if($RemovalsOnly){
    python -B tools/mutation_cases.py --runs $oracle $mutation @prefix
    if($LASTEXITCODE){throw "SelectDirect removal and reservation comparison failed in $folder"}
    return
}
if($PrefixesOnly){
    python -B tools/mutation_cases.py --prefixes $oracle $mutation @prefix
    if($LASTEXITCODE){throw "SelectDirect prefix comparison failed in $folder"}
    return
}
if($RestoreOnly){
    python -B tools/mutation_cases.py --restore-current $oracle $mutation @prefix
    if($LASTEXITCODE){throw "Table replacement comparison failed in $folder"}
    return
}
python -B tools/mutation_cases.py --long-batches $oracle $mutation @prefix
if($LASTEXITCODE){throw "MEMORY batch comparison failed in $folder"}
if($LongBatchesOnly){return}
if(!$LinuxFolder){
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/trie.rs -o "$folder/trie.exe"
    if($LASTEXITCODE){throw 'Trie test build failed'}
    $iterations="$folder/iteration_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/iteration_cases.rs -o $iterations
    if($LASTEXITCODE){throw 'Iteration comparison build failed'}
}
function Invoke-TrieProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle trie $Action $Path $width
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/trie" $Action $Path $width
    }else{
        & "$folder/trie.exe" $Action $Path $width
    }
    $expected=if($Action -in 'crash','relocate-crash'){86}else{0}
    if($LASTEXITCODE -ne $expected){throw "Trie test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-TrieResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        throw "Trie mismatch for $TestName in $folder"
    }
}
foreach($width in $Widths){
    if($width -eq 5){
        Invoke-TrieProbe R restore-count "$folder/restore-count-$([guid]::NewGuid())"
    }
    $reference=@{}
    foreach($case in 'NNR','NRN','RNR','RRN'){
        $db="$folder/clear-$width-$case"
        $log=@(Invoke-TrieProbe $case[0] clear-seed $db
            Invoke-TrieProbe $case[1] clear-refill $db
            Invoke-TrieProbe $case[2] clear-check $db)
        if($log.Count -ne 6){throw "Missing clear results $case width $width"}
        if($case -eq 'NNR'){$reference['clear']=$log}
        else{Compare-TrieResult "clear-$case-$width" $reference['clear'] $log}
        $db="$folder/relocate-$width-$case"
        $log=@(Invoke-TrieProbe $case[0] relocate-seed $db
            Invoke-TrieProbe $case[1] relocate-change $db
            Invoke-TrieProbe $case[2] relocate-check $db)
        if($log.Count -ne 6){throw "Missing replacement results $case width $width"}
        if($case -eq 'NNR'){$reference['moved']=$log}
        else{Compare-TrieResult "moved-$case-$width" $reference['moved'] $log}
    }
    foreach($case in 'NRN','RNR'){
        $db="$folder/relocate-crash-$width-$case"
        $before=Invoke-TrieProbe $case[0] relocate-seed $db
        Invoke-TrieProbe $case[0] relocate-crash $db
        $marker=[IO.File]::ReadAllBytes((Resolve-Path -LiteralPath "$db/10000001.rhp").Path)
        if($marker.Length -ne 8 -or $marker[0] -ne 128 -or !($marker[1..7] -ne 0)){throw "No pending relocation rollback in $db"}
        foreach($engine in $case[1],$case[2]){
            $after=Invoke-TrieProbe $engine relocate-base $db
            Compare-TrieResult "moved-rollback-$case-$engine-$width" $before $after
            if([Convert]::ToHexString([IO.File]::ReadAllBytes((Resolve-Path -LiteralPath "$db/10000001.rhp").Path)) -ne '8000000000000000'){throw "Uncleared relocation marker $db"}
        }
    }
    foreach($case in 'NR','RN'){
        $db="$folder/root-$width-$case"
        $log=Invoke-TrieProbe $case[0] root $db
        if($log.Count -ne 99){throw "Missing root results $case width $width"}
        $log+=Invoke-TrieProbe $case[1] check-root $db
        if($case -eq 'NR'){$reference['root']=$log}
        else{Compare-TrieResult "root-$width" $reference['root'] $log}
    }
    $expected=Invoke-TrieProbe N iterations "$folder/iterations-$width-N"
    $actual=Invoke-TrieProbe R iterations "$folder/iterations-$width-R"
    if($expected.Count -ne 74){throw "Missing iterator rows for width $width"}
    Compare-TrieResult "iterations-$width" $expected $actual
    foreach($case in 'NNR','NRN','RNR','RRN'){
        $db="$folder/trie-$width-$case"
        $summary=@(Invoke-TrieProbe $case[0] create $db
            Invoke-TrieProbe $case[1] extend $db
            Invoke-TrieProbe $case[2] verify $db)
        if($summary.Count -ne 37){throw "Missing trie rows $case ($($summary.Count))"}
        if($case -eq 'NNR'){$reference['rows']=$summary}
        else{Compare-TrieResult "$case-$width" $reference['rows'] $summary}
    }
    foreach($mode in 'rollback','crash'){
        foreach($case in 'NRN','RNR'){
            $db="$folder/trie-$mode-$width-$case"
            Invoke-TrieProbe $case[0] create $db | Out-Null
            $log=Invoke-TrieProbe $case[0] $mode $db
            if($mode -eq 'crash'){
                $marker=[IO.File]::ReadAllBytes((Resolve-Path -LiteralPath "$db/10000001.rhp").Path)
                if($marker.Length -ne 8 -or $marker[0] -ne 128 -or !($marker[1..7] -ne 0)){throw "No pending rollback in $db"}
            }
            $log+=Invoke-TrieProbe $case[1] base $db
            $log+=Invoke-TrieProbe $case[0] base $db
            if([Convert]::ToHexString([IO.File]::ReadAllBytes((Resolve-Path -LiteralPath "$db/10000001.rhp").Path)) -ne '8000000000000000'){throw "Uncleared marker $db"}
            if($case -eq 'NRN'){$reference[$mode]=$log}
            else{Compare-TrieResult "$mode-$width" $reference[$mode] $log}
        }
    }
    foreach($case in 'NR','RN'){
        $db="$folder/blocks-$width-$case"
        $log=Invoke-TrieProbe $case[0] blocks $db
        $log+=Invoke-TrieProbe $case[1] check-blocks $db
        if($case -eq 'NR'){$reference['blocks']=$log}
        else{Compare-TrieResult "blocks-$width" $reference['blocks'] $log}
    }
    Write-Output "PASS LTrie width $width, four clear/refill exchanges, four replacement exchanges and two replacement crashes, four exchanges, 14 scans, two prepared rollbacks, two abrupt exits, two block exchanges, 74 iterator and participant checks, 99 root and cache results plus cross-read"
}
Test-RowLinks
python tools/iteration_cases.py $oracle $iterations @prefix
if($LASTEXITCODE){throw "Iteration observations failed in $folder"}
Test-ManualParticipants
Test-RawCrud
Test-PartialUpdates
python tools/mutation_cases.py $oracle $mutation @prefix
if($LASTEXITCODE){throw "Mutation observations failed in $folder"}
