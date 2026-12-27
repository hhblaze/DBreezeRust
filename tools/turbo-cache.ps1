param([switch]$Reverse)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
. ./tools/measure-workload.ps1
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir | Out-Null
Write-Output $dir
dotnet $oracle turbo-cache-contract "$dir/contract"
if($LASTEXITCODE){throw 'TurboCacheTests failed'}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Rust build failed'}
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
$lib="$PWD/.artifacts/target/release"
$counter="$PWD/.artifacts/bench-alloc/release"
$common=@('--edition','2024','-O','--extern',"dbreeze=$lib/libdbreeze.rlib",'-L',"dependency=$lib/deps",'tools/turbo-cache.rs')
rustc @common -o "$dir/rust.exe"
if($LASTEXITCODE){throw 'Probe build failed'}
rustc @common --cfg measure_alloc --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" -o "$dir/alloc.exe"
if($LASTEXITCODE){throw 'Allocation probe build failed'}

$order=@('net8','rust')
if($Reverse){[array]::Reverse($order)}
@("order $order",$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString,(rustc -Vv),(dotnet --list-runtimes),(Get-FileHash "$lib/libdbreeze.rlib").Hash) | Set-Content "$dir/environment.txt"
$reports=@{}
foreach($name in $order){
    $reports[$name]=if($name -eq 'rust'){
        Invoke-MeasuredWorkload $name 128 "$dir/rust.exe" @() $dir
    }else{
        Invoke-MeasuredWorkload $name 128 'dotnet' @($oracle,'turbo-cache-bench') $dir
    }
    if($reports[$name].Count -ne 24){throw "Incomplete $name"}
}
$alloc=& "$dir/alloc.exe"
if($LASTEXITCODE -or $alloc.Count -ne 24){throw 'Incomplete allocation counters'}
'engine,scenario,pass,tables,ns,p50_ns,p95_ns,p99_ns,bytes,checksum' | Set-Content "$dir/results.csv"
for($i=0;$i -lt 24;$i++){
    $net=$reports.net8[$i].Split(',')
    $rust=$reports.rust[$i].Split(',')
    $counterRow=$alloc[$i].Split(',')
    foreach($row in @($rust,$counterRow)){
        if($net.Count -ne 9 -or $row.Count -ne 9 -or ($net[0,1,2,8] -join ',') -cne ($row[0,1,2,8] -join ',')){
            throw "Mismatch at $i in $dir"
        }
    }
    $rust[7]=$counterRow[7]
    "net8,$($net -join ',')","rust,$($rust -join ',')" | Add-Content "$dir/results.csv"
}
$measured=Import-Csv "$dir/results.csv" | Where-Object pass -ne '0'
foreach($group in ($measured | Group-Object engine,scenario)){
    if($group.Count -ne 5 -or ($group.Group.checksum | Sort-Object -Unique).Count -ne 1){throw "Invalid samples $($group.Name)"}
    $ns=$group.Group.ns | ForEach-Object {[long]$_} | Sort-Object
    $bytes=$group.Group.bytes | ForEach-Object {[long]$_} | Sort-Object
    Write-Output "$($group.Name) median_ns=$($ns[2]) min=$($ns[0]) max=$($ns[4]) bytes=$($bytes[2])"
}
