# Build the release reader and the independent crash writer from durable inputs.
# No archived probe, manifest or previously extracted DLL is required.
param([Parameter(Mandatory)][string]$BuildRoot)
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/dotnet-env.ps1"
$net = [IO.Path]::GetFullPath("$PSScriptRoot/../../DBreeze")
$oracle = Join-Path $PSScriptRoot 'oracle/Oracle.csproj'
$BuildRoot = [IO.Path]::GetFullPath($BuildRoot)

. "$PSScriptRoot/release-package.ps1"

function New-InteropOracle([string]$Dll, [string]$Mode) {
    $out = Join-Path $BuildRoot $Mode
    $sha = (Get-FileHash -LiteralPath $Dll -Algorithm SHA256).Hash
    $version = [Reflection.AssemblyName]::GetAssemblyName($Dll).Version.ToString()
    $properties = @('-p:DBreezeBaseline=interop', "-p:DBreezeAssemblyReference=$Dll",
        "-p:InteropVersion=$version", "-p:InteropHash=$sha")
    if ($Mode -eq 'hooks') { $properties += "-p:DBreezeHookHash=$sha" }
    dotnet build $oracle -c Release --artifacts-path $out -p:NuGetAudit=false @properties |
        Out-Host
    if ($LASTEXITCODE) { throw "Failed to build $Mode oracle" }
    $runner = Join-Path $out 'bin/Oracle/release/Oracle.dll'
    $previous = $env:DBREEZE_REFERENCE_SHA256
    try {
        if ($Mode -eq 'hooks') { $env:DBREEZE_REFERENCE_SHA256 = $sha }
        $identity = dotnet $runner reference
        if ($LASTEXITCODE -or $identity -cne "$version $sha $Mode") {
            throw "Unexpected $Mode oracle identity: $identity"
        }
    } finally { $env:DBREEZE_REFERENCE_SHA256 = $previous }
    return [pscustomobject]@{ Runner = $runner; Identity = $identity; Hash = $sha }
}

$release = New-InteropOracle (Get-DBreezeReleaseDll -BuildRoot $BuildRoot) release
$engine = Join-Path $BuildRoot 'engine'
dotnet build "$net/DBreeze.Net8/DBreeze.Net8.csproj" -c Release --artifacts-path $engine `
    "-p:OutputPath=$engine/bin/" -p:DBreezeDurabilityTestHooks=true -p:SignAssembly=false -p:GenerateDocumentationFile=false `
    -p:NuGetAudit=false | Out-Host
if ($LASTEXITCODE) { throw 'Failed to build the .NET crash writer' }
$hooks = New-InteropOracle "$engine/bin/DBreeze.dll" hooks
return [pscustomobject]@{ Release = $release; Hooks = $hooks }
