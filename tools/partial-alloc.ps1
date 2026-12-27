param([switch]$Compare0470,[string]$Archive='.artifacts/dist/0.47.0/dbreeze-0.47.0-x86_64-pc-windows-msvc.zip')
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
& ./tools/dotnet-env.ps1
& ./tools/build-oracle.ps1
dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll partial-range-contract "$dir/contract"
if($LASTEXITCODE){throw 'PartialRangeTests failed'}
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}

function Measure-PartialBytes([string]$Label,[string]$Library){
    $report="$dir/$Label.csv"
    'size,op,trial,bytes,patch,commit'|Set-Content $report
    if($Label -eq 'net'){
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll partial-allocations "$dir/$Label"|Add-Content $report
    }else{
        $counter="$PWD/.artifacts/bench-alloc/release"
        $exe="$dir/$Label.exe"
        rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/partial-alloc.rs -o $exe
        if($LASTEXITCODE){throw "Instrumented build failed $Label"}
        & $exe "$dir/$Label"|Add-Content $report
    }
    if($LASTEXITCODE){throw "Measurement failed $Label"}
    $groups=@(Import-Csv $report|Group-Object -Property size,op)
    if($groups.Count -ne 8){throw 'Missing partial operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        foreach($row in $rows){
            if([long]$row.patch -lt 0 -or [long]$row.commit -lt 0 -or [long]$row.bytes -ne ([long]$row.patch+[long]$row.commit)){
                throw 'Partial write allocation totals do not match'
            }
        }
        $bytes=@($rows|ForEach-Object {[long]$_.bytes}|Sort-Object)
        $patch=@($rows|ForEach-Object {[long]$_.patch}|Sort-Object)
        $commit=@($rows|ForEach-Object {[long]$_.commit}|Sort-Object)
        Write-Output "$Label $($group.Name) allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4])) patch=$($patch[2]) commit=$($commit[2])"
    }
}

if($Compare0470){
    if((Get-FileHash $Archive).Hash -ne '08d1bb26192f0148c5ba1eb8d7a786cfeaf7303e80a1087f55424b7b7789c76b'){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $Archive -DestinationPath "$dir/baseline"
    Measure-PartialBytes old "$dir/baseline"
}
Measure-PartialBytes net
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current library build failed'}
Measure-PartialBytes current '.artifacts/target/release'
