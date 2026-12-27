param([ValidateSet('biser','json','multikey','dates','cursor','json-fields')][string[]]$Modes=@('biser','json','multikey','dates','cursor','json-fields'))
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$root="$PWD/.artifacts/biser/$([guid]::NewGuid())"
& ./tools/build-oracle.ps1 -Reference 1.149
$oracle=".artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
cargo build --locked --offline --lib
if($LASTEXITCODE){throw 'Biser library build failed'}
foreach($mode in $Modes){
    $dir="$root/$mode"
    if($mode -in 'dates','cursor','json-fields'){
        New-Item -ItemType Directory -Path $dir | Out-Null
        if($mode -eq 'json-fields'){
            foreach($escape in 'false','true'){
                dotnet $oracle biser-json-contract $escape
                if($LASTEXITCODE){throw 'Biser 1.149 JSON contract failed'}
            }
            $probes = 'json_writes','json_reads'
        }else{
            dotnet $oracle biser-boundaries
            if($LASTEXITCODE){throw 'Biser 1.149 date, integer or cursor contract failed'}
            $probes = if($mode -eq 'dates'){'js_fields'}else{'varint_fields','proto_fields','binary_fields','frames'}
        }
        foreach($probe in $probes){
            rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps "tools/$probe.rs" -o "$dir/$probe.exe"
            if($LASTEXITCODE){throw "$probe build failed"}
            python -B "tools/$probe.py" $oracle "$dir/$probe.exe"
            if($LASTEXITCODE){throw "$probe comparison failed"}
        }
        continue
    }
    if($mode -eq 'multikey'){
        dotnet $oracle multikey-contract
        if($LASTEXITCODE){throw 'Multi-key 1.149 contract failed'}
    }
    dotnet $oracle $mode write "$dir/net"
    if($LASTEXITCODE){throw "$mode reference encoding failed"}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps "tools/$mode.rs" -o "$dir/exchange.exe"
    if($LASTEXITCODE){throw "$mode exchange build failed"}
    & "$dir/exchange.exe" $dir
    if($LASTEXITCODE){throw "$mode exchange failed in $dir"}
    dotnet $oracle $mode read "$dir/rust"
    if($LASTEXITCODE){throw "$mode reference decoding failed"}
    if($mode -eq 'multikey'){
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/multikey_cases.rs -o "$dir/multikey_cases.exe"
        if($LASTEXITCODE){throw 'Multi-key test build failed'}
        python -B tools/multikey_cases.py $oracle "$dir/multikey_cases.exe"
        if($LASTEXITCODE){throw 'Multi-key comparison failed'}
    }
}
