# Optional large-array exchange. Reserve memory for one input at a time.
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if(!$IsWindows -or ![Environment]::Is64BitProcess){throw 'Use 64-bit PowerShell 7 on Windows'}
$folder=".artifacts/double-limits/$([guid]::NewGuid())"
New-Item -ItemType Directory $folder|Out-Null
& ./tools/build-oracle.ps1
cargo build --offline --locked --lib --release
if($LASTEXITCODE){throw 'Double array build failed'}
$exe="$folder/limits.exe"
rustc --edition 2024 -O --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps tools/byte_actions.rs -o $exe
if($LASTEXITCODE){throw 'Double array probe link failed'}
function Assert-SampleMemory {
    $os=Get-CimInstance Win32_OperatingSystem -ErrorAction Stop
    if($os.FreePhysicalMemory -lt 10485760 -or $os.FreeVirtualMemory -lt 12582912){
        throw 'Large-array sample needs at least 10 GiB free physical and 12 GiB free virtual memory'
    }
}
foreach($n in 268435449,268435455,268435456,536870911,536870912,536870915){
    $entry="$n ArgumentOutOfRangeException"
    Assert-SampleMemory
    $net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll double-limit $n
    if($LASTEXITCODE -or ($net -join '') -cne $entry){throw "Review DLL array result $n [$net]"}
    Assert-SampleMemory
    $rust=& $exe $n
    if($LASTEXITCODE -or ($rust -join '') -cne $entry){throw "Review Rust array result $n [$rust]"}
    Write-Output "PASS $entry"
}
Write-Output 'PASS DBreeze 1.149 rejects oversized double arrays before allocating the output'
