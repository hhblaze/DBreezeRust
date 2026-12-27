param([switch]$Compare0460,[string]$Archive='.artifacts/dist/0.46.0/dbreeze-0.46.0-x86_64-pc-windows-msvc.zip')
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
& ./tools/build-oracle.ps1
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}

function Measure-TrieBytes([string]$Label,[string]$Library){
    $report="$dir/$Label.csv"
    'count,op,trial,bytes,growth'|Set-Content $report
    if($Label -eq 'net'){
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll trie-allocations|Add-Content $report
    }else{
        $counter="$PWD/.artifacts/bench-alloc/release"
        $exe="$dir/$Label.exe"
        rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/trie-alloc.rs -o $exe
        if($LASTEXITCODE){throw "Instrumented build failed $Label"}
        & $exe|Add-Content $report
    }
    if($LASTEXITCODE){throw "Measurement failed $Label"}
    $groups=@(Import-Csv $report|Group-Object -Property count,op)
    if($groups.Count -ne 9){throw 'Missing trie operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        $bytes=@($rows|ForEach-Object {[long]$_.bytes}|Sort-Object)
        $growth=@($rows|ForEach-Object {[long]$_.growth}|Sort-Object)
        if($Label -eq 'current' -and $rows[0].op -in 'full','part' -and ($growth[4] -ne 0 -or $bytes[4] -gt 4096)){
            throw "Unexpected full-index work $($group.Name)"
        }
        Write-Output "$Label $($group.Name) allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4])), storage +$($growth[2]) B ($($growth[0])..$($growth[4]))"
    }
}

if($Compare0460){
    if((Get-FileHash $Archive).Hash -ne 'f2728e31c54de870d864f1e3b7f2018c1669e5623b603d2979b51352d1b2e766'){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $Archive -DestinationPath "$dir/old"
    Measure-TrieBytes old "$dir/old"
}
Measure-TrieBytes net
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current trie library build failed'}
Measure-TrieBytes current '.artifacts/target/release'
