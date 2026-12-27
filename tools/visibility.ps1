param([string]$LinuxFolder,[string[]]$Loader,[string]$WindowsLibrary)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/visibility/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    if(!$WindowsLibrary){
        & ./tools/build-oracle.ps1
        . ./tools/rust-deps.ps1
        $deps=Get-DBreezeRustDependencies
        $WindowsLibrary='.artifacts/target/debug'
    }else{
        $deps=@("-Ldependency=$WindowsLibrary/deps")
    }
    foreach($test in 'visibility','boundaries','scan_timing'){
        rustc --edition 2024 -O --extern "dbreeze=$WindowsLibrary/libdbreeze.rlib" @deps "tools/$test.rs" -o "$folder/$test.exe"
        if($LASTEXITCODE){throw "$test probe build failed"}
    }
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if (!$LinuxFolder) {
    dotnet $oracle exception-factory
    if ($LASTEXITCODE) {throw 'ExceptionFactoryTests failed'}
    Write-Output 'PASS DBreeze 1.149 ExceptionFactoryTests'
}
foreach($case in 'visibility','visibility-flags','merge-width','boundaries','scan-timing'){
    $wanted=@{visibility=6240;'visibility-flags'=780;'merge-width'=44;boundaries=7692;'scan-timing'=320}[$case]
    $test=if($case -eq 'boundaries'){'boundaries'}elseif($case -eq 'scan-timing'){'scan_timing'}else{'visibility'}
    $opts=@()
    if($case -eq 'merge-width'){$opts+= 'width'}
    if($case -eq 'visibility-flags'){$opts+= 'flags'}
    foreach($mode in 'memory','disk','mixed','remote'){
        $netPath=if($mode -eq 'memory'){'memory'}else{"$folder/$case-net"}
        $rustPath=if($mode -eq 'memory'){'memory'}else{"$folder/$case-rust"}
        if($mode -in 'remote','mixed'){
            $netPath="$mode=$folder/$case-$mode-net"
            $rustPath="$mode=$folder/$case-$mode-rust"
        }
        $expected=dotnet $oracle $case $netPath
        if($LASTEXITCODE -or $expected.Count -ne $wanted){throw "Missing .NET $case observations in $mode"}
        if($LinuxFolder){
            $actual=wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/$test" $rustPath @opts
        }else{
            $actual=& "$folder/$test.exe" $rustPath @opts
        }
        if($LASTEXITCODE -or $actual.Count -ne $wanted){throw "Missing Rust $case observations in $mode"}
        for($i=0;$i -lt $wanted;$i++){
            if($expected[$i] -cne $actual[$i]){
                throw "$case $mode mismatch at $i expected $($expected[$i]) got $($actual[$i])"
            }
        }
        Write-Output "PASS $case $mode $wanted observations"
    }
}
