# The installed package is always the .NET reader. Only an intentional
# exit at a .NET durability checkpoint runs the separate workspace build.
param([switch]$Fresh)
$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/.."
$priorTarget = $env:CARGO_TARGET_DIR
$priorHash = $env:DBREEZE_REFERENCE_SHA256
$priorRust = $env:DBREEZE_CRASH_AT
$priorNet = $env:DBREEZE_NET_CRASH_AT
try {
    & ./tools/dotnet-env.ps1
    $env:DBREEZE_NET_CRASH_AT = $null
    $env:DBREEZE_CRASH_AT = $null
    $root = Join-Path $PWD ".artifacts/interop/$([guid]::NewGuid())"
    $build = if ($Fresh) { "$root/build" } else { "$PWD/.artifacts/interop-build" }
    $env:CARGO_TARGET_DIR = if ($Fresh) { "$build/target" } else { "$PWD/.artifacts/target" }
    $rust = "$env:CARGO_TARGET_DIR/debug/examples/interop.exe"
    Write-Output "Interop run $root"
    $interop = & ./tools/build-interop.ps1 -BuildRoot $build
    $oracle = $interop.Release.Runner
    $env:DBREEZE_REFERENCE_SHA256 = $interop.Hooks.Hash
    Write-Output "NuGet net8.0 reference $($interop.Release.Identity)"
    Write-Output "Workspace crash writer $($interop.Hooks.Identity)"

    cargo build --locked --offline --example interop --example remote_handler --features crash-tests
    if($LASTEXITCODE){throw 'build failed'}
    cargo run --locked --offline --example remote -- $oracle "$root/remote"
    if($LASTEXITCODE){throw 'RemoteInstance failed'}
    dotnet $oracle base "$root/remote/tenant/db"
    if($LASTEXITCODE){throw 'remote disk verification failed'}
    dotnet $oracle remote-client "$root/reverse" "$env:CARGO_TARGET_DIR/debug/examples/remote_handler.exe"
    if($LASTEXITCODE){throw 'RemoteInstance reverse comparison failed'}
    dotnet $oracle verify "$root/reverse/rust/tenant/db"
    if($LASTEXITCODE){throw 'RemoteInstance local verification by .NET failed'}
    & $rust verify "$root/reverse/rust/tenant/db"
    if($LASTEXITCODE){throw 'RemoteInstance local verification by Rust failed'}
    function Invoke-Probe($runtime,$action,$db,$expected=0) {
        if ($runtime -eq 'R') { & $rust $action $db }
        elseif ($expected -eq 86) { dotnet $interop.Hooks.Runner $action $db }
        else { dotnet $oracle $action $db }
        if($LASTEXITCODE -ne $expected){throw "failed $runtime $action $db ($LASTEXITCODE)"}
    }
    foreach($pair in 'NRN','RNR','RRN','NNR'){
        $db="$root/$pair"
        Invoke-Probe $pair.Substring(0,1) create $db
        Invoke-Probe $pair.Substring(1,1) extend $db
        Invoke-Probe $pair.Substring(2,1) verify $db
    }
    foreach($pair in 'NR','RN'){
        $db="$root/$pair"
        Invoke-Probe $pair.Substring(0,1) nullable-create $db
        Invoke-Probe $pair.Substring(1,1) nullable-check $db
        Invoke-Probe $pair.Substring(0,1) deep-create $db
        Invoke-Probe $pair.Substring(1,1) deep-edit $db
        Invoke-Probe $pair.Substring(0,1) deep-verify $db
        Invoke-Probe $pair.Substring(0,1) trie-seed $db
        Invoke-Probe $pair.Substring(1,1) trie-edit $db
        Invoke-Probe $pair.Substring(0,1) trie-verify $db
        Invoke-Probe $pair.Substring(1,1) trie-verify $db
        Invoke-Probe $pair.Substring(0,1) indexes $db
        Invoke-Probe $pair.Substring(1,1) check-indexes $db
        Invoke-Probe $pair.Substring(1,1) mutate-indexes $db
        Invoke-Probe $pair.Substring(0,1) changed $db
        Invoke-Probe $pair.Substring(0,1) crypto-create $db
        Invoke-Probe $pair.Substring(1,1) crypto-check $db
        Invoke-Probe $pair.Substring(0,1) graph $db
        Invoke-Probe $pair.Substring(1,1) check-graph $db
        Invoke-Probe $pair.Substring(0,1) external $db
        Invoke-Probe $pair.Substring(1,1) check-external $db
        Invoke-Probe $pair.Substring(0,1) quant $db
        $fromRust=@(Invoke-Probe R check-quant $db | Where-Object {$_ -like 'Q *'})
        $fromNet=@(Invoke-Probe N check-quant $db | Where-Object {$_ -like 'Q *'})
        if($fromRust.Count -ne 16 -or $fromNet.Count -ne 16){throw 'Incomplete quantization output'}
        for($i=0;$i -lt 16;$i++){
            $r=$fromRust[$i].Split(' ')
            $n=$fromNet[$i].Split(' ')
            if($r.Count -ne 8 -or $n.Count -ne 8 -or $r[1] -ne $n[1] -or $r[2] -ne $n[2]){throw 'Wrong quantized bytes'}
            foreach($j in 3..7){
                $err=[math]::Abs([double]$r[$j]-[double]$n[$j])
                if(![double]::IsFinite($err) -or $err -gt 1e-5){throw "Wrong quantized component $i $j $err"}
            }
        }
        Write-Output "PASS $pair TurboQuant MSE and InnerProduct bits 1..8"
    }
    New-Item -ItemType Directory "$root/ibp-net","$root/ibp-rust" | Out-Null
    dotnet $oracle backup "$root/for-backup" "$root/ibp-net"
    if($LASTEXITCODE){throw 'NET backup'}
    & $rust restore "$root/from-net" "$root/ibp-net"
    if($LASTEXITCODE){throw 'Rust restore'}
    Invoke-Probe R base "$root/from-net"
    & $rust backup "$root/from-net" "$root/ibp-rust"
    if($LASTEXITCODE){throw 'Rust backup'}
    dotnet $oracle restore "$root/from-rust" "$root/ibp-rust"
    if($LASTEXITCODE){throw 'NET restore'}
    Invoke-Probe N base "$root/from-rust"
    foreach($phase in 'undo','marker','patch','root','data','journal','finalized'){
        $db="$root/rust-$phase"
        Invoke-Probe N create $db
        try {
            $env:DBREEZE_CRASH_AT=$phase
            Invoke-Probe R extend $db 86
        } finally {Remove-Item Env:DBREEZE_CRASH_AT -ErrorAction SilentlyContinue}
        $check=if($phase -in 'journal','finalized'){'verify'}else{'base'}
        Invoke-Probe N $check $db
        Invoke-Probe R $check $db
        Write-Output "PASS Rust crash $phase"
    }
    foreach($phase in 'restore-record','restore-synced'){
        $db="$root/resume-$phase"
        Invoke-Probe N create $db
        try {
            $env:DBREEZE_CRASH_AT='data'
            Invoke-Probe R extend $db 86
            $env:DBREEZE_CRASH_AT=$phase
            Invoke-Probe R base $db 86
        } finally {Remove-Item Env:DBREEZE_CRASH_AT -ErrorAction SilentlyContinue}
        Invoke-Probe N base $db
        Invoke-Probe R base $db
        Write-Output "PASS resumed Rust recovery $phase"
    }

    foreach($phase in 'storage.rollback.flushed','storage.active-marker.flushed','transaction.participant-prepared','journal.before-commit-marker','journal.committed','journal.participant-finalized'){
        $db="$root/net-$phase"
        Invoke-Probe R create $db
        try {
            $env:DBREEZE_NET_CRASH_AT=$phase
            Invoke-Probe N extend $db 86
        } finally {Remove-Item Env:DBREEZE_NET_CRASH_AT -ErrorAction SilentlyContinue}
        $check=if($phase -in 'journal.committed','journal.participant-finalized'){'verify'}else{'base'}
        Invoke-Probe R $check $db
        Invoke-Probe N $check $db
        Write-Output "PASS NET crash $phase"
    }
    & ./tools/remote-crash.ps1 -Interop $interop
    & ./tools/nested-crash.ps1 -Interop $interop
    Write-Output 'Interop complete. Release exchange, crash recovery, RemoteInstance and nested tables passed.'
} finally {
    $env:CARGO_TARGET_DIR = $priorTarget
    $env:DBREEZE_REFERENCE_SHA256 = $priorHash
    $env:DBREEZE_CRASH_AT = $priorRust
    $env:DBREEZE_NET_CRASH_AT = $priorNet
    Pop-Location
}
