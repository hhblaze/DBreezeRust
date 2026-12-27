param(
    [ValidateSet(1000,10000,100000,1000000)][int[]]$Rows=@(10000,100000,1000000),
    [switch]$Compare0320,
    [switch]$Compare0330,
    [switch]$ReadTwice,
    [switch]$Reverse
)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
. ./tools/measure-workload.ps1
if($Compare0320 -and ($ReadTwice -or $Compare0330)){throw 'Use Compare0320 for the original insertion benchmark alone'}
if(($Rows|Sort-Object -Unique).Count -ne $Rows.Count){throw 'Duplicate sizes'}
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
if((Get-FileHash (Join-Path (Split-Path $oracle) DBreeze.dll)).Hash -ne '1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A'){throw 'Unexpected reference assembly'}
$dotnet=(Get-Command dotnet -CommandType Application|Select-Object -First 1).Source
$case="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $case | Out-Null
Write-Output $case
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Build-NestedBenchmark([string]$Label,[string]$Library){
    $argsCommon=@('--edition','2024','-O','--extern',"dbreeze=$Library/libdbreeze.rlib",'-L',"dependency=$Library/deps",'tools/nested-bench.rs')
    rustc @argsCommon -o "$case/$Label.exe"
    if($LASTEXITCODE){throw "Benchmark build failed for $Label"}
    $counter="$PWD/.artifacts/bench-alloc/release"
    if($ReadTwice -and $Label -eq 'current'){$argsCommon+='--cfg','cache_stats'}
    rustc @argsCommon --cfg measure_alloc --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" -o "$case/$Label-alloc.exe"
    if($LASTEXITCODE){throw "Instrumented build failed for $Label"}
}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Library build failed'}
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
Build-NestedBenchmark current "$PWD/.artifacts/target/release"
$order=@('net8','current')
if($Compare0320){
    # The historical implementation appended a whole trie per row.
    # Limit this optional comparison to the two smallest inputs.
    $archive=".artifacts/dist/0.32.0/dbreeze-0.32.0-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $archive).Hash -ne 'b92bcbe625c11303943d0582cc6886fe2604ab6e0b3380471d379a770c948253'){throw 'Wrong archive hash'}
    Expand-Archive $archive "$case/old"
    Build-NestedBenchmark old "$case/old"
    $order=@('old')+$order
}
if($Compare0330){
    $archive=".artifacts/dist/0.33.0/dbreeze-0.33.0-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $archive).Hash -ne 'e21997d6f794be38c4741ded12b1a73888e4597a7d802dbe25107f273186b414'){throw 'Wrong archive hash'}
    Expand-Archive $archive "$case/old"
    Build-NestedBenchmark old "$case/old"
    $order=@('old')+$order
}
if($Reverse){[array]::Reverse($order)}
$machine=@("current $version","order $order","rows $Rows","old 0.32.0 at most 10000 $Compare0320","old 0.33.0 $Compare0330","read twice $ReadTwice",$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
$machine+=rustc -Vv
$machine+=dotnet --list-runtimes
$machine|Set-Content "$case/environment.txt"
'runtime,n,peak_working_set_bytes,samples'|Set-Content "$case/memory.csv"
if($ReadTwice){
    'writer,runtime,trial,n,operation,count,ns,p50_ns,p95_ns,p99_ns,allocated_bytes'|Set-Content "$case/reads.csv"
    'writer,trial,n,operation,decodes,hits,provisional_hits,collisions,evictions,nodes,admitted,edge_bytes'|Set-Content "$case/usage.csv"
    'writer,n,table_bytes,all_bytes,sha256'|Set-Content "$case/inputs.csv"
    foreach($n in $Rows){
        foreach($writer in 'net8','current'){
            $source="$case/seed-$writer-$n"
            if($writer -eq 'net8'){
                dotnet $oracle nested "seed-$n" $source
            }else{
                & "$case/current.exe" "seed-$n" $source
            }
            if($LASTEXITCODE){throw "Seed failed $writer $n"}
            $table=(Get-Item -LiteralPath "$source/10000001").Length
            $all=(Get-ChildItem -LiteralPath $source -File|Measure-Object -Property Length -Sum).Sum
            $sha=(Get-FileHash -LiteralPath "$source/10000001").Hash
            "$writer,$n,$table,$all,$sha"|Add-Content "$case/inputs.csv"
            foreach($runtime in $order){
                $label="$writer-$runtime"
                $folder="$case/$label-$n"
                Copy-Item -LiteralPath $source -Destination $folder -Recurse
                $program="$case/$runtime.exe"
                $params=@("read-$n",$folder)
                if($runtime -eq 'net8'){
                    $program=$dotnet
                    $params=@($oracle,'nested')+$params
                }
                $measured=Invoke-MeasuredWorkload $label $n $program $params $case
                if($measured.Count -ne 20){throw "Missing reads for $label $n"}
                if($runtime -ne 'net8'){
                    $raw=& "$case/$runtime-alloc.exe" "read-$n" $folder
                    if($LASTEXITCODE){throw "Allocation run failed $label $n"}
                    $counts=@($raw|Where-Object {$_ -notlike 'stats,*'})
                    $stats=@($raw|Where-Object {$_ -like 'stats,*'})
                    $expected=if($runtime -eq 'current'){10}else{0}
                    if($counts.Count -ne 20 -or $stats.Count -ne $expected){throw "Missing allocation data $label $n"}
                    for($i=0;$i -lt $expected;++$i){
                        $f=$stats[$i].Split(',')
                        $op=@('point','repeat')[$i%2]
                        $prefix="stats,$([Math]::Floor($i/2)),$n,$op"
                        if($f.Count -ne 12 -or ($f[0..3] -join ',') -cne $prefix -or [int]$f[9] -gt 4096 -or [int]$f[10] -gt [int]$f[9]){
                            throw "Unexpected cache counts $label $prefix"
                        }
                        "$writer,$($f[1..11] -join ',')"|Add-Content "$case/usage.csv"
                    }
                }
                for($i=0;$i -lt 20;++$i){
                    $f=$measured[$i].Split(',')
                    $op=@('open','point','repeat','scan')[$i%4]
                    $count=if($op -eq 'open'){1}else{$n}
                    $prefix="$([Math]::Floor($i/4)),$n,$op,$count"
                    if($f.Count -ne 9 -or ($f[0..3] -join ',') -cne $prefix -or [long]$f[4] -le 0){throw "Missing result $label $prefix"}
                    if($runtime -ne 'net8'){
                        $a=$counts[$i].Split(',')
                        if($a.Count -ne 9 -or ($a[0..3] -join ',') -cne $prefix){throw "Allocation data mismatch $label $prefix"}
                        $f[8]=$a[8]
                    }
                    if([long]$f[8] -lt 0){throw "Missing allocations $label $prefix"}
                    "$writer,$runtime,$($f -join ',')"|Add-Content "$case/reads.csv"
                }
                if((Get-FileHash -LiteralPath "$folder/10000001").Hash -ne $sha){throw "Table changed during reads $label $n"}
                Write-Output "PASS $label $n, six reopenings, two point passes and full scans"
            }
        }
    }
    Get-Content "$case/memory.csv"
    return
}
'runtime,trial,n,operation,count,ns,p50_ns,p95_ns,p99_ns,allocated_bytes'|Set-Content "$case/nested.csv"
'runtime,n,trial,table_bytes,all_bytes'|Set-Content "$case/files.csv"
foreach($n in $Rows){
    foreach($runtime in $order){
        if($Compare0320 -and $runtime -eq 'old' -and $n -gt 10000){continue}
        $folder="$case/$runtime-$n"
        $program="$case/$runtime.exe"
        $params=@("bench-$n",$folder)
        if($runtime -eq 'net8'){
            $program=$dotnet
            $params=@($oracle,'nested')+$params
        }
        $measurements=Invoke-MeasuredWorkload $runtime $n $program $params $case
        if($measurements.Count -ne 25){throw "Missing results for $runtime $n"}
        if($runtime -ne 'net8'){
            $counts=& "$case/$runtime-alloc.exe" "bench-$n" "$folder-alloc"
            if($LASTEXITCODE -or $counts.Count -ne 25){throw 'Allocation measurement failed'}
        }
        for($i=0;$i -lt 25;$i++){
            $fields=$measurements[$i].Split(',')
            $op=@('commit','insert','open','point','scan')[$i%5]
            $count=if($op -in 'commit','open'){1}else{$n}
            $prefix="$([int][Math]::Floor($i/5)),$n,$op,$count"
            if($fields.Count -ne 9 -or ($fields[0..3] -join ',') -cne $prefix -or [long]$fields[4] -le 0){throw "Invalid result for $prefix"}
            if($runtime -ne 'net8'){
                $allocation=$counts[$i].Split(',')
                if($allocation.Count -ne 9 -or ($allocation[0..3] -join ',') -cne $prefix){throw "Invalid allocation result for $prefix"}
                $fields[8]=$allocation[8]
            }
            if([long]$fields[8] -lt 0){throw 'Allocation count missing'}
            "$runtime,$($fields -join ',')"|Add-Content "$case/nested.csv"
        }
        foreach($trial in -1..4){
            $table=(Get-Item -LiteralPath "$folder/$trial/10000001").Length
            $all=(Get-ChildItem -LiteralPath "$folder/$trial" -File|Measure-Object -Property Length -Sum).Sum
            "$runtime,$n,$trial,$table,$all"|Add-Content "$case/files.csv"
        }
        # Reopen every measured database, including warm-up, in the other engine.
        if($runtime -eq 'net8'){
            $check=& "$case/current.exe" "check-$n" $folder
        }else{
            $check=dotnet $oracle nested "check-$n" $folder
        }
        if($LASTEXITCODE -or ($check -join '') -cne "PASS $n x 6"){throw "Reopen failed $runtime $n"}
        Write-Output "PASS $runtime $n, six databases checked by the other engine"
    }
}
Get-Content "$case/memory.csv"
