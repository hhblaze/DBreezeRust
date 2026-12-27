param([switch]$Quick, [switch]$UseExistingOracle)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if(!$UseExistingOracle){ & ./tools/build-oracle.ps1 }
$folder=".artifacts/vector-quality/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $folder | Out-Null
Write-Output $folder
$buildProfile=if($Quick){'debug'}else{'release'}
$buildArgs=@(if(!$Quick){'--release'})
cargo build --offline --locked --lib @buildArgs
if($LASTEXITCODE){throw 'Vector quality library build failed'}
$lib=".artifacts/target/$buildProfile"
rustc -O --edition 2024 --extern "dbreeze=$lib/libdbreeze.rlib" -L "dependency=$lib/deps" tools/quality.rs -o "$folder/quality.exe"
if($LASTEXITCODE){throw 'Vector quality probe build failed'}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
$identity=dotnet $oracle reference
if($LASTEXITCODE -or $identity -cne '1.149.2026.1227 1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A release'){throw 'Unexpected quality reference'}
$rows=@(if($Quick){'1024','f32','m4','p1','p4'}else{'10000'})
$envInfo=@($env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString)
$envInfo+=$identity
$envInfo+=rustc -Vv
$envInfo+=dotnet --list-runtimes
$envInfo+=python --version
$envInfo|Set-Content "$folder/environment.txt"
python -B tools/vector-quality.py $folder $oracle "$folder/quality.exe" @rows
if($LASTEXITCODE){throw "Vector quality comparison failed in $folder"}
