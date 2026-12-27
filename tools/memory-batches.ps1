param([string[]]$Baseline = @(), [switch]$Replay, [switch]$Deletes, [switch]$LargeReads, [switch]$WithHistory)
$ErrorActionPreference = 'Stop'
if ([int]$Replay.IsPresent + [int]$Deletes.IsPresent + [int]$LargeReads.IsPresent -gt 1) {throw 'Choose one benchmark mode'}
Set-Location "$PSScriptRoot/.."
$dir = ".artifacts/bench/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $dir | Out-Null
Write-Output $dir
if (!$Replay -and !$Deletes -and !$LargeReads) { & ./tools/build-oracle.ps1 }
if ($Deletes) {
    $references = @('1.149')
    if ($WithHistory) { $references += '1.143' }
    foreach ($ref in $references) {
        & ./tools/build-oracle.ps1 -Reference $ref
        $root = if ($ref -eq '1.149') {'.artifacts/oracle-1.149'} else {'.artifacts/oracle'}
        $expected = if ($ref -eq '1.149') {'missing missing'} else {'range row'}
        $links = @(dotnet "$root/bin/Oracle/release/Oracle.dll" memory-delete-links)
        if ($LASTEXITCODE -or $links.Count -ne 18) { throw "Incomplete link checks for $ref" }
        foreach ($mode in 'clear','delete','replace') {
            foreach ($count in 1,32,256,257,4096,5000) {
                if ($links -cnotcontains "$mode $count $expected") {throw "Unexpected link for $ref $mode $count"}
            }
        }
        Write-Output "PASS $ref 18 MEMORY cases after commit and reopen"
    }
}
cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
if ($LASTEXITCODE) {throw 'Allocation counter build failed'}
cargo build --offline --locked --release --lib
if ($LASTEXITCODE) {throw 'Current library build failed'}

function Measure-MemoryBatches([string]$Label, [string]$Library) {
    $report = "$dir/$Label.csv"
    $header = if ($Deletes -or $LargeReads) {'count,step,trial,bytes,direct'} else {'count,step,trial,bytes'}
    $header | Set-Content $report
    if ($Label -eq 'net') {
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll memory-batches | Add-Content $report
    } else {
        $counter = "$PWD/.artifacts/bench-alloc/release"
        $exe = "$dir/$Label.exe"
        $extra = @()
        if ($Replay) { $extra = @('--cfg','replay') }
        if ($Deletes) { $extra = @('--cfg','deletions') }
        if ($Deletes -and $Label -eq 'current') { $extra += @('--cfg','check_links') }
        if ($LargeReads) { $extra = @('--cfg','large_reads') }
        rustc --edition 2024 -O @extra --extern "dbreeze=$Library/libdbreeze.rlib" -L "dependency=$Library/deps" --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" tools/memory-batches.rs -o $exe
        if ($LASTEXITCODE) {throw "Instrumented build failed $Label"}
        & $exe | Add-Content $report
    }
    if ($LASTEXITCODE) {throw "Measurement failed $Label"}
    $all = @(Import-Csv $report)
    $expected = if ($Replay) {15} elseif ($LargeReads) {25} else {90}
    if ($all.Count -ne $expected) {throw "Unexpected measurement count $Label"}
    $counts = if ($Replay) {257,1024,4096} elseif ($LargeReads) {524288,786432,1048576,1114112,2097152} elseif ($Deletes) {1,32,256,257,4096,5000} else {1,16,64,128,257,512,10000}
    foreach ($n in $counts) {
        $sizes = if ($Replay) {0} elseif ($LargeReads) {'partial'} elseif ($Deletes) {'clear','delete','replace'} else {1,16,$n | Sort-Object -Unique}
        foreach ($size in $sizes) {
            if (!$Deletes -and !$LargeReads -and $size -gt $n) {continue}
            $rows = @($all | Where-Object {[int]$_.count -eq $n -and $_.step -eq [string]$size})
            if ($rows.Count -ne 5 -or ($rows.trial -join ',') -ne '0,1,2,3,4') {
                throw "Missing or duplicate repeats $Label $n $size"
            }
            $bytes = @($rows | ForEach-Object {[long]$_.bytes} | Sort-Object)
            if ($bytes[0] -le 0) {throw 'Invalid counter result'}
            $operation = if ($Replay) {'SelectDirect offset 4'} else {"$size per commit"}
            if ($Deletes -or $LargeReads) {
                $direct = @($rows.direct | Sort-Object -Unique)
                if ($direct.Count -ne 1 -or $direct[0] -notin 'true','false' -or
                    ($Label -eq 'current' -and $direct[0] -ne 'true')) {
                    throw "Inconsistent SelectDirect $Label $n $size"
                }
                $operation = "$size direct=$($direct[0])"
                if ($LargeReads) {
                    if ($direct[0] -eq 'false') {
                        Write-Output "$Label $n bytes unavailable"
                    } else {
                        Write-Output "$Label $n bytes SelectDirect offset 2 plus 17 bytes allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4]))"
                    }
                    continue
                }
            }
            Write-Output "$Label $n rows $operation allocated $($bytes[2]) B ($($bytes[0])..$($bytes[4]))"
        }
    }
}

if (!$Replay -and !$Deletes -and !$LargeReads) { Measure-MemoryBatches net }
for ($i=0; $i -lt $Baseline.Count; $i++) {
    $lib = (Resolve-Path -LiteralPath $Baseline[$i]).Path
    Write-Output "baseline$i $lib"
    Measure-MemoryBatches "baseline$i" $lib
}
Measure-MemoryBatches current '.artifacts/target/release'
