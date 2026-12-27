# Run the 13 paired Windows x64 workloads from the DBreezeRust checkout.
[CmdletBinding()]
param(
    [string] $SQLiteArchive,
    [string] $ReleaseDirectory,
    [string] $Python = 'python',
    [switch] $PrepareOnly
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Windows x64 is required'
}

$archivePath = if ($SQLiteArchive) { (Resolve-Path -LiteralPath $SQLiteArchive).Path }
$releasePath = if ($ReleaseDirectory) { (Resolve-Path -LiteralPath $ReleaseDirectory).Path }
$pythonExe = (Get-Command $Python -CommandType Application).Source
$saved = @{}
foreach ($key in 'CARGO_TARGET_DIR', 'TEMP', 'TMP') {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
}

Push-Location "$PSScriptRoot/../.."
try {
    $work = [IO.Path]::GetFullPath(".artifacts/sqlite-pair-$([guid]::NewGuid().ToString('N'))")
    New-Item -ItemType Directory -Path $work | Out-Null
    Write-Output "Benchmark directory: $work"
    $env:TEMP = $env:TMP = $work
    if (!$archivePath) {
        $archivePath = "$work/sqlite.zip"
        Invoke-WebRequest -Uri 'https://sqlite.org/2026/sqlite-dll-win-x64-3550000.zip' -OutFile $archivePath
    }
    & $pythonExe -B "$PSScriptRoot/measure.py" $work --prepare $archivePath

    $compiler = @(rustc -vV)
    if ($releasePath) {
        $description = Get-Content -LiteralPath "$releasePath/toolchain.txt"
        if ($description[0] -ne $compiler[0] -or $description -notcontains 'target x86_64-pc-windows-msvc') {
            throw 'The packaged Windows library requires the compiler and target listed in toolchain.txt'
        }
        $version = '0.117.0'
        $library = "$releasePath/libdbreeze.rlib"
        $dependencies = @("-Ldependency=$releasePath/deps")
        $buildKind = 'packaged Windows library'
    } else {
        $version = (cargo metadata --offline --locked --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
        $env:CARGO_TARGET_DIR = "$work/target"
        . ./tools/rust-deps.ps1
        $dependencies = Get-DBreezeRustDependencies -BuildOptions @('--release')
        $library = "$env:CARGO_TARGET_DIR/release/libdbreeze.rlib"
        $buildKind = 'checkout release build'
    }
    $rustArgs = @('--edition=2024', '-O', '--crate-name', 'dbreeze_sqlite_bench', '--extern', "dbreeze=$library")
    rustc @rustArgs @dependencies "$PSScriptRoot/bench.rs" -o "$work/bench.exe" -D warnings
    @{
        dbreeze_version = $version
        dbreeze_build = $buildKind
        rustc = $compiler
        dbreeze_rlib_sha256 = (Get-FileHash -LiteralPath $library).Hash.ToLowerInvariant()
        benchmark_checkout_commit = (git rev-parse HEAD)
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$work/build.json" -Encoding utf8
    & "$work/bench.exe" --identity
    if (!$PrepareOnly) {
        & $pythonExe -B -u "$PSScriptRoot/measure.py" $work --run "$work/run"
    }
} finally {
    Pop-Location
    foreach ($key in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($key, $saved[$key], 'Process')
    }
}
