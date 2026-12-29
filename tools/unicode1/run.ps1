# Windows x64. Keep the two checkouts as siblings. Only the comparison
# needs a previous DLL, an extracted Rust binary ZIP and the old wheel.
[CmdletBinding()]
param(
    [string]$Python = 'python',
    [string]$Ucd,
    [ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9_-]+$')]
    [string]$WorkName = ('unicode1-' + [guid]::NewGuid()),
    [string]$PreviousDll,
    [string]$PreviousRust,
    [string]$PreviousWheel
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$pythonExe = (Get-Command $Python -CommandType Application).Source
$compare = $PreviousDll -or $PreviousRust -or $PreviousWheel
if ($compare) {
    if (!$PreviousDll -or !$PreviousRust -or !$PreviousWheel) {
        throw 'Supply all three previous builds for timing.'
    }
    $PreviousDll = (Resolve-Path -LiteralPath $PreviousDll).Path
    $PreviousRust = (Resolve-Path -LiteralPath $PreviousRust).Path
    $PreviousWheel = (Resolve-Path -LiteralPath $PreviousWheel).Path
}
if ($Ucd) { $Ucd = (Resolve-Path -LiteralPath $Ucd).Path }

Push-Location "$PSScriptRoot/../.."
$prior = @{}
foreach ($key in 'TEMP','TMP','DOTNET_CLI_HOME','DOTNET_ADD_GLOBAL_TOOLS_TO_PATH',
    'DOTNET_CLI_TELEMETRY_OPTOUT','DOTNET_GENERATE_ASPNET_CERTIFICATE','PYTHONUTF8','PYTHONDONTWRITEBYTECODE') {
    $prior[$key] = [Environment]::GetEnvironmentVariable($key,'Process')
}
try {
    & ./tools/dotnet-env.ps1
    $stage = Join-Path $PWD ('.artifacts/' + $WorkName)
    New-Item -ItemType Directory -Force "$stage/temp" | Out-Null
    $env:TEMP = $env:TMP = "$stage/temp"
    $env:PYTHONDONTWRITEBYTECODE = '1'
    $env:PYTHONUTF8 = '1'
    Write-Output "Unicode1 output $stage"
    $optional = @()
    if ($Ucd) {
        & $pythonExe -B "$PSScriptRoot/generate.py" $Ucd --dotnet ../DBreeze/DBreeze.Net8/TextBM25 --check
        $optional = @('--ucd',$Ucd)
    }
    foreach ($v in 8,11) {
        $o = "$stage/net$v"
        dotnet build ../DBreeze/DBreeze.BM25.Tests/DBreeze.BM25.Tests.csproj -c Release --artifacts-path $o `
            "-p:OutputPath=$o/out/" "-p:DBreezeTestFramework=net$v.0" -p:SignAssembly=false `
            -p:GenerateDocumentationFile=false -p:NuGetAudit=false --disable-build-servers -v:q
    }
    cargo build --locked --offline --release --example bm25_runner --lib --target-dir "$stage/target" `
        --message-format=json-render-diagnostics > "$stage/build-rust.jsonl"
    & $pythonExe -m maturin build --manifest-path PythonCnnector/Cargo.toml --release --locked --offline `
        --target-dir "$stage/py-target" -i $pythonExe --out "$stage/wheel"
    $wheel = (Get-ChildItem "$stage/wheel/*.whl").FullName
    & $pythonExe -m venv "$stage/venv"
    $venv = "$stage/venv/Scripts/python.exe"
    & $venv -m pip install --no-index --force-reinstall $wheel
    & $venv -B -u "$PSScriptRoot/verify.py" --root $stage --rust "$stage/target/release/examples/bm25_runner.exe" `
        --net8 "$stage/net8/out/DBreeze.BM25.Tests.dll" --net11 "$stage/net11/out/DBreeze.BM25.Tests.dll" @optional
    & $pythonExe -B "$PSScriptRoot/check_guides.py" $stage
    if (!$compare) { return }

    foreach ($version in 'before','after') {
        $out = "$stage/bench/$version"
        New-Item -ItemType Directory -Force $out | Out-Null
        if ($version -eq 'before') {
            $lib = "$PreviousRust/libdbreeze.rlib"
            $dll = $PreviousDll
            $inputWheel = $PreviousWheel
            $deps = @("-Ldependency=$PreviousRust/deps")
        } else {
            $lib = "$stage/target/release/libdbreeze.rlib"
            $dll = "$stage/net8/out/DBreeze.dll"
            $inputWheel = $wheel
            $deps = @(Get-Content "$stage/build-rust.jsonl" | ForEach-Object { ConvertFrom-Json $_ } |
                Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -ne 'dbreeze' } |
                ForEach-Object { $_.filenames } | Where-Object { $_ -match '\.(rlib|dll)$' } |
                ForEach-Object { "-Ldependency=$([IO.Path]::GetDirectoryName($_))" } | Sort-Object -Unique)
        }
        foreach ($name in 'probe','meter') {
            $cfg = if ($name -eq 'meter') { @('--cfg','allocation_probe') } else { @() }
            rustc --edition 2024 -O -D warnings --extern "dbreeze=$lib" @deps @cfg "$PSScriptRoot/probe.rs" -o "$out/$name.exe"
        }
        dotnet build "$PSScriptRoot/Probe.csproj" -c Release --artifacts-path "$out/net" `
            "-p:DBreezeDll=$dll" -p:NuGetAudit=false --disable-build-servers -v:q
        & $pythonExe -m venv "$out/venv"
        & "$out/venv/Scripts/python.exe" -m pip install --no-index --force-reinstall $inputWheel
        Get-FileHash $lib,$dll,$inputWheel | Select-Object -ExpandProperty Hash | Set-Content "$out/sha.txt"
    }
    & $pythonExe -B -u "$PSScriptRoot/measure.py" "$stage/bench"
} finally {
    Pop-Location
    foreach ($key in $prior.Keys) { [Environment]::SetEnvironmentVariable($key,$prior[$key],'Process') }
}
