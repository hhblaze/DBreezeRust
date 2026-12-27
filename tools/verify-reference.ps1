# Validate the package and pinned copies independently of the snapshot's manifest.
param([ValidateSet('1.147','1.148','1.149')][string]$Reference='1.149')
$ErrorActionPreference='Stop'
if ($Reference -eq '1.149') {
    $root=Join-Path $PSScriptRoot '../.artifacts/dbreeze-net8-reference-1.149.2026.1227-1e5af7b3'
    $version='1.149.2026.1227'
    $expected=@{
        'DBreeze.dll'='1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A'
        'net11.0/DBreeze.dll'='062B0B22842FE1372B4C1865939098A3A80529C8294E0757D4DE172BD5359E4F'
        "DBreeze.$version.nupkg"='0F3C277D1061781F64668FF607E7305B33DE3A47B3A5C11A2E4E9DF8B8F47057'
        'hooks/DBreeze.dll'='C135FF42F46CFFF190205D835D5BFA776835A6E3B51CE0F6724DF8282AF705EF'
    }
} elseif ($Reference -eq '1.148') {
    $root=Join-Path $PSScriptRoot '../.artifacts/dbreeze-net8-reference-1.148.2026.1225-7fa760ad'
    $version='1.148.2026.1225'
    $expected=@{
        'DBreeze.dll'='7FA760AD4C9290DE068EA7ECA26D48BF61A24A170C5908224147578BBC86F456'
        'net11.0/DBreeze.dll'='DD80928C785571ECB45FF07624932B4FFF2021D82B4F7A2650B36B62BDDFA223'
        "DBreeze.$version.nupkg"='63FFB995D660E0420CB416C62BAD84C9DC8176B7A435659F67A8E14C6994E648'
    }
} else {
    $root=Join-Path $PSScriptRoot '../.artifacts/dbreeze-net8-reference-1.147.2026.1224-dd46f955'
    $version='1.147.2026.1224'
    $expected=@{
        'DBreeze.dll'='DD46F95516C34A0B6C1F0FA883C502EF4443AB6D4C5FCC4FC29E9AE0B27A7534'
        'net11.0/DBreeze.dll'='67CDFD85F41864A72C0CC8E0C83963825F9BE4366310B25E2BFC71EFBCE019E7'
        "DBreeze.$version.nupkg"='0FCB47F4AD42191DC3F7752627820BCF4207796B73318A377D2352D62774121F'
    }
}
$manifest=Get-Content -LiteralPath (Join-Path $root 'reference.sha256')
if ($manifest.Count -ne $expected.Count) {throw 'Reference manifest changed'}
foreach ($file in $expected.Keys) {
    $path=Join-Path $root $file
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -cne $expected[$file] -or
        $manifest -cnotcontains "$($expected[$file])  $file") {throw "Invalid snapshot $file"}
    if ($file.EndsWith('.dll') -and [Reflection.AssemblyName]::GetAssemblyName($path).Version.ToString() -cne $version) {
        throw "Unexpected assembly version in $file"
    }
}
$zip=[IO.Compression.ZipFile]::OpenRead((Join-Path $root "DBreeze.$version.nupkg"))
try {
    foreach ($tfm in 'net8.0','net11.0') {
        $entry=@($zip.Entries | Where-Object FullName -CEQ "lib/$tfm/DBreeze.dll")
        if ($entry.Count -ne 1) {throw "Expected exactly one DLL for $tfm"}
        $stream=$entry[0].Open()
        try { $digest=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
        finally { $stream.Dispose() }
        $file=if($tfm -eq 'net8.0'){'DBreeze.dll'}else{'net11.0/DBreeze.dll'}
        if ($digest -cne $expected[$file]) {throw "Package mismatch for $tfm"}
        Write-Output "PASS $version package and extracted $tfm $digest"
    }
} finally { $zip.Dispose() }
if ($expected.ContainsKey('hooks/DBreeze.dll')) {
    Write-Output "PASS $version instrumented net8.0 $($expected['hooks/DBreeze.dll'])"
}
