param([switch]$Compare0440,[string]$Archive='.artifacts/dist/0.44.0/dbreeze-0.44.0-x86_64-pc-windows-msvc.zip')
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Measure-StorageBytes([string]$Label,[string]$Library){
    $counter="$PWD/.artifacts/bench-alloc/release"
    $exe="$dir/$Label.exe"
    $flags=@()
    if($Label -eq 'old'){$flags=@('--cfg','baseline')}
    rustc --edition 2024 -O @flags --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/storage-alloc.rs -o $exe
    if($LASTEXITCODE){throw "Instrumented build failed $Label"}
    $report="$dir/$Label.csv"
    'width,slots,op,trial,count,bytes'|Set-Content $report
    & $exe|Add-Content $report
    if($LASTEXITCODE){throw "Counter failed $Label"}
    $data=Import-Csv $report
    $groups=@($data|Group-Object -Property width,slots,op)
    $expected=if($Label -eq 'old'){14}else{20}
    if($groups.Count -ne $expected){throw 'Missing storage operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        $per=@($rows|ForEach-Object {[long]$_.bytes/[long]$_.count}|Sort-Object)
        $target=if($rows[0].op -in 'read','link0','link1'){[int]$rows[0].width}else{0}
        if($Label -eq 'current' -and ($per[0] -ne $target -or $per[4] -ne $target)){
            throw "Unexpected allocations $($group.Name) expected $target, got $per"
        }
        Write-Output "$Label $($group.Name) $($per[2]) B/op $($per[0])..$($per[4])"
    }
}
if($Compare0440){
    if((Get-FileHash $Archive).Hash -ne '78af734193f666030c06b775c472fca960d7073b27a5ded99962c2382db63b0e'){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $Archive -DestinationPath "$dir/old"
    Measure-StorageBytes old "$dir/old"
}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current storage library build failed'}
Measure-StorageBytes current '.artifacts/target/release'
