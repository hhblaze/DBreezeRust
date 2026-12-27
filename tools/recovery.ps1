$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir="$PWD/.artifacts/bench/$([guid]::NewGuid())"
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
Expand-Archive ".artifacts/dist/$version/dbreeze-$version-x86_64-pc-windows-msvc.zip" $dir
rustc --edition 2024 -O --extern "dbreeze=$dir/libdbreeze.rlib" -L "dependency=$dir/deps" tools/recovery.rs -o "$dir/recovery.exe"
if($LASTEXITCODE){throw 'build failed'}
& "$PSScriptRoot/dotnet-env.ps1"
dotnet build tools/oracle/Oracle.csproj -c Release --artifacts-path "$dir/oracle" -p:NuGetAudit=false
if($LASTEXITCODE){throw 'Oracle build failed'}
$oracle="$dir/oracle/bin/Oracle/release/Oracle.dll"
cargo build --offline --locked --example interop --features crash-tests
if($LASTEXITCODE){throw 'Crash probe failed'}
& ./tools/build-hooks.ps1
$rust="$PWD/.artifacts/target/debug/examples/interop.exe"
$hooks="$PWD/.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll"
Write-Output $dir
'creator,phase,reader,round,microseconds' | Set-Content "$dir/recovery.csv"
foreach($writer in 'net8','rust'){
    foreach($phase in 'data','journal'){
        $src="$dir/$writer-$phase"
        & $rust create $src
        if($LASTEXITCODE){throw 'Creation failed'}
        try {
            if($writer -eq 'rust'){
                $env:DBREEZE_CRASH_AT=$phase
                & $rust extend $src
            }else{
                $env:DBREEZE_NET_CRASH_AT=if($phase -eq 'journal'){'journal.committed'}else{'journal.before-commit-marker'}
                $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash "$PWD/.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll").Hash
                dotnet $hooks extend $src
            }
            if($LASTEXITCODE -ne 86){throw 'Crash hook was not hit'}
        } finally {
            Remove-Item Env:DBREEZE_CRASH_AT,Env:DBREEZE_NET_CRASH_AT,Env:DBREEZE_REFERENCE_SHA256 -ErrorAction SilentlyContinue
        }
        foreach($reader in 'net8','rust'){
            $copies="$dir/$writer-$phase-$reader"
            New-Item -ItemType Directory $copies | Out-Null
            foreach($round in -1..4){Copy-Item -LiteralPath $src -Destination "$copies/$round" -Recurse}
            $lines=if($reader -eq 'net8'){dotnet $oracle bench-recover $copies $phase}else{& "$dir/recovery.exe" $copies $phase}
            if($LASTEXITCODE -or $lines.Count -ne 5){throw 'Incomplete recovery run'}
            $lines | ForEach-Object {"$writer,$phase,$reader,$_" | Add-Content "$dir/recovery.csv"}
            $values=$lines | ForEach-Object {[long]($_.Split(',')[-1])} | Sort-Object
            "$writer $phase $reader $($values[0])/$($values[2])/$($values[4]) us"
        }
    }
}
