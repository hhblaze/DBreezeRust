param([switch]$SourceSnapshot)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$version=(cargo metadata --offline --format-version 1 --no-deps | ConvertFrom-Json).packages[0].version
$dist="$PWD/.artifacts/dist/$version"
New-Item -ItemType Directory -Force $dist | Out-Null
if (Get-ChildItem -LiteralPath $dist -Filter '*.sig') {throw 'Move the signed build to its own release directory first'}
& ./tools/build-oracle.ps1
& ./tools/linux-smoke.ps1
$targets='x86_64-pc-windows-msvc','x86_64-unknown-linux-gnu','aarch64-unknown-linux-gnu'
foreach ($target in $targets){
    $p="$PWD/.artifacts/pack/$([guid]::NewGuid())"
    New-Item -ItemType Directory "$p/deps" -Force | Out-Null
    $libs=cargo build --locked --offline --release --lib --target $target --message-format=json | ConvertFrom-Json | Where-Object { $_.reason -eq 'compiler-artifact' }
    if($LASTEXITCODE){throw "Compilation failed $target"}
    foreach ($lib in $libs){
        foreach($file in $lib.filenames){
            if ($lib.target.name -eq 'serde_derive' -and $file.EndsWith('.dll')) {
                Copy-Item -LiteralPath $file -Destination "$p/deps"
            }
            if($file.EndsWith('.rlib') -and [IO.Path]::GetFullPath($file).StartsWith("$PWD\.artifacts\target\$target\release\",[StringComparison]::OrdinalIgnoreCase)){
                if($lib.target.name -eq 'dbreeze'){Copy-Item $file "$p/libdbreeze.rlib"}else{Copy-Item $file "$p/deps"}
            }
        }
    }
    if(!(Test-Path "$p/libdbreeze.rlib")){throw 'Missing crate'}
    rustc -Vv | Set-Content "$p/toolchain.txt"
    "target $target" | Add-Content "$p/toolchain.txt"
    Copy-Item Cargo.lock,README.md,LICENSE,LICENSE-DBreeze,examples/interop.rs,_docs/DBreezeRust_skill.md $p
    if($target -eq 'x86_64-pc-windows-msvc'){
        rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" "$p/interop.rs" -o "$p/../probe.exe"
        if($LASTEXITCODE){throw 'Windows package link failed'}
        $db="$PWD/.artifacts/pack/$([guid]::NewGuid())"
        rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" tools/transactions.rs -o "$db-tx.exe"
        if($LASTEXITCODE){throw 'Windows transaction probe link failed'}
        $net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll transactions "$db-net"
        if($LASTEXITCODE -or $net.Count -ne 111){throw 'Windows transaction reference failed'}
        $rust=& "$db-tx.exe" "$db-rust"
        if($LASTEXITCODE -or ($net -join "`n") -cne ($rust -join "`n")){throw 'Windows transaction comparison failed'}
        Write-Output 'PASS Windows transaction comparison'
        foreach($name in 'engine_status','table_masks','resource_cases','utility_cases','multikey_cases','sync_cases','storage_cases','row_cases','iteration_cases','participant_cases','crud_cases','commander_cases','partial_cases','mutation_cases','collection_cases','sorter_cases','journal_cases','block_links','identity_cases','object_members','tree_cases','nested_members','vector_members','wabi_cases','query_blocks','text_writes','gzip_cases','brotli_cases'){
            $probe="$db-$name.exe"
            rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" "tools/$name.rs" -o $probe
            if($LASTEXITCODE){throw "Windows $name probe link failed"}
            python "tools/$name.py" .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $probe
            if($LASTEXITCODE){throw "Windows $name comparison failed"}
        }
        & ./tools/visibility.ps1 -WindowsLibrary $p
        & ./tools/scalar-arrays.ps1 -WindowsLibrary $p
        & ./tools/wrappers.ps1 -WindowsLibrary $p
        Write-Output 'PASS Windows package MJSON, XML and text wrappers A-D'
        rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" tools/objects.rs -o "$db-objects.exe"
        if($LASTEXITCODE){throw 'Windows object probe link failed'}
        foreach($route in 'NRN','RNR'){
            $phases='seed','edit','read'
            foreach($i in 0..2){
                $op=$phases[$i]
                $expected=Get-Content "tests/objects-$op.txt"
                $result=if($route[$i] -eq 'N'){
                    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll objects "cases-$op" "$db-objects-$route"
                }else{
                    & "$db-objects.exe" "cases-$op" "$db-objects-$route"
                }
                if($LASTEXITCODE -or ($result -join "`n") -cne ($expected -join "`n")){throw "Windows object verification failed $route $op"}
            }
            Write-Output "PASS Windows object records $route"
        }
        rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" tools/nested_probe.rs -o "$db-nested.exe"
        if($LASTEXITCODE){throw 'Windows nested probe link failed'}
        foreach($route in 'NRN','RNR'){
            $operations='bulk-create','bulk-edit','bulk-verify'
            foreach($i in 0..2){
                $op=$operations[$i]
                if($route[$i] -eq 'N'){
                    $result=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll nested $op "$db-$route"
                }else{
                    $result=& "$db-nested.exe" $op "$db-$route"
                }
                $expected=if($i -eq 0){'bulk 4096 0 4095 39850'}else{'bulk 3510 1 8183 81693'}
                if($LASTEXITCODE -or ($result -join "`n") -cne $expected){throw "Windows nested verification failed $route $op"}
            }
            Write-Output "PASS Windows nested table $route"
        }
        rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" tools/vector.rs -o "$db-vector.exe"
        if($LASTEXITCODE){throw 'Windows vector probe link failed'}
        foreach($route in 'NRN','RNR'){
            $operations='seed','edit','after'
            $path="$db-vector-$route"
            foreach($i in 0..2){
                $op=$operations[$i]
                $observed=if($route[$i] -eq 'N'){
                    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll vector "ext-$op" $path false
                }else{
                    & "$db-vector.exe" "ext-$op" $path false
                }
                if($LASTEXITCODE){throw "Windows vector probe failed $route $op"}
            }
            if($observed.Count -ne 58){throw "Missing external vectors for $route"}
            if($route -eq 'NRN'){$control=$observed}
            elseif(($observed -join "`n") -cne ($control -join "`n")){throw 'Windows vector ID, coordinates or distances differ'}
            Write-Output "PASS Windows external vectors $route"
        }
        foreach($mode in 'biser','json','multikey'){
            $exchange="$db-$mode"
            rustc --edition 2024 -O --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps" "tools/$mode.rs" -o "$exchange.exe"
            if($LASTEXITCODE){throw "Windows $mode probe link failed"}
            dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $mode write "$exchange/net"
            if($LASTEXITCODE){throw "Windows $mode reference encoding failed"}
            & "$exchange.exe" $exchange
            if($LASTEXITCODE){throw "Windows $mode comparison failed"}
            dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $mode read "$exchange/rust"
            if($LASTEXITCODE){throw "Windows $mode reference decoding failed"}
            Write-Output "PASS Windows $mode exchange"
        }
        foreach($op in 'create','extend','verify','indexes','check-indexes','crypto-create','crypto-check','quant','check-quant',
            'nullable-create','nullable-check','deep-create','deep-edit','deep-verify','trie-seed','trie-edit','trie-verify'){
            & "$p/../probe.exe" $op $db
            if($LASTEXITCODE){throw "Windows package test failed $op"}
        }
        rustdoc --edition 2024 --test "$p/DBreezeRust_skill.md" --extern "dbreeze=$p/libdbreeze.rlib" -L "dependency=$p/deps"
        if($LASTEXITCODE){throw 'Skill examples failed'}
    }
    Compress-Archive -Path "$p/*" -DestinationPath "$dist/dbreeze-$version-$target.zip" -Force
}
cargo package --locked --offline --allow-dirty
if($LASTEXITCODE){throw 'Packaging failed'}
Copy-Item ".artifacts/target/package/dbreeze-$version.crate" $dist -Force
Get-ChildItem -LiteralPath $dist -File | Where-Object Extension -in '.zip','.crate' | ForEach-Object {
    "$((Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant())  $($_.Name)" | Set-Content "$($_.FullName).sha256" -Encoding ascii
}
$options=@()
if($SourceSnapshot){$options+='--source-snapshot'}
python tools/check-package.py @options
if($LASTEXITCODE){throw 'Package contents or SHA-256 mismatch'}
Get-ChildItem -LiteralPath $dist | Select-Object Name,Length
