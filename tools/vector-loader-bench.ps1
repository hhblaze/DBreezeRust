param([switch]$Compare0350,[switch]$Reverse,[ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string]$PackageVersion)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
. ./tools/measure-workload.ps1
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
$case="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $case|Out-Null
Write-Output $case
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Build-LoaderBenchmark([string]$Name,[string]$Library){
    $common=@('--edition','2024','-O','--extern',"dbreeze=$Library/libdbreeze.rlib",'-L',"dependency=$Library/deps",'tools/vector-loader-bench.rs')
    rustc @common -o "$case/$Name.exe"
    if($LASTEXITCODE){throw "Benchmark build failed for $Name"}
    $counter="$PWD/.artifacts/bench-alloc/release"
    rustc @common --cfg measure_alloc --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" -o "$case/$Name-alloc.exe"
    if($LASTEXITCODE){throw "Allocation benchmark build failed for $Name"}
}
function Expand-LoaderBenchmark([string]$Name,[string]$Version){
    $archive=".artifacts/dist/$Version/dbreeze-$Version-x86_64-pc-windows-msvc.zip"
    $digest=(Get-Content "$archive.sha256").Split(' ')[0]
    if((Get-FileHash $archive).Hash -ne $digest){throw "Wrong archive hash for $Version"}
    Expand-Archive $archive "$case/$Name"
    Build-LoaderBenchmark $Name "$case/$Name"
}
if($PackageVersion){
    $version=$PackageVersion
    Expand-LoaderBenchmark current $version
}else{
    $version=(cargo metadata --offline --format-version 1 --no-deps|ConvertFrom-Json).packages[0].version
    cargo build --offline --locked --release --lib
    if($LASTEXITCODE){throw 'Library build failed'}
    Build-LoaderBenchmark current "$PWD/.artifacts/target/release"
}
$seed='current'
$runtimes=@('net8','current')
if($Compare0350){
    if($version -eq '0.35.0'){throw 'Choose a different version for comparison'}
    Expand-LoaderBenchmark previous '0.35.0'
    $seed='previous'
    $runtimes=@('previous')+$runtimes
}
if($Reverse){[array]::Reverse($runtimes)}
$machine=@("current $version","seed $seed","order $runtimes",$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
$machine+=rustc -Vv
$machine+=dotnet --list-runtimes
$machine|Set-Content "$case/environment.txt"
& "$case/$seed.exe" create "$case/data"
if($LASTEXITCODE){throw 'Creating vector graph failed'}
Get-ChildItem "$case/data" -File|Select-Object Name,Length,@{Name='SHA256';Expression={(Get-FileHash $_.FullName).Hash}}|Export-Csv "$case/files.csv"
'runtime,n,peak_working_set_bytes,samples'|Set-Content "$case/memory.csv"
'runtime,trial,op,count,ns,p50_ns,p95_ns,p99_ns,loads,digest,allocated_bytes'|Set-Content "$case/vectors.csv"
$digests=@{}
foreach($runtime in $runtimes){
    $program="$case/$runtime.exe"
    $arguments=@('read',"$case/data")
    if($runtime -eq 'net8'){
        $program=(Get-Command dotnet -CommandType Application|Select-Object -First 1).Source
        $arguments=@($oracle,'vector','loader-bench',"$case/data",'false')
    }
    $rows=Invoke-MeasuredWorkload $runtime 10000 $program $arguments $case
    if($rows.Count -ne 15){throw "Missing results for $runtime"}
    if($runtime -ne 'net8'){
        $counts=& "$case/$runtime-alloc.exe" @arguments
        if($LASTEXITCODE -or $counts.Count -ne $rows.Count){throw 'Allocation measurement failed'}
    }
    for($i=0;$i -lt 15;$i++){
        $op=@('scan','point','query')[$i%3]
        $fields=$rows[$i].Split(',')
        $n=if($op -eq 'query'){100}else{10000}
        $prefix="$([int][Math]::Floor($i/3)),$op,$n"
        if($fields.Count -ne 10 -or ($fields[0..2] -join ',') -cne $prefix -or [long]$fields[3] -le 0){throw "Invalid result for $prefix"}
        if(!$digests.ContainsKey($op)){$digests[$op]=$fields[8]}
        if($fields[8] -cne $digests[$op]){throw "Vector result mismatch for $runtime $prefix"}
        if($runtime -ne 'net8'){
            $allocation=$counts[$i].Split(',')
            if($allocation.Count -ne 10 -or ($allocation[0..2] -join ',') -cne $prefix -or $allocation[8] -cne $fields[8] -or $allocation[7] -ne $fields[7]){throw "Allocation control mismatch $prefix"}
            $fields[9]=$allocation[9]
        }
        if([long]$fields[9] -lt 0){throw 'Missing allocation count'}
        "$runtime,$($fields -join ',')"|Add-Content "$case/vectors.csv"
    }
    foreach($file in Import-Csv "$case/files.csv"){
        if((Get-FileHash -LiteralPath (Join-Path "$case/data" $file.Name)).Hash -cne $file.SHA256){
            throw "Data file changed during reads for $runtime $($file.Name)"
        }
    }
    Write-Output "PASS $runtime"
}
Import-Csv "$case/vectors.csv" | Group-Object runtime,op | ForEach-Object {
    $values=$_.Group.ns | ForEach-Object {[long]$_} | Sort-Object
    $rate=[math]::Round([double]$_.Group[0].count*1e9/$values[2])
    "$($_.Name) min/median/max $($values[0])/$($values[2])/$($values[4]) ops/s $rate"
}
Get-Content "$case/memory.csv"
