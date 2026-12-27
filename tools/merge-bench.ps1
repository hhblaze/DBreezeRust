param(
    [ValidateSet(10000,100000,1000000)][int[]]$Rows=@(10000,100000,1000000),
    [ValidateSet(2,16,80)][int[]]$Tables=@(2,16,80),
    [switch]$Compare0370,
    [switch]$Reverse
)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
. ./tools/measure-workload.ps1
if(($Rows|Sort-Object -Unique).Count -ne $Rows.Count -or ($Tables|Sort-Object -Unique).Count -ne $Tables.Count){throw 'Duplicate sizes'}
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
if((Get-FileHash (Join-Path (Split-Path $oracle) DBreeze.dll)).Hash -ne '1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A'){throw 'Unexpected reference assembly'}
$dotnet=(Get-Command dotnet -CommandType Application|Select-Object -First 1).Source
$case="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $case | Out-Null
Write-Output $case
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Build-MergeBenchmark([string]$Label,[string]$Library){
    $argsCommon=@('--edition','2024','-O','--extern',"dbreeze=$Library/libdbreeze.rlib",'-L',"dependency=$Library/deps",'tools/merge-bench.rs')
    rustc @argsCommon -o "$case/$Label.exe"
    if($LASTEXITCODE){throw "Benchmark build failed for $Label"}
    $counter="$PWD/.artifacts/bench-alloc/release"
    rustc @argsCommon --cfg measure_alloc --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" -o "$case/$Label-alloc.exe"
    if($LASTEXITCODE){throw "Instrumented build failed for $Label"}
}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Library build failed'}
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
Build-MergeBenchmark current "$PWD/.artifacts/target/release"
$order=@('net8','current')
if($Compare0370){
    $archive=".artifacts/dist/0.37.0/dbreeze-0.37.0-x86_64-pc-windows-msvc.zip"
    $expected='baf2ee9875c3b82756e6d5f84767f1d1ad199e3344f44451fe3def650cba37d6'
    if((Get-FileHash -LiteralPath $archive).Hash -ne $expected){throw 'Wrong archive hash'}
    Expand-Archive -LiteralPath $archive -DestinationPath "$case/old"
    Build-MergeBenchmark old "$case/old"
    $order=@('old')+$order
}
if($Reverse){[array]::Reverse($order)}
$machine=@("current $version","order $order","rows $Rows","tables $Tables","sample stride 97",$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
if($Compare0370){$machine+="old 0.37.0 sha256 $expected"}
$machine+=rustc -Vv
$machine+=dotnet --list-runtimes
$machine|Set-Content "$case/environment.txt"
'runtime,n,peak_working_set_bytes,samples'|Set-Content "$case/memory.csv"
'runtime,tables,trial,n,operation,count,ns,p50_ns,p95_ns,p99_ns,allocated_bytes'|Set-Content "$case/reads.csv"
'n,tables,table_bytes,all_bytes'|Set-Content "$case/inputs.csv"
foreach($n in $Rows){
    foreach($tablesCount in $Tables){
        $seed="$case/seed-$n-$tablesCount"
        & "$case/current.exe" seed $seed $n $tablesCount
        if($LASTEXITCODE){throw "Seed failed $n $tablesCount"}
        $data=@(Get-ChildItem -LiteralPath $seed -File|Where-Object {$_.Name -match '^\d+$'}|Sort-Object Name)
        if($data.Count -ne $tablesCount){throw "Missing tables for $n $tablesCount"}
        $sha=$data|Get-FileHash
        $sha|Export-Csv "$case/tables-$n-$tablesCount.csv"
        $bytes=($data|Measure-Object -Property Length -Sum).Sum
        $all=(Get-ChildItem -LiteralPath $seed -File|Measure-Object -Property Length -Sum).Sum
        "$n,$tablesCount,$bytes,$all"|Add-Content "$case/inputs.csv"
        foreach($runtime in $order){
            $label="$runtime-$tablesCount"
            $folder="$case/$label-$n"
            Copy-Item -LiteralPath $seed -Destination $folder -Recurse
            $program="$case/$runtime.exe"
            $params=@('read',$folder,"$n","$tablesCount")
            if($runtime -eq 'net8'){
                $program=$dotnet
                $params=@($oracle,'merge-bench')+$params
            }
            $measured=Invoke-MeasuredWorkload $label $n $program $params $case
            if($measured.Count -ne 10){throw "Missing measurements for $label $n"}
            if($runtime -ne 'net8'){
                $counts=& "$case/$runtime-alloc.exe" @params
                if($LASTEXITCODE -or $counts.Count -ne 10){throw "Missing allocation data $label $n"}
            }
            for($i=0;$i -lt 10;++$i){
                $op=@('forward','backward')[$i%2]
                $prefix="$([Math]::Floor($i/2)),$n,$op,$n"
                $f=$measured[$i].Split(',')
                if($f.Count -ne 9 -or ($f[0..3] -join ',') -cne $prefix -or [long]$f[4] -le 0){throw "Missing result $label $prefix"}
                if($runtime -ne 'net8'){
                    $a=$counts[$i].Split(',')
                    if($a.Count -ne 9 -or ($a[0..3] -join ',') -cne $prefix){throw "Allocation data mismatch $label $prefix"}
                    $f[8]=$a[8]
                }
                if([long]$f[8] -lt 0){throw "Missing allocations $label $prefix"}
                "$runtime,$tablesCount,$($f -join ',')"|Add-Content "$case/reads.csv"
            }
            for($i=0;$i -lt $tablesCount;++$i){
                if((Get-FileHash -LiteralPath "$folder/$($data[$i].Name)").Hash -ne $sha[$i].Hash){throw "Data changed during merge $label $n"}
            }
            Write-Output "PASS $label $n rows in each direction, 1 warmup + 5 trials"
        }
    }
}
