# 1.149 is the acceptance reference. The unversioned directory is
# reserved for the archived API digests until their individual migration.
param(
    [ValidateSet('1.138','1.143','1.144','1.145','1.146','1.147','1.148','1.149')][string]$Reference='1.149',
    [string]$AssemblyPath
)
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if ($Reference -ne '1.149') { Write-Output "HISTORICAL DBreeze $Reference" }
$out = if ($Reference -eq '1.143') { "$PWD/.artifacts/oracle" } else { "$PWD/.artifacts/oracle-$Reference" }
$properties = @("-p:DBreezeBaseline=$Reference")
if (!$AssemblyPath -and $Reference -eq '1.149') {
    . "$PSScriptRoot/release-package.ps1"
    $AssemblyPath = Get-DBreezeReleaseDll -BuildRoot "$PWD/.artifacts/interop-build" -RequiredVersion 1.149.2026.1227
}
if ($AssemblyPath) {
    $properties += "-p:DBreezeAssemblyReference=$((Resolve-Path -LiteralPath $AssemblyPath).Path)"
}
dotnet build tools/oracle/Oracle.csproj -c Release --artifacts-path $out -p:NuGetAudit=false @properties
if ($LASTEXITCODE) {throw 'Oracle build failed'}
$identity = dotnet "$out/bin/Oracle/release/Oracle.dll" reference
if ($LASTEXITCODE -or $identity -notlike "$Reference.* release") {throw "Unexpected DBreeze $Reference reference: $identity"}
Write-Output $identity
