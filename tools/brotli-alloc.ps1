param([string]$Baseline,[switch]$SmallestSize)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $dir|Out-Null
Write-Output $dir
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}

function Measure-BrotliTraffic([string]$Label,[string]$Library){
    $counter="$PWD/.artifacts/bench-alloc/release"
    $exe="$dir/$Label.exe"
    rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/brotli-alloc.rs -o $exe
    if($LASTEXITCODE){throw 'Brotli allocation client build failed'}
    $file="$dir/$Label.csv"
    'count,mode,trial,bytes,encoded'|Set-Content $file
    $options=@()
    $expected=34
    if($SmallestSize){
        $options+='--smallest'
        $expected=20
    }
    & $exe @options | Add-Content $file
    if($LASTEXITCODE){throw 'Brotli allocation client failed'}
    $groups=@(Import-Csv $file|Group-Object -Property count,mode)
    if($groups.Count -ne $expected){throw 'Missing Brotli cases'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        if(@($rows.encoded|Sort-Object -Unique).Count -ne 1){throw "Unstable size $($group.Name)"}
        $bytes=@($rows|ForEach-Object {[long]$_.bytes}|Sort-Object)
        Write-Output "$Label $($group.Name) allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4])) encoded $($rows[0].encoded) B"
    }
}

# Use a matching rustc and a trusted local build with libdbreeze.rlib and deps/.
if($Baseline){Measure-BrotliTraffic old $Baseline}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current library build failed'}
Measure-BrotliTraffic current '.artifacts/target/release'
