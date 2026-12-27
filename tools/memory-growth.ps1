param([switch]$Reverse, [ValidateRange(1,16)][int]$Windows=16)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
. ./tools/measure-workload.ps1
& ./tools/build-oracle.ps1
$oracle="$PWD/.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory $dir | Out-Null
Write-Output $dir
$order=@('net8','rust')
if($Reverse){[array]::Reverse($order)}
Initialize-MeasuredProbe 'tools/memory-growth.rs' $dir $oracle $order "windows $Windows"
'engine,reader,pass,inserted,ns,insert_ns,commit_ns,p50_ns,p95_ns,p99_ns,bytes' | Set-Content "$dir/results.csv"
foreach($mode in 'free','held'){
    $data=@{}
    foreach($name in $order){
        $data[$name]=if($name -eq 'rust'){
            Invoke-MeasuredWorkload "$name-$mode" ($Windows*65536) "$dir/rust.exe" @($mode,$Windows) $dir
        }else{
            Invoke-MeasuredWorkload "$name-$mode" ($Windows*65536) 'dotnet' @($oracle,'memory-growth',$mode,$Windows) $dir
        }
        Write-Output "Completed $name $mode"
    }
    $data.alloc=& "$dir/alloc.exe" $mode $Windows
    if($LASTEXITCODE){throw 'Allocation counters failed'}
    foreach($name in 'net8','rust','alloc'){
        if($data[$name].Count -ne 6*$Windows){throw "Incomplete $name $mode"}
        for($i=0;$i -lt 6*$Windows;$i++){
            $row=[long[]]($data[$name][$i].Split(','))
            if($row.Count -ne 9 -or $row[0] -ne [Math]::Floor($i/$Windows) -or $row[1] -ne (1+$i%$Windows)*65536 -or
                $row[2] -lt ($row[3]+$row[4]) -or $row[3] -le 0 -or $row[4] -le 0 -or
                $row[5] -le 0 -or $row[5] -gt $row[6] -or $row[6] -gt $row[7] -or
                ($name -ne 'rust' -and $row[8] -le 0)){throw "Invalid $name $mode row $i"}
            if($name -eq 'alloc'){continue}
            if($name -eq 'rust'){$row[8]=[long]$data.alloc[$i].Split(',')[8]}
            "$name,$mode,$($row -join ',')" | Add-Content "$dir/results.csv"
        }
    }
}
$measured=Import-Csv "$dir/results.csv" | Where-Object pass -ne '0'
foreach($group in ($measured | Group-Object engine,reader,inserted)){
    if($group.Count -ne 5){throw "Invalid samples $($group.Name)"}
    $ns=$group.Group.ns | ForEach-Object {[long]$_} | Sort-Object
    $bytes=$group.Group.bytes | ForEach-Object {[long]$_} | Sort-Object
    Write-Output "$($group.Name) median_ns=$($ns[2]) min=$($ns[0]) max=$($ns[4]) bytes=$($bytes[2])"
}
