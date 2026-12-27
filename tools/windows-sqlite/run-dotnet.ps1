# Measure only DBreeze .NET 1.149 for the existing Windows x64 comparison.
[CmdletBinding()]
param(
    [string] $Python = 'python',
    [switch] $Offline
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Windows x64 is required'
}

$pythonExe = (Get-Command $Python -CommandType Application).Source
$saved = @{}
foreach ($key in 'DOTNET_ADD_GLOBAL_TOOLS_TO_PATH', 'DOTNET_CLI_HOME', 'DOTNET_CLI_TELEMETRY_OPTOUT',
    'DOTNET_GENERATE_ASPNET_CERTIFICATE', 'DOTNET_TieredCompilation', 'DOTNET_CLI_USE_MSBUILD_SERVER',
    'MSBUILDUSESERVER', 'TEMP', 'TMP') {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
}

Push-Location "$PSScriptRoot/../.."
try {
    & ./tools/verify-reference.ps1
    & ./tools/dotnet-env.ps1
    $work = [IO.Path]::GetFullPath(".artifacts/sqlite-dotnet-$([guid]::NewGuid().ToString('N'))")
    New-Item -ItemType Directory -Path $work | Out-Null
    Write-Output "Benchmark directory: $work"
    $env:TEMP = $env:TMP = $work
    $env:DOTNET_TieredCompilation = '0'
    $env:DOTNET_CLI_USE_MSBUILD_SERVER = '0'
    $env:MSBUILDUSESERVER = '0'
    $reference = (Resolve-Path '.artifacts/dbreeze-net8-reference-1.149.2026.1227-1e5af7b3/DBreeze.dll').Path

    $script = @'
from pathlib import Path
import sys
sys.path.insert(0, str(Path("tools/windows-148").resolve()))
from prepare import stage_suite
stage_suite(Path(sys.argv[1]))
'@
    $script | & $pythonExe -B - $work
    $sources = if ($Offline) { @('--source', "$env:USERPROFILE/.nuget/packages") } else { @() }
    $build = @('build', "$PSScriptRoot/DotNet.csproj", '-c', 'Release', '--artifacts-path', $work,
        "-p:DBreezeDll=$reference", "-p:InputDir=$work", '-p:NuGetAudit=false', '-p:UseSharedCompilation=false')
    dotnet @build @sources
    & $pythonExe -B -u "$PSScriptRoot/measure_dotnet.py" $work "$work/run"
} finally {
    Pop-Location
    foreach ($key in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($key, 'Process', $saved[$key])
    }
}
