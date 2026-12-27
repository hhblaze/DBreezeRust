param([int[]]$Sizes=@(10000,100000,1000000),[switch]$Disk,[int]$Mutations=0,
    [switch]$MeasureMemory,[switch]$FromSource,[switch]$RustOnly,
    [switch]$Sequential,[switch]$Reverse,[switch]$MeasureAlloc)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if(!$Sizes.Count -or ($Sizes|Where-Object {$_ -lt 4}|Measure-Object).Count -or
    @($Sizes | Sort-Object -Unique).Count -ne $Sizes.Count -or $Mutations -lt 0){
    throw 'Choose distinct sizes >= 4 and a nonnegative mutation count'
}
$order=if($Sequential){'sequential'}else{'random'}
if(!$RustOnly){& ./tools/build-oracle.ps1}
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
if($FromSource){
    New-Item -ItemType Directory $dir | Out-Null
    cargo build --locked --offline --lib --release
    if($LASTEXITCODE){throw 'Library build failed'}
    $lib="$PWD/.artifacts/target/release"
}else{
    $archive=".artifacts/dist/$version/dbreeze-$version-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $archive).Hash -ne (Get-Content "$archive.sha256").Split(' ')[0]){throw 'Wrong baseline archive hash'}
    Expand-Archive $archive $dir
    $lib=$dir
}
rustc --edition 2024 -O --extern "dbreeze=$lib/libdbreeze.rlib" -L "dependency=$lib/deps" tools/workload.rs -o "$dir/workload.exe"
if($LASTEXITCODE){throw 'build failed'}
Write-Output $dir
$file="$dir/workload.csv"
if($MeasureAlloc){
    cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
    if($LASTEXITCODE){throw 'Allocation counter build failed'}
    $counter="$PWD/.artifacts/bench-alloc/release"
    rustc --edition 2024 -O --cfg measure_alloc --extern "dbreeze=$lib/libdbreeze.rlib" -L "dependency=$lib/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/workload.rs -o "$dir/allocation.exe"
    if($LASTEXITCODE){throw 'Allocation program build failed'}
    'runtime,n,round,operation,count,allocated_bytes' | Set-Content "$dir/allocations.csv"
}
if($MeasureMemory){
    'runtime,n,peak_working_set_bytes,samples' | Set-Content "$dir/memory.csv"
}
. ./tools/measure-workload.ps1
'runtime,n,round,operation,count,ns_or_bytes,p50_ns,p95_ns,p99_ns' | Set-Content $file
$runtimes=if($RustOnly){'rust'}elseif($Reverse){'rust','net8'}else{'net8','rust'}
$compiler=rustc -Vv
if($LASTEXITCODE){throw 'Compiler identification failed'}
$dotnet=if(!$RustOnly){ dotnet --list-runtimes }
$reference=if(!$RustOnly){(Get-FileHash .artifacts/oracle-1.149/bin/Oracle/release/DBreeze.dll).Hash}
$runtimeInfo=[ordered]@{
    version=$version; order=$order; seed=if(!$Sequential){11}
    sizes=@($Sizes); mutations=$Mutations; disk=$Disk.IsPresent
    runtimes=@($runtimes); warmup=1; rounds=5
    allocations=$MeasureAlloc.IsPresent; memory=$MeasureMemory.IsPresent
    rustc=$compiler; dotnet=$dotnet; dbreeze_dll_sha256=$reference
    library_sha256=(Get-FileHash "$lib/libdbreeze.rlib").Hash
    cpu=$env:PROCESSOR_IDENTIFIER; threads=[Environment]::ProcessorCount
    os=[Environment]::OSVersion.VersionString
}
$runtimeInfo | ConvertTo-Json | Set-Content "$dir/environment.json" -Encoding utf8
foreach($n in $Sizes){
    if($n -lt 4){throw 'At least four keys required'}
    $changes=if($Mutations -gt 0){[math]::Min($n,$Mutations)}else{$n}
    foreach($runtime in $runtimes){
        $folder=if($Disk){"$dir/$runtime-$n"}else{'memory'}
        $program="$dir/workload.exe"
        $arguments=@("$n",$folder,"$changes",$order)
        if($runtime -eq 'net8'){
            $program=(Get-Command dotnet -CommandType Application | Select-Object -First 1).Source
            $arguments=@('.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll','workload')+$arguments
        }
        $rows=if($MeasureMemory){
            Invoke-MeasuredWorkload $runtime $n $program $arguments $dir
        }else{
            & $program @arguments
            if($LASTEXITCODE){throw "Workload failed $runtime $n"}
        }
        $expected=if($Disk){65}else{60}
        if($rows.Count -ne $expected){throw "Workload incomplete $runtime $n"}
        $rows | Add-Content $file
        Write-Output "PASS $runtime $n"
    }
}
if($MeasureAlloc){
    # Keep allocation instrumentation out of the timing processes. Use
    # a new directory per run so every disk workload starts empty.
    foreach($n in $Sizes){
        $changes=if($Mutations -gt 0){[math]::Min($n,$Mutations)}else{$n}
        foreach($runtime in $runtimes){
            $folder=if($Disk){"$dir/allocated-$runtime-$n"}else{'memory'}
            $rows=if($runtime -eq 'net8'){
                dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll workload $n $folder $changes $order allocations
            }else{
                & "$dir/allocation.exe" $n $folder $changes $order
            }
            if($LASTEXITCODE -or $rows.Count -ne 60){throw "Allocation run incomplete $runtime $n"}
            foreach($line in $rows){
                if($line -notmatch '^([a-z0-9]+,[0-9]+,[0-4],[a-z0-9]+,[0-9]+,[0-9]+),0,0,0$'){
                    throw "Malformed allocation record $line"
                }
                $Matches[1] | Add-Content "$dir/allocations.csv"
            }
            Write-Output "PASS allocations $runtime $n"
        }
    }
}
python -B tools/workload-report.py --check $file
if($LASTEXITCODE){throw 'Incomplete benchmark matrix'}
Import-Csv $file | Group-Object n,operation,runtime | ForEach-Object {
    $values=$_.Group.ns_or_bytes | ForEach-Object {[long]$_} | Sort-Object
    $rate=if($_.Group[0].operation -ne 'files' -and $values[2]){[math]::Round([double]$_.Group[0].count*1e9/$values[2])}else{0}
    "$($_.Name) min/median/max $($values[0])/$($values[2])/$($values[4]) ops/s $rate"
} | Tee-Object "$dir/summary.txt"
