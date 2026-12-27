$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dir = ".artifacts/brotli/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $dir | Out-Null
& ./tools/build-oracle.ps1
$dll = '.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
cargo build --offline --locked --release --lib --target-dir .artifacts/target
if ($LASTEXITCODE) {throw 'Brotli library build failed'}
rustc --edition 2024 -O --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps tools/brotli-large.rs -o "$dir/exchange.exe"
if ($LASTEXITCODE) {throw 'Brotli large stream client build failed'}
dotnet $dll brotli large-write $dir
if ($LASTEXITCODE) {throw 'Reference stream encoding failed'}
& "$dir/exchange.exe" $dir
if ($LASTEXITCODE) {throw 'Rust large stream exchange failed'}
dotnet $dll brotli large-read $dir
if ($LASTEXITCODE) {throw 'Reference stream decoding failed'}
$expected = '168be32e99b14461112b6a935fc1729c7f5eca66e2308d0a1b75823570620450'
foreach ($file in 'oracle.br','rust.br') {
    if ((Get-FileHash -LiteralPath "$dir/$file" -Algorithm SHA256).Hash -ne $expected) {
        throw "Unexpected large stream SHA-256 for $dir/$file"
    }
}
Write-Output "PASS Brotli stream beyond 4 GiB, both SHA-256 digests $expected"
rustc --edition 2024 -O --extern dbreeze=.artifacts/target/release/libdbreeze.rlib -L dependency=.artifacts/target/release/deps tools/brotli_cases.rs -o "$dir/brotli_cases.exe"
if ($LASTEXITCODE) {throw 'Brotli quality client build failed'}
python -B tools/brotli_quality.py $dll "$dir/brotli_cases.exe"
if ($LASTEXITCODE) {throw 'Brotli quality comparison failed'}
