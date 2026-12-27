param([switch]$UseExistingHooks,[ValidateRange(1,256)][int]$OwnershipRepetitions=0)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
& ./tools/verify-reference.ps1
if(!$UseExistingHooks){ & ./tools/build-hooks.ps1 }
$root="$PWD/.artifacts/release-149/$([guid]::NewGuid())"
$previousRoot=$env:DBREEZE_TEST_ROOT
$previousHash=$env:DBREEZE_REFERENCE_SHA256
try {
    foreach ($kind in 'release','hooks') {
        $base="$root/$kind"
        New-Item -ItemType Directory -Path $base | Out-Null
        $env:DBREEZE_TEST_ROOT="$base/db"
        $dll="$PWD/.artifacts/dbreeze-net8-reference-1.149.2026.1227-1e5af7b3/DBreeze.dll"
        $count=27
        if($kind -eq 'hooks'){
            $dll="$PWD/.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll"
            $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash $dll).Hash
            $id=dotnet .artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll reference
            if($LASTEXITCODE -or $id -cne "1.149.2026.1227 $env:DBREEZE_REFERENCE_SHA256 hooks"){throw "Wrong build $id"}
            $count=28
        }
        dotnet build ../DBreeze/DBreeze.Net8.Tests/DBreeze.Net8.Tests.csproj -c Release --artifacts-path "$base/build" "-p:DBreezeAssemblyReference=$dll" -p:DBreezeTestFramework=net8.0 -p:NuGetAudit=false
        if($LASTEXITCODE){throw "Cannot build .NET regression runner for $kind"}
        $bin="$base/build/bin/DBreeze.Net8.Tests/release"
        if((Get-FileHash "$bin/DBreeze.dll").Hash -cne (Get-FileHash $dll).Hash){throw 'Wrong regression assembly'}
        Push-Location $base
        try {
            if($OwnershipRepetitions){
                $n=if($kind -eq 'release'){$OwnershipRepetitions}else{1}
                $lines=dotnet "$bin/DBreeze.Net8.Tests.dll" --release-147 $n
                $rc=$LASTEXITCODE
                $lines | Set-Content -LiteralPath 'ownership.log'
                $identity="V2-003 1.149.2026.1227 $((Get-FileHash $dll).Hash) hooks=$($kind -eq 'hooks') CPUs="
                if($rc -or @($lines -clike "$identity*").Count -ne 1 -or
                   $lines -cnotcontains "PASS V2-003 MEMORY graphs=$(10*$n)" -or
                   $lines -cnotcontains "PASS V2-003 DISK graphs=$(10*$n)"){
                    throw "Review ownership.log in $base"
                }
                if($kind -eq 'hooks' -and $lines -ccontains "${identity}1"){
                    throw 'The HNSW barrier test requires at least two logical processors'
                }
                Write-Output "PASS $kind V2-003 $(20*$n) graphs in MEMORY and DISK"
            }
            $lines=dotnet "$bin/DBreeze.Net8.Tests.dll" --release-146
            $lines | Set-Content -LiteralPath 'regression.log'
            if($LASTEXITCODE -or @($lines -cmatch '^PASS V2-').Count -ne $count){throw "Review $base"}
            Write-Output "PASS $kind $count tests with 1.149 $base"
        } finally { Pop-Location }
    }
} finally {
    $env:DBREEZE_TEST_ROOT=$previousRoot
    $env:DBREEZE_REFERENCE_SHA256=$previousHash
}
