param([int[]]$Sizes=@(10000,100000,1000000),[switch]$Compare0220,
      [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string]$PackageVersion)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
$version=if($PackageVersion){$PackageVersion}else{
    (cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
}
function Build-Writers([string]$PackageVersion,[string]$Target){
    $file=".artifacts/dist/$PackageVersion/dbreeze-$PackageVersion-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $file).Hash -ne (Get-Content "$file.sha256").Split(' ')[0]){throw 'Wrong archive hash'}
    Expand-Archive $file $Target
    $common=@('--edition','2024','-O','--extern',"dbreeze=$Target/libdbreeze.rlib",'-L',"dependency=$Target/deps",'tools/writers.rs')
    rustc @common -o "$Target/writers.exe"
    if($LASTEXITCODE){throw 'Writer benchmark build failed'}
    rustc @common --cfg measure_alloc --extern "bench_alloc=$lib/libbench_alloc.rlib" -L "dependency=$lib/deps" -o "$Target/alloc.exe"
    if($LASTEXITCODE){throw 'Instrumented writer benchmark build failed'}
}
& "$PSScriptRoot/dotnet-env.ps1"
dotnet build tools/bench-journal/JournalBench.csproj -c Release --artifacts-path "$dir/net" -p:NuGetAudit=false -v:q
if($LASTEXITCODE){throw 'Journal reference build failed'}
$net="$dir/net/bin/JournalBench/release"
if((Get-FileHash "$net/DBreeze.dll").Hash -ne '7FA760AD4C9290DE068EA7ECA26D48BF61A24A170C5908224147578BBC86F456'){throw 'Unexpected reference assembly'}
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
$lib='.artifacts/bench-alloc/release'
Build-Writers $version $dir
$runtimes=@('net8')
if($Compare0220){
    if($version -eq '0.22.0'){throw 'Choose a different version for comparison'}
    Build-Writers '0.22.0' "$dir/previous"
    $runtimes+=@('previous','previous-alloc')
}
$runtimes+=@('rust','alloc')
Write-Output $dir
$machine=@($version,$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
if($Compare0220){$machine+="previous 0.22.0"}
$machine+=rustc -Vv
$machine+=dotnet --list-runtimes
$machine|Set-Content "$dir/environment.txt"
. ./tools/measure-workload.ps1
'runtime,n,peak_working_set_bytes,samples'|Set-Content "$dir/memory.csv"
'engine,keys,writers,run,ns,c50,c95,c99,r50,r95,r99,p50,p95,p99,u50,u95,u99,allocated,disk'|Set-Content "$dir/writers.csv"
foreach($n in $Sizes){
    if($n -le 0 -or $n%100 -ne 0){throw 'Choose a positive multiple of 100'}
    foreach($writers in 1,4){
        foreach($runtime in $runtimes){
            $folder="$dir/$runtime-$n-$writers"
            $arguments=@($folder,"$n","$writers")
            if($runtime -eq 'net8'){
                $program=(Get-Command dotnet -CommandType Application | Select-Object -First 1).Source
                $arguments=@("$net/JournalBench.dll")+$arguments
            }else{
                $path=if($runtime.StartsWith('previous')){"$dir/previous"}else{$dir}
                $file=if($runtime.EndsWith('alloc')){'alloc.exe'}else{'writers.exe'}
                $program=Join-Path $path $file
            }
            $rows=Invoke-MeasuredWorkload "$runtime-$writers" $n $program $arguments $dir
            if($rows.Count -ne 5){throw "Incomplete writer benchmark $runtime $n $writers"}
            for($i=0;$i -lt 5;$i++){
                $a=$rows[$i].Split(',')
                if($a.Count -ne 19 -or $a[0] -cne $(if($runtime -eq 'net8'){'net8'}else{'rust'}) -or [int]$a[1] -ne $n -or [int]$a[2] -ne $writers -or [int]$a[3] -ne $i){throw "Invalid benchmark output $runtime"}
                $a[0]=$runtime
                ($a -join ',')|Add-Content "$dir/writers.csv"
            }
            Write-Output "PASS $runtime $n $writers"
        }
    }
    python tools/writers-report.py $dir
    if($LASTEXITCODE){throw 'Invalid writer results'}
}
