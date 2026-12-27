# Run from the DBreezeRust checkout on Windows x64. Keep all intermediates under .artifacts.
[CmdletBinding()]
param(
    [string]$DBreezeDll,
    [string]$SQLiteArchive,
    [switch]$Offline,
    [string]$Output,
    [ValidateSet('v1', 'v2', 'v3')]
    [string]$Edition = 'v1'
)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Windows x64 required'
}
$save = @{}
foreach ($name in @('DOTNET_ADD_GLOBAL_TOOLS_TO_PATH','DOTNET_CLI_HOME','DOTNET_CLI_TELEMETRY_OPTOUT',
    'DOTNET_GENERATE_ASPNET_CERTIFICATE','DOTNET_TieredCompilation','DOTNET_CLI_USE_MSBUILD_SERVER',
    'MSBUILDUSESERVER','TEMP','TMP','CARGO_TARGET_DIR')) {
    $save[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
Push-Location "$PSScriptRoot/../.."
try {
    & ./tools/dotnet-env.ps1
    $PSNativeCommandUseErrorActionPreference = $true
    $w = "$PWD/.artifacts/bench148-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $w | Out-Null
    Write-Output "Run directory $w"
    if (!$Output) { $Output = "$w/report" }
    $build = (Get-Content -LiteralPath "$PSScriptRoot/builds.json" -Raw | ConvertFrom-Json -AsHashtable)[$Edition]
    if (!$DBreezeDll) { $DBreezeDll = $build.path }
    $dll = (Resolve-Path -LiteralPath $DBreezeDll).Path
    if ((Get-FileHash -LiteralPath $dll).Hash -ne $build.sha256) {
        throw "Expected DBreeze 1.148.2026.1225 net8.0 $Edition with SHA-256 $($build.sha256)"
    }
    Set-Content -LiteralPath "$w/edition.txt" -Value $Edition -Encoding ascii
    Write-Output "Edition $Edition SHA-256 $($build.sha256)"
    $env:DOTNET_TieredCompilation = '0'
    $env:DOTNET_CLI_USE_MSBUILD_SERVER = '0'
    $env:MSBUILDUSESERVER = '0'
    $env:TEMP = $env:TMP = $w
    $env:CARGO_TARGET_DIR = if ($Edition -eq 'v3') { "$w/target" } else { "$PWD/.artifacts/target" }
    if ($Edition -eq 'v3' -and (rustc -V) -notlike 'rustc 1.101.0 *') {
        throw 'Use rustc 1.101.0 for the optimized Windows comparison.'
    }
    if ((cargo metadata --offline --locked --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version -ne '0.117.0') {
        throw 'Check Rust version before reusing report labels'
    }
    if ($SQLiteArchive) {
        Copy-Item -LiteralPath $SQLiteArchive -Destination "$w/sqlite.zip"
    } elseif (!$Offline) {
        Invoke-WebRequest -Uri 'https://sqlite.org/2026/sqlite-dll-win-x64-3550000.zip' -OutFile "$w/sqlite.zip"
    } else { throw 'Supply -SQLiteArchive when offline' }
    python -B "$PSScriptRoot/prepare.py" $w
    $sources = @()
    if ($Offline) { $sources = @('--source', "$env:USERPROFILE/.nuget/packages") }
    foreach ($project in 'Api', 'Core', 'Layout') {
        dotnet build "$PSScriptRoot/$project.csproj" -c Release --artifacts-path $w "-p:DBreezeDll=$dll" "-p:InputDir=$w" -p:NuGetAudit=false -p:UseSharedCompilation=false @sources
    }
    dotnet "$w/bin/Core/release/Core.dll" export $w "$w/sqlite3.dll"
    . ./tools/rust-deps.ps1
    $deps = Get-DBreezeRustDependencies -BuildOptions @('--release')
    $library = "dbreeze=$env:CARGO_TARGET_DIR/release/libdbreeze.rlib"
    rustc -O --edition 2024 --extern $library @deps tools/windows-api/compare.rs -o "$w/api.exe"
    rustc -O --edition 2024 --extern $library @deps tools/windows-148/core.rs -o "$w/rust.exe"
    rustc -O --edition 2024 --extern $library @deps tools/windows-148/layout.rs -o "$w/layout.exe"
    python -B -u "$PSScriptRoot/api.py" $w
    python -B -u "$PSScriptRoot/core.py" $w --smoke
    python -B -u "$PSScriptRoot/core.py" $w
    python -B -u "$PSScriptRoot/layout.py" $w
    python -B "$PSScriptRoot/render.py" $w $Output
} finally {
    Pop-Location
    foreach ($name in $save.Keys) {
        [Environment]::SetEnvironmentVariable($name, $save[$name], 'Process')
    }
}
