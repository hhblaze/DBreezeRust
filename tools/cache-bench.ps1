param([switch]$Compare040,[switch]$Compare0310,[switch]$Reverse,[switch]$MeasureAlloc,
      [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string]$PackageVersion)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($Compare040 -and $Compare0310){throw 'Choose only one baseline'}
. ./tools/measure-workload.ps1
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
if((Get-FileHash (Join-Path (Split-Path $oracle) DBreeze.dll)).Hash -ne '1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A'){throw 'Unexpected reference assembly'}
$case="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $case | Out-Null
Write-Output $case
if($MeasureAlloc){
    cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
    if($LASTEXITCODE){throw 'Allocation counter build failed'}
}
function Build-ReadBenchmark([string]$Name,[string]$Library){
    $common=@('--edition','2024','-O','--extern',"dbreeze=$Library/libdbreeze.rlib",'-L',"dependency=$Library/deps",'tools/cache-bench.rs')
    rustc @common -o "$case/$Name.exe"
    if($LASTEXITCODE){throw "Benchmark build failed for $Name"}
    if($MeasureAlloc){
        $counter="$PWD/.artifacts/bench-alloc/release"
        rustc @common --cfg measure_alloc --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" -o "$case/$Name-alloc.exe"
        if($LASTEXITCODE){throw "Instrumented build failed for $Name"}
    }
}
function Expand-ReadPackage([string]$Version,[string]$Name,[string]$Digest){
    $archive=".artifacts/dist/$Version/dbreeze-$Version-x86_64-pc-windows-msvc.zip"
    if(!$Digest){$Digest=(Get-Content "$archive.sha256").Split(' ')[0]}
    if((Get-FileHash $archive).Hash -ne $Digest){throw "Wrong archive hash for $Version"}
    Expand-Archive $archive "$case/$Name"
    Build-ReadBenchmark $Name "$case/$Name"
}
if($PackageVersion){
    $version=$PackageVersion
    Expand-ReadPackage $version 'current' ''
}else{
    $version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
    cargo build --offline --locked --release --lib
    if($LASTEXITCODE){throw 'Library build failed'}
    Build-ReadBenchmark 'current' "$PWD/.artifacts/target/release"
}
$program="$case/current.exe"
$runtimes=@('net8','current')
$previous=''
if($Compare040 -or $Compare0310){
    $previous=if($Compare040){'0.4.0'}else{'0.31.0'}
    if($previous -eq $version){throw 'Choose a different version for comparison'}
    $expected=if($Compare040){'75f6e648c95d32ec88a8f2142118840741d73abd370d45afdb0ad46c7db29a38'}else{'a00dddf3645227f028637e46582fe4863af4d1ab0573fb607e3776114011e85a'}
    Expand-ReadPackage $previous 'old' $expected
    $program="$case/old.exe"
    $runtimes=@('old')+$runtimes
}
if($Reverse){[array]::Reverse($runtimes)}
$machine=@("current $version","old $previous","order $runtimes","allocations $MeasureAlloc",$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
$machine+=rustc -Vv
$machine+=dotnet --list-runtimes
$machine|Set-Content "$case/environment.txt"
& $program "$case/one" 1000000 1 create
if($LASTEXITCODE){throw 'create failed'}
& $program "$case/many" 250000 8 create
if($LASTEXITCODE){throw 'create failed'}
Get-ChildItem "$case/one","$case/many" -File | Select-Object DirectoryName,Name,Length | Export-Csv "$case/files.csv" -NoTypeInformation
'runtime,n,peak_working_set_bytes,samples' | Set-Content "$case/memory.csv"
'runtime,n,tables,round,operation,count,ns,p50_ns,p95_ns,p99_ns,allocated_bytes' | Set-Content "$case/cache.csv"
foreach($runtime in $runtimes){
    foreach($entry in @(@('one',1000000,1),@('many',250000,8))){
        $arguments=@("$case/$($entry[0])","$($entry[1])","$($entry[2])",$runtime)
        $program="$case/$runtime.exe"
        if($runtime -eq 'net8'){
            $program=(Get-Command dotnet -CommandType Application | Select-Object -First 1).Source
            $arguments=@($oracle,'cache-bench')+$arguments
        }
        $rows=Invoke-MeasuredWorkload $runtime $entry[1] $program $arguments $case
        if($rows.Count -ne 15){throw "Missing results for $runtime $($entry[0])"}
        # Separate instrumented Rust process. Never report its timings.
        $extra=$MeasureAlloc -and $runtime -ne 'net8'
        if($extra){
            $counts=& "$case/$runtime-alloc.exe" @arguments
            if($LASTEXITCODE -or $counts.Count -ne $rows.Count){throw 'Allocation benchmark failed'}
        }
        for($i=0;$i -lt 15;$i++){
            $fields=$rows[$i].Split(',')
            $op=@('random','parallel4','scan')[$i%3]
            $n=$entry[1]
            $tables=$entry[2]
            $count=if($op -eq 'scan' -or $tables -eq 1){$n*$tables}else{[Math]::Min(25000,$n)*$tables}
            $prefix="$runtime,$n,$tables,$([int][Math]::Floor($i/3)),$op,$count"
            if($fields.Count -ne 11 -or ($fields[0..5] -join ',') -cne $prefix -or [long]$fields[6] -le 0){throw "Invalid result for $prefix"}
            if($extra){
                $allocation=$counts[$i].Split(',')
                if($allocation.Count -ne 11 -or ($allocation[0..5] -join ',') -cne $prefix){throw "Allocation row mismatch for $prefix"}
                $fields[10]=$allocation[10]
            }
            if(($MeasureAlloc -or $runtime -eq 'net8') -and [long]$fields[10] -lt 0){throw "Missing allocation count for $prefix"}
            ($fields -join ',')|Add-Content "$case/cache.csv"
        }
        Write-Output "PASS $runtime $($entry[0])"
    }
}
Import-Csv "$case/cache.csv" | Group-Object n,operation,runtime | ForEach-Object {
    $values=$_.Group.ns | ForEach-Object {[long]$_} | Sort-Object
    $rate=[math]::Round([double]$_.Group[0].count*1e9/$values[2])
    "$($_.Name) min/median/max $($values[0])/$($values[2])/$($values[4]) ops/s $rate"
}
Get-Content "$case/memory.csv"
