param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/ibp/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    cargo build --offline --locked --lib --features crash-tests
    if($LASTEXITCODE){throw 'IBP library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/backup.rs -o "$folder/backup.exe"
    if($LASTEXITCODE){throw 'IBP test build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/backup_cases.rs -o "$folder/backup_cases.exe"
    if($LASTEXITCODE){throw 'IBP case build failed'}
    python tools/backup_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll "$folder/backup_cases.exe"
    if($LASTEXITCODE){throw 'IBP case mismatch'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Invoke-BackupProbe([char]$Engine,[string]$Action,[string]$Path,[string]$Archives,[int]$Expected=0) {
    if($Engine -eq 'N'){
        dotnet $oracle ibp $Action $Path $Archives
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/backup" $Action $Path $Archives
    }else{
        & "$folder/backup.exe" $Action $Path $Archives
    }
    if($LASTEXITCODE -ne $Expected){throw "IBP test failed $Engine $Action $Path (exit $LASTEXITCODE, expected $Expected)"}
}
function Compare-Backup([string]$TestName,[string]$Archives,[string]$Expected){
    $net="$folder/$TestName-net"
    $rust="$folder/$TestName-rust"
    $n=@(Invoke-BackupProbe N restore $net $Archives)
    $r=@(Invoke-BackupProbe R restore $rust $Archives)
    if($n.Count -lt 3 -or $n[0] -ne '0 0' -or $n[-2] -ne '100 0' -or $n[-1] -ne '100 1' -or ($n -join ',') -cne ($r -join ',')){
        throw "IBP progress mismatch $TestName ($n) ($r)"
    }
    $netFiles=Get-ChildItem -File $net | Sort-Object Name | ForEach-Object {$_.Name+' '+(Get-FileHash $_.FullName).Hash}
    $rustFiles=Get-ChildItem -File $rust | Sort-Object Name | ForEach-Object {$_.Name+' '+(Get-FileHash $_.FullName).Hash}
    if(($netFiles -join ',') -cne ($rustFiles -join ',')){throw "IBP physical mismatch $TestName in $folder"}
    Invoke-BackupProbe N $Expected $rust $Archives
    Invoke-BackupProbe R $Expected $net $Archives
    Write-Output "PASS IBP $TestName $($n.Count) notifications $($netFiles.Count) restored files"
}
foreach($case in 'NNR','NRN','RNR','RRN'){
    $db="$folder/ibp-$case"
    $archive="$db-archive"
    Invoke-BackupProbe $case[0] create $db $archive
    $first=Get-ChildItem -File $archive -Filter 'dbreeze_ibp_*.ibp'
    if(!$first.Count){throw 'IBP stream missing'}
    $length=($first | Measure-Object Length -Sum).Sum
    Compare-Backup "ibp-$case-base" $archive base
    Invoke-BackupProbe $case[1] extend $db $archive
    $second=Get-ChildItem -File $archive -Filter 'dbreeze_ibp_*.ibp'
    if(($second | Measure-Object Length -Sum).Sum -le $length){throw 'IBP stream not extended'}
    Invoke-BackupProbe $case[2] verify $db $archive
    Compare-Backup "ibp-$case-final" $archive verify
}
if(!$LinuxFolder){
    & ./tools/build-hooks.ps1
    $oracle='.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll'
    $priorHash=$env:DBREEZE_REFERENCE_SHA256
    $priorNet=$env:DBREEZE_NET_CRASH_AT
    $priorRust=$env:DBREEZE_CRASH_AT
    try {
        $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
        foreach($runtime in 'N','R'){
            $other=if($runtime -eq 'N'){'R'}else{'N'}
            foreach($phase in 'backup.record.written','backup.flushed'){
                $case="ibp-$runtime-$phase"
                $db="$folder/$case"
                $archive="$db-archive"
                Invoke-BackupProbe $other create $db $archive
                if($runtime -eq 'N'){$env:DBREEZE_NET_CRASH_AT=$phase}else{$env:DBREEZE_CRASH_AT=$phase}
                Invoke-BackupProbe $runtime extend $db $archive 86
                $env:DBREEZE_NET_CRASH_AT=$null
                $env:DBREEZE_CRASH_AT=$null
                Compare-Backup $case $archive base
                Invoke-BackupProbe $other base $db $archive
            }
        }
    }finally{
        $env:DBREEZE_REFERENCE_SHA256=$priorHash
        $env:DBREEZE_NET_CRASH_AT=$priorNet
        $env:DBREEZE_CRASH_AT=$priorRust
    }
}
