param([switch]$Compare0380)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir=".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir|Out-Null
Write-Output $dir
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if($LASTEXITCODE){throw 'Allocation counter build failed'}
function Measure-FieldAllocations([string]$Label,[string]$Library){
    $counter="$PWD/.artifacts/bench-alloc/release"
    $exe="$dir/$Label.exe"
    rustc --edition 2024 -O --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/scalar-alloc.rs -o $exe
    if($LASTEXITCODE){throw "Instrumented build failed $Label"}
    $report="$dir/$Label.csv"
    'type,op,trial,count,width,bytes'|Set-Content $report
    & $exe|Add-Content $report
    if($LASTEXITCODE){throw "Counter failed $Label"}
    $data=Import-Csv $report
    $groups=@($data|Group-Object -Property type,op)
    if($groups.Count -ne 24){throw 'Missing field operations'}
    foreach($group in $groups){
        $rows=$group.Group
        if($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4'){throw 'Missing repeats'}
        $per=@($rows|ForEach-Object {[long]$_.bytes/[long]$_.count}|Sort-Object)
        $expected=switch($rows[0].op){
            'some' { [int]$rows[0].width+1 }
            'encode' { [int]$rows[0].width }
            default { 0 }
        }
        if($Label -eq 'current' -and ($per[0] -ne $expected -or $per[4] -ne $expected)){
            throw "Unexpected allocations $($group.Name) expected $expected, got $per"
        }
        Write-Output "$Label $($group.Name) $($per[2]) B/op $($per[0])..$($per[4])"
    }
}
if($Compare0380){
    $archive=".artifacts/dist/0.38.0/dbreeze-0.38.0-x86_64-pc-windows-msvc.zip"
    if((Get-FileHash $archive).Hash -ne '6b92fddf3e0cbc9803a19b02a3eaaecd211f94741215ffe50177c4ade0e8c578'){throw 'Unexpected baseline package'}
    Expand-Archive -LiteralPath $archive -DestinationPath "$dir/old"
    Measure-FieldAllocations old "$dir/old"
}
cargo build --offline --locked --release --lib
if($LASTEXITCODE){throw 'Current field library build failed'}
Measure-FieldAllocations current '.artifacts/target/release'
