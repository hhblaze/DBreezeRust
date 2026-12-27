param([int[]]$Sizes=@(10000,100000,1000000))
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
$exe=(cargo build --offline --release --bench crud --message-format=json | ConvertFrom-Json | Where-Object { $_.target.name -eq 'crud' -and $_.executable }).executable
if($LASTEXITCODE -or !$exe){throw 'Benchmark build failed'}
$out="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $out | Out-Null
"runtime,n,round,insert_commit_us,read_us,checksum" | Set-Content "$out/crud.csv"
foreach($n in $Sizes){
    foreach($runtime in 'net8','rust'){
        $lines=if($runtime -eq 'net8'){dotnet $oracle bench $n}else{& $exe $n}
        if($LASTEXITCODE -or $lines.Count -ne 5){throw 'incomplete measurements'}
        foreach($line in $lines){
            if([long]($line.Split(',')[-1]) -ne ([long]$n*($n-1)/2)){throw 'checksum'}
            "$runtime,$line" | Add-Content "$out/crud.csv"
        }
    }
}
Import-Csv "$out/crud.csv" | Group-Object runtime,n | ForEach-Object {
    $ins=$_.Group.insert_commit_us | ForEach-Object {[long]$_} | Sort-Object
    $read=$_.Group.read_us | ForEach-Object {[long]$_} | Sort-Object
    "$($_.Name) write us min/median/max $($ins[0])/$($ins[2])/$($ins[4]) read us $($read[0])/$($read[2])/$($read[4])"
}
Write-Output "$out/crud.csv"
