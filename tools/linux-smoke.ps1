$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$root='.artifacts/linux-tools/root/usr'
if(!(Test-Path "$root/bin/qemu-aarch64-static")){
    wsl.exe -d Ubuntu-24.04 --exec bash tools/linux-deps.sh
    if($LASTEXITCODE){throw 'Linux dependencies failed'}
}
$run=".artifacts/linux-smoke/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $run | Out-Null
foreach($arch in 'x86_64','aarch64'){
    $target="$arch-unknown-linux-gnu"
    $lib=if($arch -eq 'x86_64'){"$root/lib/x86_64-linux-gnu"}else{"$root/aarch64-linux-gnu/lib"}
    $ld=if($arch -eq 'x86_64'){'ld-linux-x86-64.so.2'}else{'ld-linux-aarch64.so.1'}
    $path="$run/$arch"
    New-Item -ItemType Directory -Path $path | Out-Null
    Copy-Item "$lib/libgcc_s.so.1" "$path/libgcc_s.so"
    Copy-Item "$lib/libm.so.6" "$path/libm.so"
    Copy-Item "$lib/libc.so.6" "$path/libc.so"
    # Standalone tests use serde::Deserialize and flate2::Crc directly.
    # Select only artifacts Cargo reports for this build and target.
    $deps=@(cargo build --locked --offline --release --lib --target $target --message-format=json-render-diagnostics |
        ConvertFrom-Json | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -in 'serde','flate2' })
    if($LASTEXITCODE){throw "Build failed $arch"}
    $direct=@{}
    foreach($name in 'serde','flate2'){
        $files=@($deps | Where-Object { $_.target.name -eq $name } |
            ForEach-Object { $_.filenames } | Where-Object { $_.EndsWith('.rlib') -and $_.Contains($target) })
        if($files.Count -ne 1){throw "Missing or ambiguous $name library for $target"}
        $direct[$name]="$name=$($files[0])"
    }
    $rlib=".artifacts/target/$target/release/libdbreeze.rlib"
    foreach($source in 'examples/interop.rs','examples/remote_handler.rs','tools/commander.rs','tools/commander_cases.rs','tools/transactions.rs','tools/engine_status.rs','tools/table_masks.rs','tests/table_patterns.rs','tools/visibility.rs','tools/boundaries.rs','tools/scan_timing.rs','tests/merge.rs','tools/biser.rs','tools/json.rs','tools/multikey.rs','tools/multikey_cases.rs',
        'tests/biser.rs','tests/json.rs','tests/disk_trie.rs','tests/remote.rs','tests/remote_idle.rs','tests/commander.rs','tools/utility.rs','tools/utility_cases.rs','tools/resource_probe.rs','tools/resource_cases.rs','tests/resources.rs',
        'tools/bytes.rs','tools/scalar_arrays.rs','tools/float_fields.rs','tools/wide_fields.rs','tools/byte_relations.rs','tools/byte_actions.rs','tools/text_fields.rs','tools/clr_text.rs','tools/decimal_fields.rs','tools/convert_back.rs','tools/marker_cases.rs','tools/boxed_fields.rs','tools/enum_fields.rs','tools/null_keys.rs','tools/exception_fields.rs','tools/varint_fields.rs','tools/proto_fields.rs','tools/binary_fields.rs','tools/js_fields.rs','tools/frames.rs','tools/json_writes.rs','tools/json_reads.rs','tests/byte_formats.rs','tests/clr_strings.rs','tests/convert_back.rs','tests/boxed_fields.rs','tests/enum_fields.rs','tests/nullable_keys.rs','tests/float_rounding.rs','tools/objects.rs','tools/sorter_cases.rs','tools/block_links.rs','tools/identity_cases.rs','tools/object_members.rs','tests/object_indexes.rs','tests/object_cases.rs','tests/block_cases.rs','tools/storage.rs','tools/storage_cases.rs','tests/storage_layer.rs',
        'tools/trie.rs','tools/row_cases.rs','tools/iteration_cases.rs','tools/participant_cases.rs','tools/crud_cases.rs','tools/partial_cases.rs','tools/mutation_cases.rs','tests/row_mutations.rs','tests/direct_trie.rs','tests/typed_rows.rs','tests/partial_writes.rs','tests/participants.rs','tests/iterations.rs','tools/search.rs','tools/wabi_cases.rs','tools/query_blocks.rs','tools/text_writes.rs','tests/text_search.rs',
        'tools/journal.rs','tools/journal_cases.rs','tests/journal_concurrency.rs','tests/deep_copy.rs','tests/concurrency.rs',
        'tools/scheme_probe.rs','tools/scheme_cases.rs','tests/scheme.rs','tools/collections_probe.rs','tools/collection_cases.rs','tests/collections.rs','tests/migration.rs',
        'tools/nested_probe.rs','tools/nested_members.rs','tests/nested.rs','tests/recreation.rs',
        'tools/raw_nested_probe.rs','tests/raw_nested.rs',
        'tools/tree.rs','tools/tree_cases.rs','tests/data_tree.rs','tests/compression.rs',
        'tools/vector.rs','tools/vector_members.rs','tests/hnsw.rs','tools/wrappers.rs','tools/serialized_cases.rs','tests/serialization.rs','tests/errors.rs',
        'tools/backup.rs','tests/live_backup.rs','tests/accessors.rs','tests/deferred.rs','tests/lifecycle.rs',
        'tools/sync.rs','tools/sync_cases.rs','tools/brotli.rs','tools/gzip_cases.rs','tools/brotli_cases.rs','tests/synchronization.rs','tests/brotli_streams.rs'){
        $exe=[IO.Path]::GetFileNameWithoutExtension($source)
        if($source -in 'tests/commander.rs','tests/json.rs','tests/biser.rs','tests/convert_back.rs','tests/boxed_fields.rs','tests/enum_fields.rs'){$exe+='_test'}
        $extra=@()
        if($source.StartsWith('tests/')){$extra+= '--test'}
        if($source -eq 'tests/serialization.rs'){$extra+='--extern',$direct['serde']}
        if($source -in 'tests/compression.rs','tests/brotli_streams.rs'){$extra+='--extern',$direct['flate2']}
        rustc --edition 2024 -O @extra --target $target -L "dependency=.artifacts/target/$target/release/deps" --extern "dbreeze=$rlib" $source -o "$path/$exe" -Clinker=rust-lld "-Clinker-flavor=ld.lld" -L "native=$path" -L "native=$lib" "-Clink-arg=$lib/Scrt1.o" "-Clink-arg=$lib/crti.o" "-Clink-arg=$lib/libc_nonshared.a" "-Clink-arg=$lib/crtn.o" "-Clink-arg=$lib/$ld" "-Clink-arg=--dynamic-linker=/lib/$ld"
        if($LASTEXITCODE){throw "Link failed $arch $source"}
    }
    [string[]]$loader=if($arch -eq 'x86_64'){'/lib64/ld-linux-x86-64.so.2'}else{
        "$root/bin/qemu-aarch64-static",'-L',"$root/aarch64-linux-gnu"
    }
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/disk_trie" --test-threads=2
    if($LASTEXITCODE){throw "Disk trie tests failed $arch"}
    Write-Output "PASS $arch disk trie"
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/remote" --test-threads=2
    if($LASTEXITCODE){throw "Remote tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/commander_test" --test-threads=2
    if($LASTEXITCODE){throw "Commander tests failed $arch"}
    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll remote-client "$path/reverse" wsl.exe -d Ubuntu-24.04 --exec @loader "$path/remote_handler"
    if($LASTEXITCODE){throw "Remote protocol comparison failed $arch"}
    dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll verify "$path/reverse/rust/tenant/db"
    if($LASTEXITCODE){throw "Remote disk verification by .NET failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/interop" verify "$path/reverse/rust/tenant/db"
    if($LASTEXITCODE){throw "Remote disk verification by Rust failed $arch"}
    & ./tools/commander.ps1 -LinuxFolder $path -Loader $loader
    Write-Output "PASS $arch remote"
    & ./tools/utilities.ps1 -LinuxFolder $path -Loader $loader
    & ./tools/sync.ps1 -LinuxFolder $path -Loader $loader
    & ./tools/brotli.ps1 -LinuxFolder $path -Loader $loader
    foreach($test in 'synchronization','brotli_streams'){
        wsl.exe -d Ubuntu-24.04 --exec @loader "$path/$test" --test-threads=2
        if($LASTEXITCODE){throw "Utility tests failed $arch $test"}
    }
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/byte_formats" --test-threads=2
    if($LASTEXITCODE){throw "Byte tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/clr_strings" --test-threads=2
    if($LASTEXITCODE){throw "CLR text tests failed $arch"}
    foreach($test in 'convert_back_test','boxed_fields_test','enum_fields_test','nullable_keys','float_rounding'){
        wsl.exe -d Ubuntu-24.04 --exec @loader "$path/$test" --test-threads=2
        if($LASTEXITCODE){throw "Field tests failed $arch $test"}
    }
    & ./tools/bytes.ps1 -LinuxFolder $path -Loader $loader
    & ./tools/scalar-arrays.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/object_indexes" --test-threads=2
    if($LASTEXITCODE){throw "Object tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/object_cases" --test-threads=2
    if($LASTEXITCODE){throw "Object field tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/block_cases" --test-threads=2
    if($LASTEXITCODE){throw "Block policy tests failed $arch"}
    & ./tools/objects.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/storage_layer" --test-threads=2
    if($LASTEXITCODE){throw "Storage layer tests failed $arch"}
    & ./tools/storage.ps1 -LinuxFolder $path -Loader $loader -Widths 1,5,8
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/direct_trie" --test-threads=2
    if($LASTEXITCODE){throw "Direct trie tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/typed_rows" --test-threads=2
    if($LASTEXITCODE){throw "Typed row tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/partial_writes" --test-threads=2
    if($LASTEXITCODE){throw "Partial writes tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/row_mutations" --test-threads=2
    if($LASTEXITCODE){throw "Row mutation tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/iterations" --test-threads=2
    if($LASTEXITCODE){throw "Iterator tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/participants" --test-threads=2
    if($LASTEXITCODE){throw "Participant tests failed $arch"}
    & ./tools/trie.ps1 -LinuxFolder $path -Loader $loader -Widths 1,5,8
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/concurrency" --test-threads=2
    if($LASTEXITCODE){throw "Table reservation and concurrent publication tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/journal_concurrency" --test-threads=2
    if($LASTEXITCODE){throw "Journal tests failed $arch"}
    & ./tools/journal.ps1 -LinuxFolder $path -Loader $loader
    foreach($test in 'scheme','collections','migration','nested','recreation'){
        wsl.exe -d Ubuntu-24.04 --exec @loader "$path/$test" --test-threads=2
        if($LASTEXITCODE){throw "Table regression $test $arch"}
    }
    & ./tools/scheme.ps1 -LinuxFolder $path -Loader $loader
    & ./tools/collections.ps1 -LinuxFolder $path -Loader $loader
    & ./tools/nested.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/raw_nested" --test-threads=2
    if($LASTEXITCODE){throw "Raw nested tests failed $arch"}
    & ./tools/raw-nested.ps1 -LinuxFolder $path -Loader $loader -Widths 1,5,8
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/deep_copy" --test-threads=2
    if($LASTEXITCODE){throw "Deep copy tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/text_search" --test-threads=2
    if($LASTEXITCODE){throw "Text search tests failed $arch"}
    & ./tools/search.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/deferred" --test-threads=2
    if($LASTEXITCODE){throw "Deferred index tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/lifecycle" --test-threads=2
    if($LASTEXITCODE){throw "Engine lifecycle tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/remote_idle" --test-threads=1
    if($LASTEXITCODE){throw "Remote idle table tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/data_tree" --test-threads=2
    if($LASTEXITCODE){throw "DataAsTree tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/compression" --test-threads=2
    if($LASTEXITCODE){throw "Compression tests failed $arch"}
    & ./tools/tree.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/hnsw" --test-threads=2
    if($LASTEXITCODE){throw "HNSW tests failed $arch"}
    & ./tools/vector.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/serialization" --test-threads=2
    if($LASTEXITCODE){throw "Serializer tests failed $arch"}
    & ./tools/wrappers.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/accessors" --test-threads=2
    if($LASTEXITCODE){throw "Property and event tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/live_backup" --test-threads=2
    if($LASTEXITCODE){throw "Live IBP tests failed $arch"}
    & ./tools/backup.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/errors" --test-threads=2
    if($LASTEXITCODE){throw "Exception tests failed $arch"}
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/resources" --test-threads=2
    if($LASTEXITCODE){throw "Resource tests failed $arch"}
    & ./tools/resources.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/table_patterns" --test-threads=2
    if($LASTEXITCODE){throw "Table name tests failed $arch"}
    python tools/table_masks.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll "$path/table_masks" wsl.exe -d Ubuntu-24.04 --exec @loader
    if($LASTEXITCODE){throw "Table mask comparison failed $arch"}
    python tools/engine_status.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll "$path/engine_status" wsl.exe -d Ubuntu-24.04 --exec @loader
    if($LASTEXITCODE){throw "Engine status comparison failed $arch"}
    $net=dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll transactions "$path/net-transactions"
    if($LASTEXITCODE -or $net.Count -ne 111){throw "Transaction reference failed $arch"}
    $rust=wsl.exe -d Ubuntu-24.04 --exec @loader "$path/transactions" "$path/rust-transactions"
    if($LASTEXITCODE -or ($net -join "`n") -cne ($rust -join "`n")){
        $net | Set-Content "$path/net.txt"
        $rust | Set-Content "$path/rust.txt"
        throw "Transaction comparison failed $arch in $path"
    }
    Write-Output "PASS $arch transaction comparison"
    & ./tools/visibility.ps1 -LinuxFolder $path -Loader $loader
    wsl.exe -d Ubuntu-24.04 --exec @loader "$path/merge" --test-threads=2
    if($LASTEXITCODE){throw "Merge tests failed $arch"}
    foreach($test in 'biser_test','json_test'){
        wsl.exe -d Ubuntu-24.04 --exec @loader "$path/$test" --test-threads=2
        if($LASTEXITCODE){throw "Biser regression failed $arch $test"}
        Write-Output "PASS $arch $test"
    }
    python tools/multikey_cases.py .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll "$path/multikey_cases" wsl.exe -d Ubuntu-24.04 --exec @loader
    if($LASTEXITCODE){throw "Multi-key comparison failed $arch"}
    foreach($mode in 'biser','json','multikey'){
        $exchange="$path/exchange-$mode"
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $mode write "$exchange/net"
        if($LASTEXITCODE){throw "Reference encoding failed for $mode on $arch"}
        wsl.exe -d Ubuntu-24.04 --exec @loader "$path/$mode" $exchange
        if($LASTEXITCODE){throw "Linux failed $arch $mode"}
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $mode read "$exchange/rust"
        if($LASTEXITCODE){throw "Reference decoding failed for $mode on $arch"}
        Write-Output "PASS $arch $mode exchange"
    }
    foreach($op in 'create','extend','verify','indexes','check-indexes','crypto-create','crypto-check','quant','check-quant',
            'nullable-create','nullable-check','deep-create','deep-edit','deep-verify','trie-seed','trie-edit','trie-verify'){
        wsl.exe -d Ubuntu-24.04 --exec @loader "$path/interop" $op "$path/db"
        if($LASTEXITCODE){throw "Linux failed $arch $op"}
    }
    foreach($op in 'verify','check-indexes','crypto-check','check-quant','nullable-check','deep-verify','trie-verify'){
        dotnet .artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll $op "$path/db"
        if($LASTEXITCODE){throw "Oracle failed $arch"}
    }
}



