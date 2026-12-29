param([switch]$AdjustDiskScope,[ValidateSet('1.143','1.144','1.145','1.146','1.147','1.148','1.149')][string]$Reference='1.149')
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
$head='9cf5f3aa9cee34edff1664b6f14ff46b6ed04adc'
& "$PSScriptRoot/dotnet-env.ps1"
if ($Reference -ne '1.143') {
    if ($AdjustDiskScope) {throw 'Scope adjustment is only for the historical 1.143 probe'}
    $output="$PWD/.artifacts/probes-$Reference"
    $properties=@("-p:DBreezeBaseline=$Reference")
    if ($Reference -eq '1.149') {
        . "$PSScriptRoot/release-package.ps1"
        $dll = Get-DBreezeReleaseDll -BuildRoot "$PWD/.artifacts/interop-build" -RequiredVersion 1.149.2026.1227
        $properties += "-p:DBreezeAssemblyReference=$dll"
    }
    if ($Reference -in '1.145','1.146','1.147','1.148','1.149') {
        # The benchmark still expects two pre-audit exceptions. Use the same
        # model and assertions as the rest of the benchmark on a private copy.
        $path="$output/LianaTrieCompatibilityProbe.cs"
        $source=(Get-Content -Raw -LiteralPath '../DBreeze/DBreeze.Net8.Benchmarks/LianaTrieCompatibilityProbe.cs').Replace("`r`n","`n")
        $old=@'
        AssertIndexOutOfRange(() =>
            transaction.SelectForwardStartFrom<byte[], byte[]>(MainTable, Array.Empty<byte>(), true).ToArray());
        AssertIndexOutOfRange(() =>
            transaction.SelectBackwardSkipFrom<byte[], byte[]>(MainTable, Array.Empty<byte>(), 0).ToArray());
'@
        $new=@'
        AssertRows(expected, forward,
            transaction.SelectForwardStartFrom<byte[], byte[]>(MainTable, Array.Empty<byte>(), true),
            $"EmptyForwardStart/{mode}");
        AssertRows(expected, Array.Empty<byte[]>(),
            transaction.SelectBackwardSkipFrom<byte[], byte[]>(MainTable, Array.Empty<byte>(), 0),
            $"EmptyBackwardSkip/{mode}");
'@
        $old=$old.Replace("`r`n","`n")
        if ([regex]::Matches($source,[regex]::Escape($old)).Count -ne 1) {
            throw 'Review empty key assertions in LianaTrieCompatibilityProbe'
        }
        New-Item -ItemType Directory -Force $output | Out-Null
        # Preserve the input timestamp when the private copy is unchanged.
        # Otherwise MSBuild tries to replace Probes.dll while another check uses it.
        $generated=$source.Replace($old,$new) + [Environment]::NewLine
        if (!(Test-Path -LiteralPath $path -PathType Leaf) -or
            ![string]::Equals([IO.File]::ReadAllText($path),$generated,[StringComparison]::Ordinal)) {
            [IO.File]::WriteAllText($path,$generated,[Text.UTF8Encoding]::new($false))
        }
        $properties+="-p:LianaProbe=$path"
        Write-Output "$Reference LianaTrie probe copy uses ordered rows for both empty start checks"
    }
    dotnet build tools/probes/Probes.csproj -c Release --artifacts-path $output -p:NuGetAudit=false @properties
    if($LASTEXITCODE){throw 'Compatibility probes failed to build'}
    $loaded=dotnet "$output/bin/Probes/release/Probes.dll" --reference
    if($LASTEXITCODE -or $loaded -notlike "$Reference.* release"){throw "Unexpected Probes assembly $loaded"}
    Write-Output $loaded
    return
}
$output="$PWD/.artifacts/probes"
# Reproduce the pinned probe, including its legacy marker check, after changes in the working tree.
$source = git -C ../DBreeze show "${head}:DBreeze.Net8.Benchmarks/DiskCompatibilityProbe.cs"
if ($LASTEXITCODE -or !$source) { throw 'Cannot load the reference disk probe' }
$source = $source -join "`n"
if($AdjustDiskScope){
    # Only for fixture creation. Verification uses the untouched probe.
    $output="$PWD/.artifacts/probes-scoped"
    $start=$source.IndexOf('private static void PopulateBaseData(')
    $end=$source.IndexOf('using (var schemeTransaction = engine.GetTransaction())')
    if($start -lt 0 -or $end -le $start){throw 'Unexpected probe structure'}
    $method=$source.Substring($start,$end-$start)
    if(($method -split 'using var transaction = engine\.GetTransaction\(\);').Count -ne 2){throw 'Unexpected transaction scope'}
    $method=$method.Replace('using var transaction = engine.GetTransaction();',"using (var transaction = engine.GetTransaction())`n        {")
    $source=$source.Substring(0,$start)+$method+"}`n        "+$source.Substring($end)
}
New-Item -ItemType Directory -Force $output | Out-Null
$path="$output/DiskCompatibilityProbe.cs"
$source | Set-Content -LiteralPath $path -Encoding utf8NoBOM
dotnet build tools/probes/Probes.csproj -c Release --artifacts-path $output -p:NuGetAudit=false -p:DBreezeBaseline=1.143 "-p:DiskProbe=$path"
if($LASTEXITCODE){throw 'Original compatibility probes failed to build'}
