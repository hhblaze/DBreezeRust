$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
& ./tools/verify-reference.ps1 -Reference 1.149
$source="$PWD/.artifacts/dbreeze-net8-reference-1.149.2026.1227-1e5af7b3/hooks/DBreeze.dll"
$out="$PWD/.artifacts/hooks-1.149.2026.1227"
$bin="$out/bin/DBreeze.Net8/release"
$dll="$bin/DBreeze.dll"
$hookHash=(Get-FileHash -LiteralPath $source).Hash
New-Item -ItemType Directory -Force -Path $bin | Out-Null
if (Test-Path -LiteralPath $dll) {
    if ((Get-FileHash -LiteralPath $dll).Hash -cne $hookHash) {
        throw "Unexpected assembly in $dll"
    }
} else {
    Copy-Item -LiteralPath $source -Destination $dll
}
dotnet build tools/oracle/Oracle.csproj -c Release --artifacts-path $out -p:DBreezeBaseline=1.149 "-p:DBreezeAssemblyReference=$dll" "-p:DBreezeHookHash=$hookHash" -p:NuGetAudit=false
if($LASTEXITCODE){throw 'Instrumented probe build failed'}
