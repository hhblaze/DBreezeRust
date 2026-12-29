# Run from a pair of sibling checkouts on Windows x64, with no other benchmarks running.
[CmdletBinding()]
param([string]$Python = 'python', [string]$SQLiteArchive, [string]$SQLiteDll,
      [string]$RustArchive, [switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($SQLiteArchive -and $SQLiteDll) { throw 'Supply either the SQLite ZIP or the official DLL.' }
$pythonExe = (Get-Command $Python -CommandType Application).Source
if ($SQLiteArchive) { $SQLiteArchive = (Resolve-Path -LiteralPath $SQLiteArchive).Path }
if ($SQLiteDll) { $SQLiteDll = (Resolve-Path -LiteralPath $SQLiteDll).Path }
if ($RustArchive) { $RustArchive = (Resolve-Path -LiteralPath $RustArchive).Path }
$prior = @{}
foreach ($key in 'TEMP','TMP','DOTNET_TieredCompilation','DOTNET_CLI_HOME','DOTNET_ADD_GLOBAL_TOOLS_TO_PATH',
    'DOTNET_CLI_TELEMETRY_OPTOUT','DOTNET_GENERATE_ASPNET_CERTIFICATE') {
    $prior[$key] = [Environment]::GetEnvironmentVariable($key,'Process')
}
Push-Location "$PSScriptRoot/../.."
try {
    & ./tools/dotnet-env.ps1
    . ./tools/release-package.ps1
    $work = Join-Path $PWD ".artifacts/three-way/$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $work | Out-Null
    Write-Output "Benchmark directory $work"
    $env:TEMP = $env:TMP = $work
    $env:DOTNET_TieredCompilation = '0'
    $dll = Get-DBreezeReleaseDll -BuildRoot $work
    $netVersion = [Reflection.AssemblyName]::GetAssemblyName($dll).Version.ToString()
    $version = (cargo metadata --offline --locked --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
    if (!$RustArchive) {
        $RustArchive = "$PWD/.artifacts/dist/$version/dbreeze-$version-x86_64-pc-windows-msvc.zip"
    }
    if ((Split-Path $RustArchive -Leaf) -cne "dbreeze-$version-x86_64-pc-windows-msvc.zip") {
        throw 'Rust release archive name differs from the checked-out release.'
    }
    $digest = (Get-FileHash -LiteralPath $RustArchive).Hash.ToLowerInvariant()
    if ((Get-Content -LiteralPath "$RustArchive.sha256" -Raw).Trim() -cne "$digest  $(Split-Path $RustArchive -Leaf)") {
        throw 'Rust release checksum mismatch.'
    }
    $lib = "$work/rust"
    [IO.Compression.ZipFile]::ExtractToDirectory($RustArchive, $lib)
    $toolchain = Get-Content "$lib/toolchain.txt"
    if ($toolchain[0] -cne (rustc -V) -or $toolchain -cnotcontains 'target x86_64-pc-windows-msvc') {
        throw 'Unexpected Rust compiler or archive target.'
    }
    if (!$SQLiteArchive -and !$SQLiteDll) {
        $SQLiteArchive = "$work/sqlite.zip"
        Invoke-WebRequest -Uri 'https://sqlite.org/2026/sqlite-dll-win-x64-3550000.zip' -OutFile $SQLiteArchive
    }
    $sqlite = if ($SQLiteArchive) { $SQLiteArchive } else { $SQLiteDll }
    & $pythonExe -u -B "$PSScriptRoot/release.py" prepare $work $sqlite $version $netVersion $dll
    rustc --edition 2024 -O -D warnings --crate-name dbreeze_sqlite_bench `
        --extern "dbreeze=$lib/libdbreeze.rlib" -L "dependency=$lib/deps" "$PSScriptRoot/bench.rs" -o "$work/bench.exe"
    dotnet build "$work/driver/DotNet.csproj" -c Release --artifacts-path "$work/driver-build" `
        "-p:DBreezeDll=$dll" "-p:InputDir=$work/driver" -p:NuGetAudit=false --disable-build-servers -v:q `
        --source "$env:USERPROFILE/.nuget/packages"
    if (!$PrepareOnly) { & $pythonExe -u -B "$PSScriptRoot/release.py" run $work }
} finally {
    Pop-Location
    foreach ($key in $prior.Keys) { [Environment]::SetEnvironmentVariable($key,$prior[$key],'Process') }
}
