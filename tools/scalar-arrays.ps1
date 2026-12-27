param([string]$LinuxFolder,[string[]]$Loader,[string]$WindowsLibrary)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if($LinuxFolder){
    $folder=$LinuxFolder
    $exe="$folder/scalar_arrays"
    $floats="$folder/float_fields"
    $wide="$folder/wide_fields"
    $relations="$folder/byte_relations"
    $actions="$folder/byte_actions"
    $units="$folder/text_fields"
    $clr="$folder/clr_text"
    $decimal="$folder/decimal_fields"
    $back="$folder/convert_back"
    $markers="$folder/marker_cases"
    $boxed="$folder/boxed_fields"
    $enums="$folder/enum_fields"
    $nullKeys="$folder/null_keys"
    $exceptions="$folder/exception_fields"
    $varints="$folder/varint_fields"
    $proto="$folder/proto_fields"
    $binary="$folder/binary_fields"
    $js="$folder/js_fields"
    $frames="$folder/frames"
    $jsonWrites="$folder/json_writes"
    $jsonReads="$folder/json_reads"
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
}else{
    $folder=".artifacts/scalar-arrays/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    if(!$WindowsLibrary){
        & ./tools/build-oracle.ps1
        cargo build --offline --locked --lib
        if($LASTEXITCODE){throw 'Scalar array library build failed'}
        $WindowsLibrary='.artifacts/target/debug'
    }
    $exe="$folder/scalar_arrays.exe"
    rustc --edition 2024 -O --extern "dbreeze=$WindowsLibrary/libdbreeze.rlib" -L "dependency=$WindowsLibrary/deps" "tools/scalar_arrays.rs" -o $exe
    if($LASTEXITCODE){throw 'Scalar array probe build failed'}
    $floats="$folder/float_fields.exe"
    rustc --edition 2024 -O --extern "dbreeze=$WindowsLibrary/libdbreeze.rlib" -L "dependency=$WindowsLibrary/deps" "tools/float_fields.rs" -o $floats
    if($LASTEXITCODE){throw 'Float comparison build failed'}
    $wide="$folder/wide_fields.exe"
    $relations="$folder/byte_relations.exe"
    $actions="$folder/byte_actions.exe"
    $units="$folder/text_fields.exe"
    $clr="$folder/clr_text.exe"
    $decimal="$folder/decimal_fields.exe"
    $back="$folder/convert_back.exe"
    $markers="$folder/marker_cases.exe"
    $boxed="$folder/boxed_fields.exe"
    $enums="$folder/enum_fields.exe"
    $nullKeys="$folder/null_keys.exe"
    $exceptions="$folder/exception_fields.exe"
    $varints="$folder/varint_fields.exe"
    $proto="$folder/proto_fields.exe"
    $binary="$folder/binary_fields.exe"
    $js="$folder/js_fields.exe"
    $frames="$folder/frames.exe"
    $jsonWrites="$folder/json_writes.exe"
    $jsonReads="$folder/json_reads.exe"
    foreach($test in 'wide_fields','byte_relations','byte_actions','text_fields','clr_text','decimal_fields','convert_back','marker_cases','boxed_fields','enum_fields','null_keys','exception_fields','varint_fields','proto_fields','binary_fields','js_fields','frames','json_writes','json_reads'){
        rustc --edition 2024 -O --extern "dbreeze=$WindowsLibrary/libdbreeze.rlib" -L "dependency=$WindowsLibrary/deps" "tools/$test.rs" -o "$folder/$test.exe"
        if($LASTEXITCODE){throw "Probe build failed for $test"}
    }
    $prefix=@()
}
# Python reads binary stdout directly. PowerShell text pipelines can
# damage arbitrary byte streams, especially on older host versions.
python tools/scalar_arrays.py $oracle $exe @prefix > "$folder/scalar-results.tsv"
if($LASTEXITCODE){throw "Scalar array comparison failed in $folder"}
Get-Content -LiteralPath "$folder/scalar-results.tsv" -TotalCount 1
python tools/scalar_arrays.py --floats $oracle $floats @prefix
if($LASTEXITCODE){throw "Floating point comparison failed in $folder"}
python tools/wide_fields.py $oracle $wide @prefix
if($LASTEXITCODE){throw "Integer and date comparison failed in $folder"}
if (!$LinuxFolder) {
    dotnet $oracle numeric-limits $folder
    if($LASTEXITCODE){throw 'NumericLimitTests or ByteOrderTests failed'}
    Write-Output 'PASS DBreeze 1.149 NumericLimitTests and ByteOrderTests'
}
python tools/byte_relations.py $oracle $relations @prefix
if($LASTEXITCODE){throw "Byte sequence comparison failed in $folder"}
python tools/byte_actions.py $oracle $actions @prefix
if($LASTEXITCODE){throw "Byte action comparison failed in $folder"}
python tools/text_fields.py $oracle $units @prefix
if($LASTEXITCODE){throw "Text field comparison failed in $folder"}
python tools/clr_text.py $oracle $clr @prefix
if($LASTEXITCODE){throw "CLR text comparison failed in $folder"}
python tools/decimal_fields.py $oracle $decimal @prefix
if($LASTEXITCODE){throw "Decimal field or disk comparison failed in $folder"}
python tools/convert_back.py $oracle $back @prefix
if($LASTEXITCODE){throw "CLR value and row comparison failed in $folder"}
if (!$LinuxFolder) {
    dotnet $oracle converter-lifetime $folder
    if($LASTEXITCODE){throw 'ConverterLifetimeTests failed'}
    Write-Output 'PASS DBreeze 1.149 ConverterLifetimeTests'
    dotnet $oracle nullable-enums $folder
    if($LASTEXITCODE){throw 'NullableEnumTests failed'}
    Write-Output 'PASS DBreeze 1.149 NullableEnumTests'
}
python tools/marker_cases.py $oracle $markers @prefix
if($LASTEXITCODE){throw "Mutable type marker comparison failed in $folder"}
python tools/boxed_fields.py $oracle $boxed @prefix
if($LASTEXITCODE){throw "Boxed fields or secondary indexes differ in $folder"}
python tools/enum_fields.py $oracle $enums @prefix
if($LASTEXITCODE){throw "Enum fields or rows differ in $folder"}
python tools/null_keys.py $oracle $nullKeys @prefix
if($LASTEXITCODE){throw "Null key handling differs in $folder"}
python tools/exception_fields.py $oracle $exceptions @prefix
if($LASTEXITCODE){throw "Exception fields differ in $folder"}
python tools/varint_fields.py $oracle $varints @prefix
if($LASTEXITCODE){throw "Biser integer comparison failed in $folder"}
python tools/proto_fields.py $oracle $proto @prefix
if($LASTEXITCODE){throw "Standalone Biser collections differ in $folder"}
python tools/binary_fields.py $oracle $binary @prefix
if($LASTEXITCODE){throw "Binary Biser fields differ in $folder"}
python tools/js_fields.py $oracle $js @prefix
if($LASTEXITCODE){throw "JavaScript Biser fields differ in $folder"}
python tools/frames.py $oracle $frames @prefix
if($LASTEXITCODE){throw "Biser object and collection frames differ in $folder"}
python tools/json_writes.py $oracle $jsonWrites @prefix
if($LASTEXITCODE){throw "Biser JSON writes differ in $folder"}
python tools/json_reads.py $oracle $jsonReads @prefix
if($LASTEXITCODE){throw "Biser JSON reads differ in $folder"}
