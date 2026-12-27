param([switch]$Compare0410)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
& ./tools/dotnet-env.ps1
& ./tools/build-oracle.ps1
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
dotnet $oracle buffer-contract
if($LASTEXITCODE){throw 'BufferAllocationTests failed'}
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Measure-BoxedAllocations([string]$Label,[string]$Library){
    $samples="$dir/$Label-fields"
    New-Item -ItemType Directory $samples | Out-Null
    $report="$dir/$Label.csv"
    'type,op,trial,count,width,bytes'|Set-Content $report
    if($Label -eq 'net8'){
        dotnet $oracle boxed-allocations $samples | Add-Content $report
    }else{
        $counter="$PWD/.artifacts/bench-alloc/release"
        $exe="$dir/$Label.exe"
        rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/boxed-alloc.rs -o $exe
        if($LASTEXITCODE){throw "Instrumented build failed $Label"}
        & $exe $samples | Add-Content $report
    }
    if($LASTEXITCODE){throw "Counter failed $Label"}
    $data=Import-Csv $report
    $groups=@($data|Group-Object -Property type,op)
    if($groups.Count -ne 20){throw 'Missing component operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        $per=@($rows|ForEach-Object {[long]$_.bytes/[long]$_.count}|Sort-Object)
        if($rows|Where-Object {[long]$_.count -ne 10000 -or [long]$_.bytes -le 0}){throw 'Wrong count or empty sample'}
        Write-Output "$Label $($group.Name) $($per[2]) B/op $($per[0])..$($per[4])"
    }
}
if($Compare0410){
    $archive=".artifacts/dist/0.41.0/dbreeze-0.41.0-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $archive).Hash -ne (Get-Content "$archive.sha256").Split(' ')[0]){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $archive -DestinationPath "$dir/old"
    Measure-BoxedAllocations old "$dir/old"
}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current component library build failed'}
Measure-BoxedAllocations net8
Measure-BoxedAllocations current '.artifacts/target/release'
foreach($kind in 'tiny','id','tuple','scalar','bytes'){
    if((Get-FileHash "$dir/net8-fields/$kind.bin").Hash -ne (Get-FileHash "$dir/current-fields/$kind.bin").Hash){
        throw "Different component bytes for $kind"
    }
}
Write-Output 'PASS all five composite key payloads including prefix'

$counter="$PWD/.artifacts/bench-alloc/release"
$lib="$PWD/.artifacts/target/release"
rustc --edition 2024 -O --extern "dbreeze=$lib/libdbreeze.rlib" -L "dependency=$lib/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/buffer-alloc.rs -o "$dir/buffers.exe"
if($LASTEXITCODE){throw 'Buffer probe build failed'}
$inputPath="$dir/input"
New-Item -ItemType Directory $inputPath | Out-Null
$net=dotnet $oracle buffer-allocations $inputPath
if($LASTEXITCODE){throw 'Net8 buffer probe failed'}
$rust=& "$dir/buffers.exe" $inputPath
if($LASTEXITCODE -or $net.Count -ne 55 -or $rust.Count -ne 55){throw 'Incomplete buffer measurements'}
'operation,pass,count,net8,rust' | Set-Content "$dir/buffers.csv"
for($i=0;$i -lt 55;$i++){
    $n=$net[$i].Split(',')
    $r=$rust[$i].Split(',')
    if($n.Count -ne 4 -or $r.Count -ne 4 -or [int]$n[1] -ne 1+$i%5 -or
       ($n[0..2] -join ',') -cne ($r[0..2] -join ',')){throw "Mismatched buffer measurement $i"}
    "$($net[$i]),$($r[3])" | Add-Content "$dir/buffers.csv"
}
Write-Output 'PASS buffer results and 55 allocation samples per engine'
$lifetime = & "$dir/buffers.exe" $inputPath --gzip-lifetime
if($LASTEXITCODE -or $lifetime.Count -ne 5){throw 'Incomplete GZip lifetime samples'}
$csv = @('trial,cold_alloc,cold_free,warm_alloc,warm_free,thread_alloc,thread_free') + $lifetime
$csv | Set-Content "$dir/gzip-lifetime.csv"
$readings = $csv | ConvertFrom-Csv
if (($readings.trial -join ',') -ne '1,2,3,4,5') {throw 'Expected five fresh worker threads'}
foreach($row in $readings){
    if([long]$row.warm_alloc -ge [long]$row.cold_alloc -or [long]$row.warm_alloc -ne [long]$row.warm_free -or
       [long]$row.thread_alloc -ne [long]$row.thread_free){
        throw "Unexpected GZip allocation totals at trial $($row.trial)"
    }
}
Write-Output "PASS GZip cold, warm and joined thread totals in $dir/gzip-lifetime.csv"
