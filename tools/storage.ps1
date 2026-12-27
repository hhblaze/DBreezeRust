param([string]$LinuxFolder,[string[]]$Loader,[ValidateRange(1,8)][int[]]$Widths=(1..8))
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
if($LinuxFolder){
    $folder=$LinuxFolder
    $cases="$folder/storage_cases"
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
}else{
    $folder=".artifacts/storage/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Storage library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/storage.rs -o "$folder/storage.exe"
    if($LASTEXITCODE){throw 'Storage test build failed'}
    $prefix=@()
    $cases="$folder/storage_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/storage_cases.rs -o $cases
    if($LASTEXITCODE){throw 'Storage comparison build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
dotnet $oracle storage-contract
if($LASTEXITCODE){throw '1.149 storage contract tests failed'}
function Invoke-StorageProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle storage $Action $Path $width
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/storage" $Action $Path $width
    }else{
        & "$folder/storage.exe" $Action $Path $width
    }
    $expected=if($Action -eq 'crash'){86}else{0}
    if($LASTEXITCODE -ne $expected){throw "Storage test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-StorageResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        throw "Storage mismatch for $TestName in $folder"
    }
}
foreach($width in $Widths){
    foreach($medium in 'memory','disk'){
        $test="storage-$width-$medium"
        $net=Invoke-StorageProbe N $medium "$folder/$test-net"
        $rust=Invoke-StorageProbe R $medium "$folder/$test-rust"
        Compare-StorageResult $test $net $rust
    }
    $active=@{}
    foreach($case in 'NRN','RNR','RRN','NNR'){
        $db="$folder/storage-$width-$case"
        $base=Invoke-StorageProbe $case[0] create $db
        if($case -in 'NRN','RNR'){
            $before=Invoke-StorageProbe $case[0] crash $db
            Compare-StorageResult "crash-$width-$case" $base $before
            $active[$case]=foreach($suffix in '','.rol','.rhp'){
                (Get-FileHash -LiteralPath "$db/10000001$suffix").Hash
            }
            Invoke-StorageProbe $case[1] recovered $db | Out-Null
            Invoke-StorageProbe $case[0] recovered $db | Out-Null
        }
        $summary=Invoke-StorageProbe $case[1] extend $db
        if($summary.Count -ne 2 -or $summary[0] -cne $base){throw "Unexpected base state $db"}
        Invoke-StorageProbe $case[2] verify $db | Out-Null
        $log=Invoke-StorageProbe $case[1] replace $db
        $log+=Invoke-StorageProbe $case[2] check-replace $db
        if($log.Count -ne 3){throw "Missing replacement results in $db"}
        if($case -eq 'NRN'){$replacement=$log}
        else{Compare-StorageResult "replace-$width-$case" $replacement $log}
    }
    Compare-StorageResult "prepared-files-$width" $active['NRN'] $active['RNR']
    Write-Output "PASS StorageLayer width $width, disk and memory, four exchanges with two replacements each, two abrupt exits and three prepared file hashes"
}
python -B tools/storage_cases.py $oracle $cases @prefix
if($LASTEXITCODE){throw "Storage observations failed in $folder"}
