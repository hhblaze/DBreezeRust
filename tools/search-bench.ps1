$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/build-oracle.ps1
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
$file=".artifacts/dist/$version/dbreeze-$version-x86_64-pc-windows-msvc.zip"
if((Get-FileHash $file).Hash -ne (Get-Content "$file.sha256").Split(' ')[0]){throw 'Wrong archive hash'}
Expand-Archive $file $dir
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
$lib='.artifacts/bench-alloc/release'
$common=@('--edition','2024','-O','--extern',"dbreeze=$dir/libdbreeze.rlib",'-L',"dependency=$dir/deps",'tools/search-bench.rs')
rustc @common -o "$dir/search.exe"
if($LASTEXITCODE){throw 'Benchmark build failed'}
rustc @common --cfg measure_alloc --extern "bench_alloc=$lib/libbench_alloc.rlib" -L "dependency=$lib/deps" -o "$dir/alloc.exe"
if($LASTEXITCODE){throw 'Allocation benchmark build failed'}
Write-Output $dir
$envInfo=@($version,$env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
$envInfo+=rustc -Vv
$envInfo+=dotnet --list-runtimes
$envInfo|Set-Content "$dir/environment.txt"
$net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll bench-search
if($LASTEXITCODE -or $net.Count -ne 5){throw 'Reference failed'}
$net | Set-Content "$dir/net.csv"
$net
$proc=Start-Process -FilePath "$dir/search.exe" -WindowStyle Hidden -PassThru -RedirectStandardOutput "$dir/rust.csv" -RedirectStandardError "$dir/error.log"
$peak=0
while(!$proc.HasExited){
    $proc.Refresh()
    $peak=[math]::Max([long]$peak,$proc.PeakWorkingSet64)
    Start-Sleep -Milliseconds 100
}
$proc.WaitForExit()
if($proc.ExitCode){Get-Content "$dir/error.log";throw 'Rust failed'}
$rows=Get-Content "$dir/rust.csv"
$alloc=& "$dir/alloc.exe"
if($LASTEXITCODE -or $rows.Count -ne 5 -or $alloc.Count -ne 5){throw 'Incomplete benchmark'}
$alloc|Set-Content "$dir/alloc.csv"
$report=@('engine,run,text_us,search_us,matches,graph_us,nearest_us,found,exact_p50_ns,exact_p95_ns,exact_p99_ns,nearest_p50_ns,nearest_p95_ns,nearest_p99_ns,text_bytes,search_bytes,graph_bytes,nearest_bytes,peak_bytes')
$report+=$net
for($i=0;$i -lt 5;$i++){
    $r=$rows[$i].Split(',')
    $a=$alloc[$i].Split(',')
    if($r[4] -ne '10000' -or $a[4] -ne $r[4] -or $a[1] -ne $r[1] -or [long]$a[14] -le 0){throw 'Invalid measurement'}
    $report+=(($r[0..13]+$a[14..17]+@("$peak")) -join ',')
}
$report | Set-Content "$dir/results.csv"
$report|Select-Object -Last 5
"Results $dir/results.csv"
python tools/search-report.py "$dir/results.csv" | Tee-Object -FilePath "$dir/summary.txt"
if($LASTEXITCODE){throw 'Invalid benchmark results'}
