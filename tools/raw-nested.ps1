param([string]$LinuxFolder,[string[]]$Loader,[ValidateRange(1,8)][int[]]$Widths=(1..8),[switch]$WidthsOnly,[switch]$WithHistory)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/raw_nested_probe/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    if ($WithHistory -and !$WidthsOnly) { & ./tools/build-oracle.ps1 -Reference 1.143 }
    & ./tools/build-oracle.ps1 -Reference 1.149
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Nested library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/raw_nested_probe.rs -o "$folder/raw_nested_probe.exe"
    if($LASTEXITCODE){throw 'Nested test build failed'}
}
$oracle='.artifacts/oracle/bin/Oracle/release/Oracle.dll'
$current='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Invoke-RawProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        if ($Action -in 'seed','change','read-seed','read-changed') {
            dotnet $current nested-width $Action $Path $width
        }else{
            dotnet $oracle raw-nested $Action $Path $width
        }
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/raw_nested_probe" $Action $Path $width
    }else{
        & "$folder/raw_nested_probe.exe" $Action $Path $width
    }
    $expected=0
    if($LASTEXITCODE -ne $expected){throw "Nested test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-TrieResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        throw "Trie mismatch for $TestName in $folder"
    }
}
dotnet $current nested-width $folder
if ($LASTEXITCODE) {throw "NestedPointerWidthTests failed in $folder"}
Write-Output 'PASS DBreeze 1.149 nested roots, rollback, direct links and mixed-width rejection'
foreach ($width in $Widths) {
    foreach ($case in 'NRN','RNR','RRN','NNR') {
        $db="$folder/width-$width-$case"
        Invoke-RawProbe $case[0] seed $db
        Invoke-RawProbe $case[1] read-seed $db
        Invoke-RawProbe $case[1] change $db
        Invoke-RawProbe $case[2] read-changed $db
        Write-Output "PASS 1.149 nested exchange $case master width $width"
    }
}
if ($WidthsOnly -or !$WithHistory) {return}
# DBreeze.Net8 1.143.2026.1203 writes a new child using the master's
# width, then reopens it using five bytes. See net8-observations.md.
$childCounts=@('','5979140709','23356018','91234','356','1','10808639105689190400','42221246506598400','164926744166400')
foreach($width in $Widths){
    $db="$folder/child-empty-$width"
    Invoke-RawProbe N child-empty $db
    Compare-TrieResult "empty-$width" 'child 0 -' @(Invoke-RawProbe R child-read $db)
    Invoke-RawProbe R child-write $db
    Compare-TrieResult "insert-$width" 'child 1 one' @(Invoke-RawProbe N child-read $db)
    Invoke-RawProbe R child-change $db
    Compare-TrieResult "update-$width" 'child 1 two' @(Invoke-RawProbe N child-read $db)

    $db="$folder/child-rust-$width"
    Invoke-RawProbe R child-write $db
    Compare-TrieResult "before-$width" 'child 1 one' @(Invoke-RawProbe N child-read $db)
    Invoke-RawProbe N child-change $db
    Compare-TrieResult "after-$width" 'child 1 two' @(Invoke-RawProbe R child-read $db)
    Compare-TrieResult "reopen-$width" 'child 1 two' @(Invoke-RawProbe N child-read $db)

    $db="$folder/child-net-$width"
    Invoke-RawProbe N child-write $db
    if($width -eq 5){
        Compare-TrieResult "base-$width" 'child 1 one' @(Invoke-RawProbe N child-read $db)
        Compare-TrieResult "import-$width" 'child 1 one' @(Invoke-RawProbe R child-read $db)
    }else{
        Compare-TrieResult "known-defect-$width" "child $($childCounts[$width]) -" @(Invoke-RawProbe N child-read $db)
        Compare-TrieResult "malformed-$width" 'rejected' @(Invoke-RawProbe R child-reject $db)
    }
    Write-Output "PASS direct child root, master width $width, three exchanges"
    foreach($case in 'RN','NR'){
        $db="$folder/stage-$width-$case"
        Invoke-RawProbe $case[0] stage $db
        $result=Invoke-RawProbe $case[1] staged $db
        if($result -cne 'staged 0102=06,01020304=04,01020305=05'){throw "Staged root mismatch for $width $case"}
    }
    Write-Output "PASS direct node staging width $width, two exchanges"
}
$width=5
$base=@('parent 04 192 000000','outer 3 one два other 0','deep -4=nested')
$edited=@('parent 04 256 000000','outer 2 replacement - other 1','deep -4=edited,8=added')
foreach($case in 'NNR','NRN','RNR','RRN'){
    $db="$folder/raw-nested-$case"
    Invoke-RawProbe $case[0] create $db
    Compare-TrieResult "$case-before" $base @(Invoke-RawProbe $case[1] base $db)
    Invoke-RawProbe $case[1] rollback $db
    Compare-TrieResult "$case-rollback" $base @(Invoke-RawProbe $case[2] base $db)
    Invoke-RawProbe $case[1] extend $db
    Compare-TrieResult "$case-after" $edited @(Invoke-RawProbe $case[2] check $db)
    Write-Output "PASS raw nested $case, two levels, sibling slots, parent relocation, rollback"
}
