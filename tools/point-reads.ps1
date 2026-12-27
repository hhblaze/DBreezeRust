param([switch]$Reverse)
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
Initialize-MeasuredProbe 'tools/point-reads.rs' $dir $oracle $order '65536 keys, 128 nested tables'
'engine,mode,pass,phase,kind,count,ns,p50_ns,p95_ns,p99_ns,bytes,checksum,pages,nodes' | Set-Content "$dir/results.csv"
foreach($mode in 'memory','mask','disk','no-pages','no-nodes'){
    $data=@{}
    $names=if($mode.StartsWith('no-')){@('rust')}else{$order}
    foreach($name in $names){
        $data[$name]=if($name -eq 'rust'){
            Invoke-MeasuredWorkload "$name-$mode" 65536 "$dir/rust.exe" @("$dir/$name-$mode",$mode) $dir
        }else{
            Invoke-MeasuredWorkload "$name-$mode" 65536 'dotnet' @($oracle,'point-reads',"$dir/$name-$mode",$mode) $dir
        }
        Write-Output "Completed $name $mode"
    }
    $data.alloc=& "$dir/alloc.exe" "$dir/alloc-$mode" $mode
    if($LASTEXITCODE){throw 'Allocation counters failed'}
    foreach($name in $data.Keys){
        if($data[$name].Count -ne 48){throw "Incomplete $name $mode"}
        for($i=0;$i -lt 48;$i++){
            $row=$data[$name][$i].Split(',')
            $shape=@([int][Math]::Floor($i/8),@('first','repeat','same','updated')[($i%8) -shr 1],@('main','nested')[$i%2],@(65536,128)[$i%2])
            if($row.Count -ne 12 -or ($row[0..3] -join ',') -cne ($shape -join ',') -or
                [long]$row[4] -le 0 -or [long]$row[5] -lt 0 -or [long]$row[5] -gt [long]$row[6] -or
                [long]$row[6] -gt [long]$row[7] -or ($name -ne 'rust' -and [long]$row[8] -lt 0) -or
                $row[9] -cne $data.rust[$i].Split(',')[9]){throw "Invalid $name $mode row $i"}
            if($name -eq 'alloc'){continue}
            if($name -eq 'rust'){
                $row[8]=$data.alloc[$i].Split(',')[8]
                if(($mode -eq 'no-pages' -and $row[10] -ne '0') -or ($mode -eq 'no-nodes' -and $row[11] -ne '0')){
                    throw "Disabled cache retained entries in $mode"
                }
            }
            "$name,$mode,$($row -join ',')" | Add-Content "$dir/results.csv"
        }
    }
}
& "$dir/rust.exe" "$dir/net8-disk" verify
if($LASTEXITCODE){throw 'Rust validation of Net8 tables failed'}
dotnet $oracle point-reads "$dir/rust-disk" verify
if($LASTEXITCODE){throw 'Net8 validation of Rust tables failed'}
Write-Output 'PASS all primary and nested values in both directions after reopen'
Import-Csv "$dir/results.csv" | Where-Object pass -ne '0' | Group-Object engine,mode,phase,kind | ForEach-Object {
    if($_.Count -ne 5){throw "Invalid samples $($_.Name)"}
    $ns=$_.Group.ns | ForEach-Object {[long]$_} | Sort-Object
    $bytes=$_.Group.bytes | ForEach-Object {[long]$_} | Sort-Object
    Write-Output "$($_.Name) median_ns=$($ns[2]) min=$($ns[0]) max=$($ns[4]) bytes=$($bytes[2])"
}
