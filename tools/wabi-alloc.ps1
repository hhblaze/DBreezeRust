param([switch]$Compare0400,[string[]]$Baseline)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Measure-WabiAllocations([string]$Label,[string]$Library){
    $counter="$PWD/.artifacts/bench-alloc/release"
    $exe="$dir/$Label.exe"
    rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/wabi-alloc.rs -o $exe
    if($LASTEXITCODE){throw "Instrumented build failed $Label"}
    $report="$dir/$Label.csv"
    'phase,trial,count,bytes'|Set-Content $report
    & $exe|Add-Content $report
    if($LASTEXITCODE){throw "Counter failed $Label"}
    $data=Import-Csv $report
    $groups=@($data|Group-Object -Property phase)
    if((($groups.Name | Sort-Object) -join ',') -ne 'batch,clear,insert,replace,same'){throw 'Missing WABI operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        if($rows|Where-Object {[long]$_.count -ne 10000 -or [long]$_.bytes -le 0}){throw 'Wrong document count or empty sample'}
        $all=@($rows|ForEach-Object {[long]$_.bytes}|Sort-Object)
        Write-Output "$Label $($group.Name) $($all[2]) bytes ($($all[0])..$($all[4]))"
    }
}
if($Compare0400){
    $archive=".artifacts/dist/0.40.0/dbreeze-0.40.0-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $archive).Hash -ne (Get-Content "$archive.sha256").Split(' ')[0]){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $archive -DestinationPath "$dir/old"
    Measure-WabiAllocations old "$dir/old"
}
$index=0
foreach($path in $Baseline){
    $library=(Resolve-Path -LiteralPath $path).Path
    $label="baseline$index"
    $hash=(Get-FileHash -LiteralPath "$library/libdbreeze.rlib" -Algorithm SHA256).Hash
    Write-Output "$label $library SHA-256 $hash"
    Measure-WabiAllocations $label $library
    $index++
}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current WABI library build failed'}
Measure-WabiAllocations current '.artifacts/target/release'
