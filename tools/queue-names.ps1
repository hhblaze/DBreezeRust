param([switch]$LegacyOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
$folder=".artifacts/queue-names/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $folder | Out-Null
Write-Output $folder
& ./tools/build-probes.ps1 -Reference 1.149
$probe='.artifacts/probes-1.149/bin/Probes/release/Probes.dll'
cargo build --locked --offline --lib
if($LASTEXITCODE){throw 'Rust build failed'}
$lib='.artifacts/target/debug'
rustc --edition 2024 -D warnings --extern "dbreeze=$lib/libdbreeze.rlib" -L "dependency=$lib/deps" tools/queue_names.rs -o "$folder/queue_names.exe"
if($LASTEXITCODE){throw 'Rust queue probe build failed'}
$options = @()
if ($LegacyOnly) { $options += '--legacy-only' }
python -B -u tools/queue_names.py $probe "$folder/queue_names.exe" $folder @options
if($LASTEXITCODE){throw 'WABI table name diagnostic failed'}
