$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$dir="$PWD/.artifacts/queries/$([guid]::NewGuid())"
& "$PSScriptRoot/dotnet-env.ps1"
dotnet build tools/oracle/Oracle.csproj -c Release --artifacts-path $dir -p:NuGetAudit=false -p:DBreezeBaseline=1.149
if($LASTEXITCODE){throw 'Oracle build failed'}
$identity = dotnet "$dir/bin/Oracle/release/Oracle.dll" reference
if ($LASTEXITCODE -or $identity -notlike '1.149.* release') {throw "Unexpected query reference: $identity"}
Write-Output $identity
. ./tools/rust-deps.ps1
$deps = Get-DBreezeRustDependencies
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/queries.rs -o "$dir/query.exe"
if($LASTEXITCODE){throw 'Query build failed'}
$rust=& "$dir/query.exe"
if($LASTEXITCODE -or $rust.Count -ne 18){throw 'Rust query failure'}
$disk=& "$dir/query.exe" "$dir/db"
if($LASTEXITCODE -or $disk.Count -ne 18){throw 'Rust disk query failure'}
$net=dotnet "$dir/bin/Oracle/release/Oracle.dll" queries
if($LASTEXITCODE -or $net.Count -ne 18){throw 'Oracle query failure'}
$net | Set-Content "$dir/net.txt"
$rust | Set-Content "$dir/rust.txt"
$disk | Set-Content "$dir/disk.txt"
$errors=0
for($i=0;$i -lt 18;$i++){
    if($net[$i] -cne $rust[$i] -or $net[$i] -cne $disk[$i]){
        Write-Output ".NET $($net[$i])"
        Write-Output "Rust $($rust[$i])"
        Write-Output "Disk $($disk[$i])"
        $errors++
    }
}
if($errors){throw "Different query results $errors of 18 in $dir"}
Write-Output 'PASS all 18 forward and backward scan comparisons on disk and in memory'
