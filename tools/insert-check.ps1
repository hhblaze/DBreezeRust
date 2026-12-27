[CmdletBinding()]
param([switch]$ContractsOnly, [switch]$DraftOnly, [switch]$HistoryOnly)
$ErrorActionPreference='Stop'
$saved = @{}
foreach ($name in @('DOTNET_ADD_GLOBAL_TOOLS_TO_PATH', 'DOTNET_CLI_HOME', 'DOTNET_CLI_TELEMETRY_OPTOUT',
        'DOTNET_GENERATE_ASPNET_CERTIFICATE', 'MSBUILDUSESERVER', 'DOTNET_CLI_USE_MSBUILD_SERVER',
        'TEMP', 'TMP', 'DOTNET_TieredCompilation', 'CARGO_TARGET_DIR','DBREEZE_CRASH_AT')) {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
Push-Location "$PSScriptRoot/.."
try {
    $env:CARGO_TARGET_DIR = "$PWD/.artifacts/target"
    & ./tools/dotnet-env.ps1
    . ./tools/rust-deps.ps1
    if(-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64'){
        throw 'Windows AMD64 required'
    }
    if((cargo metadata --offline --locked --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version -ne '0.117.0'){
        throw 'Update the version and reference records before the next comparison'
    }
    $run="$PWD/.artifacts/insert-check/$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $run | Out-Null
    Write-Output "Work directory $run"
    $env:MSBUILDUSESERVER='0'
    $env:DOTNET_CLI_USE_MSBUILD_SERVER='0'
    $env:TEMP=$run
    $env:TMP=$run
    $env:DOTNET_TieredCompilation='0'
    dotnet build tools/insert-check/InsertCheck.csproj -c Release --artifacts-path "$run/net" -p:DBreezeBaseline=1.149 -p:NuGetAudit=false
    if($LASTEXITCODE){throw 'InsertCheck build failed'}
    $reference = "$run/net/bin/InsertCheck/release/InsertCheck.dll"
    if ($DraftOnly -or $HistoryOnly) {
        $env:DBREEZE_CRASH_AT=$null
        $deps = Get-DBreezeRustDependencies -BuildOptions @('--features','crash-tests')
        $probe="$run/draft.exe"
        rustc -O --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/insert-check/draft.rs -o $probe
        if($LASTEXITCODE){throw 'Draft probe build failed'}
        if ($HistoryOnly) {
            foreach ($point in 'history.saved','marker','data','finalized','commit') {
                $db="$run/$point"
                dotnet $reference draft-history-seed $db
                if ($LASTEXITCODE) {throw "History seed failed at $point"}
                if ($point -ne 'commit') {$env:DBREEZE_CRASH_AT=$point}
                & $probe history-write $db
                $actual=$LASTEXITCODE
                $env:DBREEZE_CRASH_AT=$null
                if ($actual -ne $(if ($point -eq 'commit') {0} else {86})) {throw "History exit $actual at $point"}
                if (Get-ChildItem -LiteralPath $db -File -Force -Filter '.dbreeze-*.tmp') {throw "Leaked history at $point"}
                $mode=if ($point -in 'finalized','commit') {'draft-history-after'} else {'draft-history-before'}
                dotnet $reference $mode $db
                if ($LASTEXITCODE) {throw "History recovery failed at $point"}
                & $probe history-read $db
                if ($LASTEXITCODE) {throw "History read failed at $point"}
                Write-Output "PASS $point $mode"
            }
            return
        }
        foreach($point in @('draft.stream','draft.stream@2','draft.spill','draft.nodes','draft.page','draft.copy@2','patch','root','data','finalized','commit','mixed')) {
            $db="$run/$point"
            dotnet $reference draft-seed $db
            if($LASTEXITCODE){throw "Seed failed at $point"}
            $crash=$point -notin 'commit','mixed'
            $committed=!$crash -or $point -eq 'finalized'
            if($crash){$env:DBREEZE_CRASH_AT=$point}
            $mode = if ($point -in 'draft.spill','draft.copy@2','mixed') { 'mixed' } else { 'write' }
            & $probe $mode $db
            $actual=$LASTEXITCODE
            $env:DBREEZE_CRASH_AT=$null
            if($actual -ne $(if($crash){86}else{0})){throw "Exit $actual at $point"}
            if(Get-ChildItem -LiteralPath $db -File -Force -Filter '.dbreeze-*.tmp'){throw "Leaked spill at $point"}
            if($committed){dotnet $reference draft-edit $db}else{dotnet $reference draft-before $db}
            if($LASTEXITCODE){throw "1.149 read failed at $point"}
            if($committed){& $probe after $db}else{& $probe before $db}
            if($LASTEXITCODE){throw "Rust read failed at $point"}
            Write-Output "PASS $point"
        }
        return
    }
    dotnet $reference contracts "$run/contracts"
    if($LASTEXITCODE){throw 'Reference contracts failed'}
    $trace = (Get-Content -LiteralPath "$run/contracts/random-148.tsv" -Raw).Replace("`r`n", "`n")
    if($trace -cne (Get-Content -LiteralPath tests/fixtures/random-147.tsv -Raw).Replace("`r`n", "`n")){
        throw 'Unexpected operation trace from .NET 1.149'
    }
    cargo test --locked --offline --all-features --test insert_safety
    if($LASTEXITCODE){throw 'Insert regression tests failed'}
    cargo test --locked --offline --all-features --lib engine::locks::tests
    if($LASTEXITCODE){throw 'Queue tests failed'}
    if($ContractsOnly){return}
    $deps = Get-DBreezeRustDependencies -BuildOptions @('--release')
    rustc -O --edition 2024 --extern dbreeze=.artifacts/target/release/libdbreeze.rlib @deps tools/insert-check/insert_check.rs -o "$run/insert_check.exe"
    if($LASTEXITCODE){throw 'Rust probe build failed'}
    python -B -u tools/insert-check/check.py $run
    if($LASTEXITCODE){throw 'Insert cross-check failed'}
} finally {
    Pop-Location
    foreach ($name in $saved.Keys) {
        # PowerShell can coerce a missing value to an empty string. Cargo
        # rejects an empty CARGO_TARGET_DIR on the very next invocation.
        if ($null -eq $saved[$name]) {
            [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process')
        } else {
            [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process')
        }
    }
}
