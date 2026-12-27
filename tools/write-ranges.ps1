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
Initialize-MeasuredProbe 'tools/write-ranges.rs' $dir $oracle $order '501 writes, 16 cycles per pass'
$previous=$env:DBREEZE_TEST_ROOT
try{
    $env:DBREEZE_TEST_ROOT="$dir/contract"
    dotnet $oracle range-contract $env:DBREEZE_TEST_ROOT
    if($LASTEXITCODE){throw 'StorageRegressionTests failed'}
}finally{$env:DBREEZE_TEST_ROOT=$previous}
'engine,mode,pass,turn,stage_ns,flush_ns,prepare_ns,finish_ns,bytes,checksum' | Set-Content "$dir/results.csv"
foreach($mode in 'disk-one','disk-many','memory-one','memory-many'){
    $data=@{}
    foreach($name in $order){
        $data[$name]=if($name -eq 'rust'){
            Invoke-MeasuredWorkload "$name-$mode" 501 "$dir/rust.exe" @("$dir/$name-$mode",$mode) $dir
        }else{
            Invoke-MeasuredWorkload "$name-$mode" 501 'dotnet' @($oracle,'write-ranges',"$dir/$name-$mode",$mode) $dir
        }
    }
    $data.alloc=& "$dir/alloc.exe" "$dir/alloc-$mode" $mode
    if($LASTEXITCODE){throw 'Allocation counters failed'}
    foreach($name in 'net8','rust','alloc'){
        if($data[$name].Count -ne 96){throw "Incomplete $name $mode"}
        for($i=0;$i -lt 96;$i++){
            $row=[long[]]($data[$name][$i].Split(','))
            if($row.Count -ne 8 -or $row[0] -ne [Math]::Floor($i/16) -or $row[1] -ne $i%16 -or
                $row[2] -le 0 -or $row[3] -lt 0 -or $row[4] -lt 0 -or $row[5] -lt 0 -or $row[6] -lt 0 -or
                $row[7] -ne [long]$data.net8[$i].Split(',')[7]){throw "Invalid $name $mode row $i"}
            if($name -eq 'alloc'){continue}
            if($name -eq 'rust'){$row[6]=[long]$data.alloc[$i].Split(',')[6]}
            "$name,$mode,$($row -join ',')" | Add-Content "$dir/results.csv"
        }
    }
    Write-Output "PASS $mode 96 storage cycles on both engines"
}
$lifetime = & "$dir/alloc.exe" --lifetime
if ($LASTEXITCODE -or $lifetime.Count -ne 5) {throw 'Expected five range lifetime samples'}
$csv = @('trial,first,large,reused,closed,dropped') + $lifetime
$csv | Set-Content "$dir/lifetime.csv"
$readings = $csv | ConvertFrom-Csv
if (($readings.trial -join ',') -ne '1,2,3,4,5') {throw 'Unexpected lifetime trial numbers'}
foreach ($row in $readings) {
    # "memory" is the only owned metadata in the closed probe.
    if ([long]$row.first -gt 32768 -or [long]$row.large -gt 32768 -or
        [long]$row.reused -gt 32768 -or [long]$row.closed -gt 6 -or [long]$row.dropped -ne 0) {
        throw "Unexpected retained range buffers at trial $($row.trial)"
    }
}
Write-Output "PASS bounded range capacity and release on close in $dir/lifetime.csv"
