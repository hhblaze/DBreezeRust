param([switch]$Prepared, $Interop)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if(!$Prepared -and !$Interop){
    & ./tools/build-hooks.ps1
    cargo build --locked --offline --example interop --features crash-tests
    if($LASTEXITCODE){throw 'Remote crash probe build failed'}
}
$rust = if ($Interop) { "$env:CARGO_TARGET_DIR/debug/examples/interop.exe" } else { '.artifacts/target/debug/examples/interop.exe' }
$oracle = if ($Interop) { $Interop.Release.Runner } else { '.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll' }
$root="$PWD/.artifacts/remote-crash/$([guid]::NewGuid())"
Write-Output $root
$priorHash=$env:DBREEZE_REFERENCE_SHA256
$priorNet=$env:DBREEZE_NET_CRASH_AT
$priorRust=$env:DBREEZE_CRASH_AT
function Invoke-RemoteAction([string]$RuntimeName,[string]$Action,[string]$Folder,[int]$Expected=0){
    if ($RuntimeName -eq 'net') {
        $runner = if ($Interop -and $Expected -eq 86) { $Interop.Hooks.Runner } else { $oracle }
        dotnet $runner $Action $Folder remote
    } else { & $rust $Action $Folder remote }
    if($LASTEXITCODE -ne $Expected){throw "Remote action $RuntimeName $Action $Folder exit $LASTEXITCODE expected $Expected"}
}
function Test-RemoteParticipant([string]$Source) {
    $original="$Source/tenant/db"
    foreach($kind in 'missing','second','truncated','header'){
        $copy="$Source-$kind"
        $db="$copy/tenant/db"
        New-Item -ItemType Directory -Path $db | Out-Null
        $exclude=$kind -in 'missing','second'
        $number=if($kind -eq 'second'){'10000002'}else{'10000001'}
        Get-ChildItem -LiteralPath $original -File | Where-Object {
            !$exclude -or $_.Name -notlike "$number*"
        } | Copy-Item -Destination $db
        if($kind -eq 'truncated'){[IO.File]::WriteAllBytes("$db/10000001",[byte[]]::new(63))}
        if($kind -eq 'header'){
            $bytes=[IO.File]::ReadAllBytes("$db/10000001")
            $bytes[0]=255
            [IO.File]::WriteAllBytes("$db/10000001",$bytes)
        }
        $prior=Get-ChildItem -LiteralPath $db -File | Get-FileHash
        $errorText=switch($kind){
            'missing'{'missing committed participant'}
            'second'{'missing committed participant'}
            'truncated'{'truncated DBreeze root'}
            'header'{'unknown root protocol'}
        }
        foreach($reader in 'rust','net','rust','net'){
            if($reader -eq 'net'){
                # The .NET preflight checks length. Rust additionally decodes the root.
                if($kind -eq 'header'){continue}
                $out=Invoke-RemoteAction net reject-remote-participant $copy
                $expected=if($exclude){'FileNotFoundException'}else{'InvalidDataException'}
                if($out -notcontains "rejected $expected"){throw "Unexpected .NET rejection $out"}
            }else{
                $out=& $rust lost-participant $copy remote 2>&1
                if($LASTEXITCODE -ne 1 -or ($out -join ' ') -notlike "*$errorText*"){throw "Recovery accepted $kind or unexpected failure $out"}
            }
            foreach($item in $prior){
                if((Get-FileHash -LiteralPath $item.Path).Hash -ne $item.Hash){throw "Recovery changed $($item.Path)"}
            }
            if($exclude -and (Get-ChildItem -LiteralPath $db -Filter "$number*")){
                throw 'Missing participant initialized during failed recovery'
            }
        }
        Get-ChildItem -LiteralPath $original -File -Filter "$number*"|Copy-Item -Destination $db -Force
        if($kind -eq 'second'){Invoke-RemoteAction net verify $copy}
        Invoke-RemoteAction rust verify $copy
        if($kind -ne 'second'){Invoke-RemoteAction net verify $copy}
        Write-Output "PASS $kind participant, intact journal and successful retry in $copy"
    }
}
try{
    $env:DBREEZE_REFERENCE_SHA256 = if ($Interop) { $Interop.Hooks.Hash } else {
        (Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
    }
    $env:DBREEZE_NET_CRASH_AT=$null
    $env:DBREEZE_CRASH_AT=$null
    foreach($runtime in 'net','rust'){
        $other=if($runtime -eq 'net'){'rust'}else{'net'}
        $late=if($runtime -eq 'net'){'journal.committed','journal.participant-finalized'}else{'journal','finalized'}
        # RISR flushes data and rollback with separate commands 10 and 11.
        # Their completion hooks live in RISR, outside the table write methods.
        $early=if($runtime -eq 'net'){
            'remote.rollback.written','storage.rollback.flushed','remote.rollback-helper.written',
            'remote.rollback-helper.flushed','remote.data.written','storage.data.flushed',
            'transaction.participant-prepared','journal.before-commit-marker'
        }else{
            'remote.rollback.written','remote.rollback.flushed','remote.rollback-helper.written',
            'remote.rollback-helper.flushed','remote.data.written','remote.data.flushed','patch','root'
        }
        $phases=$early+$late
        foreach($phase in $phases){
            $folder="$root/$runtime-$phase"
            Invoke-RemoteAction $other create $folder
            if($runtime -eq 'net'){$env:DBREEZE_NET_CRASH_AT=$phase}else{$env:DBREEZE_CRASH_AT=$phase}
            Invoke-RemoteAction $runtime extend $folder 86
            $env:DBREEZE_NET_CRASH_AT=$null
            $env:DBREEZE_CRASH_AT=$null
            if($phase -eq $late[0]){Test-RemoteParticipant $folder}
            $check=if($late -contains $phase){'verify'}else{'base'}
            Invoke-RemoteAction $other $check $folder
            Invoke-RemoteAction $runtime $check $folder
            Write-Output "PASS $runtime remote crash $phase"
        }
    }
}finally{
    $env:DBREEZE_REFERENCE_SHA256=$priorHash
    $env:DBREEZE_NET_CRASH_AT=$priorNet
    $env:DBREEZE_CRASH_AT=$priorRust
}
