param([string[]]$Baseline = @())
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dir = ".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $dir | Out-Null
Write-Output $dir
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if ($LASTEXITCODE) {throw 'Allocation counter build failed'}
cargo build --offline --locked --release --lib
if ($LASTEXITCODE) {throw 'Current library build failed'}

function Measure-VectorRemoval([string]$Label, [string]$Library) {
    $counter = "$PWD/.artifacts/bench-alloc/release"
    $exe = "$dir/$Label.exe"
    rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/vector-remove-alloc.rs -o $exe
    if ($LASTEXITCODE) {throw "Allocation test build failed $Label"}
    $report = "$dir/$Label.txt"
    & $exe > $report
    if ($LASTEXITCODE) {throw "Allocation test failed $Label"}
    $results = @(Get-Content $report | ConvertFrom-Csv -Delimiter ' ' -Header width,clr,quantity,trial,bytes)
    if ($results.Count -ne 90) {throw "Invalid result count $Label"}
    foreach ($width in 10000,100,10) {
        foreach ($clr in 'false','true') {
            foreach ($quantity in 1,256,10000) {
                $rows = @($results | Where-Object { $_.width -eq "$width" -and $_.clr -eq $clr -and $_.quantity -eq "$quantity" })
                if ((($rows.trial | Sort-Object) -join ',') -ne '1,2,3,4,5') {throw "Invalid trial list $Label"}
                $bytes = @($rows | ForEach-Object { [long]$_.bytes } | Sort-Object)
                if ($bytes[0] -le 0) {throw "Invalid allocation counter $Label"}
                Write-Output "$Label width=$width clr=$clr quantity=$quantity allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4]))"
            }
        }
    }
}

for ($i=0; $i -lt $Baseline.Count; $i++) {
    $lib = (Resolve-Path -LiteralPath $Baseline[$i]).Path
    Write-Output "baseline$i $lib"
    Measure-VectorRemoval "baseline$i" $lib
}
Measure-VectorRemoval 'current' "$PWD/.artifacts/target/release"
