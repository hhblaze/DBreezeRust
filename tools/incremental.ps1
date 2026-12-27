param([int]$Size=100000,[string]$Baseline)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir | Out-Null
& ./tools/build-oracle.ps1
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Rust build failed'}
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
$runtimes=@('net8')
if($Baseline){
    if($Baseline -notmatch '^\d+\.\d+\.\d+$' -or $Baseline -eq $version){throw 'Specify a different release version'}
    $archive=".artifacts/dist/$Baseline/dbreeze-$Baseline-x86_64-pc-windows-msvc.zip"
    if($Baseline -eq '0.1.1' -and (Get-FileHash $archive).Hash -ne 'C187E5E3B8AA1E79D183313E22F705CBA3BD4C542638BBFD1DA384B99401707D'){throw 'Unexpected baseline hash'}
    Expand-Archive $archive "$dir/base"
    rustc --edition 2024 -O --extern "dbreeze=$dir/base/libdbreeze.rlib" -L "dependency=$dir/base/deps" tools/incremental.rs -o "$dir/$Baseline.exe"
    if($LASTEXITCODE){throw 'Baseline build failed'}
    $runtimes+=$Baseline
}
rustc --edition 2024 -O --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps tools/incremental.rs -o "$dir/$version.exe"
if($LASTEXITCODE){throw 'Benchmark build failed'}
$runtimes+=$version
Write-Output $dir
$file="$dir/incremental.csv"
'runtime,n,round,open_us,update_rollback_us,ten_commits_us,initial_bytes,growth_bytes' | Set-Content $file
foreach($runtime in $runtimes){
    $folder="$dir/$runtime"
    $rows=if($runtime -eq 'net8'){
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll incremental $folder $Size
    }else{ & "$dir/$runtime.exe" $folder $Size }
    if($LASTEXITCODE -or $rows.Count -ne 5){throw "Incomplete measurements $runtime"}
    $rows | ForEach-Object {"$runtime,$Size,$_" | Add-Content $file}
    $data=Import-Csv $file | Where-Object runtime -eq $runtime
    foreach($op in 'open_us','update_rollback_us','ten_commits_us','initial_bytes','growth_bytes'){
        $v=$data | ForEach-Object {[long]$_.$op} | Sort-Object
        "$runtime $op $($v[0])/$($v[2])/$($v[4])"
    }
}
