param([switch]$Compare0520,[string]$Archive='.artifacts/dist/0.52.0/dbreeze-0.52.0-x86_64-pc-windows-msvc.zip')
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
& ./tools/build-oracle.ps1
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}

function Measure-MemoryBytes([string]$Label,[string]$Library){
    $report="$dir/$Label.csv"
    'count,op,trial,bytes'|Set-Content $report
    if($Label -eq 'net'){
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll memory-allocations|Add-Content $report
    }else{
        $counter="$PWD/.artifacts/bench-alloc/release"
        $exe="$dir/$Label.exe"
        rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/memory-alloc.rs -o $exe
        if($LASTEXITCODE){throw "Instrumented build failed $Label"}
        & $exe|Add-Content $report
    }
    if($LASTEXITCODE){throw "Measurement failed $Label"}
    $groups=@(Import-Csv $report|Group-Object -Property count,op)
    if($groups.Count -ne 9){throw 'Missing memory operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        $bytes=@($rows|ForEach-Object {[long]$_.bytes}|Sort-Object)
        if($Label -eq 'current' -and $bytes[4] -gt 32768){
            throw "Unexpected copy of memory index or payload $($group.Name)"
        }
        Write-Output "$Label $($group.Name) allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4]))"
    }
}

if($Compare0520){
    if((Get-FileHash $Archive).Hash -ne 'ce7f90b12d7cc33b4bbbf3727eafb818baa463496d5118bef9bb6f5ec41386a5'){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $Archive -DestinationPath "$dir/baseline"
    Measure-MemoryBytes old "$dir/baseline"
}
Measure-MemoryBytes net
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current library build failed'}
Measure-MemoryBytes current '.artifacts/target/release'
