param([string]$LinuxFolder,[string[]]$Loader,[switch]$FileContractOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/brotli/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1
    $dll='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
    dotnet $dll compression-contract $folder
    if($LASTEXITCODE){throw 'Compression contract failed'}
    & ./tools/build-hooks.ps1
    $priorHash=$env:DBREEZE_REFERENCE_SHA256
    try {
        $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
        dotnet .artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll compression-contract $folder
        if($LASTEXITCODE){throw 'Brotli publication hooks failed'}
    } finally {
        $env:DBREEZE_REFERENCE_SHA256=$priorHash
    }
    if($FileContractOnly){return}
    cargo build --offline --locked --release --lib
    if($LASTEXITCODE){throw 'Brotli library build failed'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps tools/brotli.rs -o "$folder/brotli.exe"
    if($LASTEXITCODE){throw 'Brotli test build failed'}
}
$dll='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Invoke-BrotliRust([string]$Action,[string]$Path) {
    if($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/brotli" $Action $Path
    }else{
        & "$folder/brotli.exe" $Action $Path
    }
    if($LASTEXITCODE){throw "Brotli $Action failed in $Path"}
}
$net="$folder/brotli-net"
$rust="$folder/brotli-rust"
dotnet $dll brotli write $net
if($LASTEXITCODE){throw 'Brotli reference encoding failed'}
Invoke-BrotliRust read $net
Invoke-BrotliRust write $rust
dotnet $dll brotli read $rust
if($LASTEXITCODE){throw 'Brotli reference decoding failed'}
$exact=0
foreach($file in Get-ChildItem -LiteralPath $net -Filter '*.br'){
    if((Get-FileHash $file.FullName).Hash -eq (Get-FileHash "$rust/$($file.Name)").Hash){$exact++}
}
if($exact -ne 27){throw "Brotli encoded bytes changed ($exact/27)"}
Write-Output "PASS Brotli 27 exchanges each way, $exact byte-identical streams, 7 GZip exchanges each way"
foreach($test in 'gzip_cases','brotli_cases'){
    if($LinuxFolder){
        $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
        $tool="$folder/$test"
    }else{
        $prefix=@()
        $tool="$folder/$test.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps "tools/$test.rs" -o $tool
        if($LASTEXITCODE){throw "$test build failed"}
    }
    python -B -u "tools/$test.py" $dll $tool @prefix
    if($LASTEXITCODE){throw "$test failed in $folder"}
    if(!$LinuxFolder -and $test -eq 'gzip_cases'){
        python -B -u tools/gzip_cases.py $dll $tool --resets
        if($LASTEXITCODE){throw "GZip reset comparison failed in $folder"}
    }
}
if(!$LinuxFolder){
    $observed=dotnet $dll brotli observe "$folder/observations"
    if($LASTEXITCODE -or $observed.Count -ne 5 -or $observed[2] -ne 'truncated 65557/65558 InvalidDataException' -or
       $observed[3] -ne 'open True False False True' -or $observed[4] -ne 'read-only UnauthorizedAccessException'){
        throw "Pinned Brotli observations changed $observed"
    }
    Write-Output 'PASS 1.149 Brotli rejects incomplete data and requires write access to the source file'
}
