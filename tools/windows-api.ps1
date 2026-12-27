# Historical comparison only. The acceptance reference is 1.149.
[CmdletBinding()]
param([string]$ReportDirectory)
$ErrorActionPreference='Stop'
$saved = @{}
foreach ($name in @('DOTNET_ADD_GLOBAL_TOOLS_TO_PATH', 'DOTNET_CLI_HOME', 'DOTNET_CLI_TELEMETRY_OPTOUT',
        'DOTNET_GENERATE_ASPNET_CERTIFICATE', 'MSBUILDUSESERVER', 'DOTNET_CLI_USE_MSBUILD_SERVER',
        'TEMP', 'TMP', 'DOTNET_TieredCompilation', 'CARGO_TARGET_DIR')) {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
Push-Location "$PSScriptRoot/.."
try {
    $env:CARGO_TARGET_DIR = "$PWD/.artifacts/target"
    & ./tools/dotnet-env.ps1
    if(-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64'){
        throw 'Windows AMD64 required'
    }
    if((cargo metadata --offline --locked --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version -ne '0.117.0'){
        throw 'Update the version and reference records before the next comparison'
    }
    $run="$PWD/.artifacts/windows-api/$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $run | Out-Null
    Write-Output "Work directory $run"
    $env:MSBUILDUSESERVER='0'
    $env:DOTNET_CLI_USE_MSBUILD_SERVER='0'
    $env:TEMP=$run
    $env:TMP=$run
    $env:DOTNET_TieredCompilation='0'
    foreach($version in '1.138','1.147'){
        dotnet build tools/windows-api/Compare.csproj -c Release --artifacts-path "$run/$version" "-p:DBreezeBaseline=$version" -p:NuGetAudit=false
        if($LASTEXITCODE){throw "Benchmark build failed for $version"}
    }
    cargo build --lib --release --locked --offline
    if($LASTEXITCODE){throw 'Rust build failed'}
    rustc -O --edition 2024 --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps tools/windows-api/compare.rs -o "$run/compare.exe"
    if($LASTEXITCODE){throw 'Rust benchmark build failed'}
    python -B -u tools/windows-api/measure.py $run
    if($LASTEXITCODE){throw 'Measurement failed'}
    if(!$ReportDirectory){$ReportDirectory="$run/report"}
    python -B tools/windows-api/report.py $run $ReportDirectory
    if($LASTEXITCODE){throw 'Report failed'}
} finally {
    Pop-Location
    foreach ($name in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process')
    }
}
