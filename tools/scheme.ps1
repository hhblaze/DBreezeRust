param([string]$LinuxFolder,[string[]]$Loader)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/scheme/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Scheme library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/scheme_probe.rs -o "$folder/scheme.exe"
    if($LASTEXITCODE){throw 'Scheme test build failed'}
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/scheme_cases.rs -o "$folder/scheme_cases.exe"
    if($LASTEXITCODE){throw 'Scheme cases build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if($LinuxFolder){
    python -B tools/scheme_cases.py $oracle "$folder/scheme_cases" wsl.exe -d Ubuntu-24.04 --exec @Loader
}else{
    python -B tools/scheme_cases.py $oracle "$folder/scheme_cases.exe"
}
if($LASTEXITCODE){throw 'Scheme cases differ'}
if(!$LinuxFolder){
    dotnet $oracle maintenance-race
    if($LASTEXITCODE){throw 'Review the reference active table behavior'}
}
function Invoke-SchemeProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle scheme $Action $Path
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/scheme_probe" $Action $Path
    }else{
        & "$folder/scheme.exe" $Action $Path
    }
    if($LASTEXITCODE){throw "Scheme test failed $Engine $Action $Path"}
}
function Compare-SchemeResult([string]$CaseName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$CaseName-reference.txt"
        $Actual | Set-Content "$folder/$CaseName-result.txt"
        throw "Scheme snapshots differ for $CaseName in $folder"
    }
}
$net=Invoke-SchemeProbe N memory "$folder/ram-net"
$rust=Invoke-SchemeProbe R memory "$folder/ram-rust"
Compare-SchemeResult memory $net $rust
Write-Output "PASS memory Scheme $($net.Count) observations"
$actions='create','edit','verify'
$expected=@{}
foreach($action in $actions){
    $expected[$action]=Invoke-SchemeProbe N $action "$folder/scheme-net"
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $actual=Invoke-SchemeProbe $case[$i] $action "$folder/scheme-$case"
        Compare-SchemeResult "$case-$action" $expected[$action] $actual
    }
    Write-Output "PASS $case Scheme replacement, active destination cache, deletion, alternate location and path"
}
