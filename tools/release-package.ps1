# Only complete, released four-part DBreeze packages are candidates.
function Get-DBreezeReleaseDll {
    param([Parameter(Mandatory)][string]$BuildRoot, [version]$RequiredVersion)
    $net = [IO.Path]::GetFullPath("$PSScriptRoot/../../DBreeze")
    $package = Get-ChildItem -LiteralPath "$net/Deployment/Nuget" -File -Filter 'DBreeze.*.nupkg' |
        Where-Object { $_.BaseName -cmatch '^DBreeze\.\d+\.\d+\.\d+\.\d+$' } |
        Where-Object { !$RequiredVersion -or [version]$_.BaseName.Substring(8) -eq $RequiredVersion } |
        Sort-Object { [version]$_.BaseName.Substring(8) } -Descending |
        Select-Object -First 1
    if (!$package) { throw "No released DBreeze package matching [$RequiredVersion] in $net/Deployment/Nuget" }
    $version = $package.BaseName.Substring(8)
    $packageHash = (Get-FileHash -LiteralPath $package.FullName -Algorithm SHA256).Hash
    if ($version -eq '1.149.2026.1227' -and
        $packageHash -cne '0F3C277D1061781F64668FF607E7305B33DE3A47B3A5C11A2E4E9DF8B8F47057') {
        throw 'Unexpected 1.149 release package hash'
    }
    $zip = [IO.Compression.ZipFile]::OpenRead($package.FullName)
    try {
        $spec = $zip.GetEntry('DBreeze.nuspec')
        if (!$spec) { throw "Missing DBreeze.nuspec in $package" }
        $stream = $spec.Open()
        try {
            $xml = [xml]::new()
            $xml.XmlResolver = $null
            $xml.Load($stream)
        } finally { $stream.Dispose() }
        if ($xml.package.metadata.id -cne 'DBreeze' -or $xml.package.metadata.version -cne $version) {
            throw "Package metadata mismatch in $package"
        }
        $entry = @($zip.Entries | Where-Object FullName -CEQ 'lib/net8.0/DBreeze.dll')
        if ($entry.Count -ne 1) { throw "Expected one lib/net8.0/DBreeze.dll in $package" }
        $stream = $entry[0].Open()
        try { $sha = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
        finally { $stream.Dispose() }

        $folder = Join-Path $BuildRoot "package/$version"
        New-Item -ItemType Directory -Force -Path $folder | Out-Null
        $dll = Join-Path $folder 'DBreeze.dll'
        if (!(Test-Path -LiteralPath $dll)) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry[0], $dll)
        }
        if ((Get-FileHash -LiteralPath $dll).Hash -cne $sha -or
            [Reflection.AssemblyName]::GetAssemblyName($dll).Version.ToString() -cne $version) {
            throw "Release DLL does not match $package. Check $dll"
        }
        return $dll
    } finally { $zip.Dispose() }
}
