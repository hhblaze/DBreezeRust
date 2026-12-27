param([switch]$UseExistingHooks)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
$root="$PWD/.artifacts/wabi-recovery/$([guid]::NewGuid())"
New-Item -ItemType Directory $root | Out-Null
Write-Output $root
& ./tools/build-oracle.ps1 -Reference 1.149
if(!$UseExistingHooks){ & ./tools/build-hooks.ps1 }
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
$hook='.artifacts/hooks-1.149.2026.1227/bin/Oracle/release/Oracle.dll'
$rust="$root/search.exe"
. ./tools/rust-deps.ps1
$deps = Get-DBreezeRustDependencies -BuildOptions @('--features','crash-tests')
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/search.rs -o $rust
if($LASTEXITCODE){throw 'Search probe build failed'}
$points=@(
    @('transaction.participant-prepared','index.before-enqueue',0),
    @('wabi.queue-prepared','wabi.queue-prepared',0),
    @('journal.before-commit-marker','journal.before-commit-marker',0),
    @('journal.committed','journal',1),
    @('journal.participant-finalized','finalized',1),
    @('journal.text-queue-finalized','journal.text-queue-finalized',1),
    @('journal.removed','journal.removed',1)
)
function Read-Search([string]$RuntimeName,[string]$Action,[string]$Folder){
    if($RuntimeName -eq 'N'){dotnet $oracle search $Action $Folder $encrypted}
    else{& $rust $Action $Folder $encrypted}
    if($LASTEXITCODE){throw "WABI $RuntimeName $Action $Folder exit $LASTEXITCODE"}
}
$oldHash=$env:DBREEZE_REFERENCE_SHA256
$oldNet=$env:DBREEZE_NET_CRASH_AT
$oldRust=$env:DBREEZE_CRASH_AT
try {
    $env:DBREEZE_REFERENCE_SHA256=(Get-FileHash '.artifacts/hooks-1.149.2026.1227/bin/DBreeze.Net8/release/DBreeze.dll').Hash
    $env:DBREEZE_NET_CRASH_AT=$null
    $env:DBREEZE_CRASH_AT=$null
    foreach($encrypted in 'false','true'){
        $admission="$root/admission-$encrypted"
        Read-Search N admission $admission
        Read-Search R read-admission $admission
        Write-Output "PASS WABI admission failure, empty commit and retry in .NET, reopened in Rust encrypted=$encrypted"
        foreach($writer in 'N','R'){
            $reader=if($writer -eq 'N'){'R'}else{'N'}
            foreach($point in $points[1,3,4]){
                $db="$root/backlog-$writer-$encrypted-$($point[0])"
                if($writer -eq 'N'){
                    $env:DBREEZE_NET_CRASH_AT=$point[0]
                    dotnet $hook search crash-backlog $db $encrypted
                    $env:DBREEZE_NET_CRASH_AT=$null
                }else{
                    $env:DBREEZE_CRASH_AT="$($point[1])@11"
                    & $rust crash-backlog $db $encrypted
                    $env:DBREEZE_CRASH_AT=$null
                }
                if($LASTEXITCODE -ne 86){throw "Missed WABI backlog checkpoint $db exit $LASTEXITCODE"}
                $expected=@("older=1","latest=$($point[2])","other=9")
                foreach($check in $reader,$writer){
                    $found=@(Read-Search $check overlap-read $db)
                    if(($expected -join "|") -cne ($found -join "|")){
                        throw "WABI backlog differs $db $check $found"
                    }
                }
                Write-Output "PASS WABI backlog $writer $reader $writer encrypted=$encrypted $($point[0]) $found"
            }
        }
        $seed="$root/seed-$encrypted"
        $before=@(Read-Search N create $seed)
        $control="$root/control-$encrypted"
        Copy-Item -LiteralPath $seed -Destination $control -Recurse
        $null=Read-Search N extend $control
        $after=@(Read-Search N verify $control)
        if(!$before.Count -or !$after.Count -or ($before -join '|') -ceq ($after -join '|')){throw 'Invalid search controls'}
        foreach($writer in 'N','R'){
            $reader=if($writer -eq 'N'){'R'}else{'N'}
            foreach($point in $points){
                $db="$root/$writer-$encrypted-$($point[0])"
                Copy-Item -LiteralPath $seed -Destination $db -Recurse
                if($writer -eq 'N'){
                    $env:DBREEZE_NET_CRASH_AT=$point[0]
                    dotnet $hook search crash-extend $db $encrypted
                    $env:DBREEZE_NET_CRASH_AT=$null
                }else{
                    $env:DBREEZE_CRASH_AT=$point[1]
                    & $rust crash-extend $db $encrypted
                    $env:DBREEZE_CRASH_AT=$null
                }
                if($LASTEXITCODE -ne 86){throw "Missed WABI checkpoint $db exit $LASTEXITCODE"}
                if($point[2]){$action='drain-final';$expected=$after}
                else{$action='drain-base';$expected=$before}
                foreach($check in $reader,$writer){
                    $found=@(Read-Search $check $action $db)
                    if(($expected -join "\n") -cne ($found -join "\n")){
                        $expected|Set-Content "$db-expected.txt"
                        $found|Set-Content "$db-$check.txt"
                        throw "WABI readback differs $db $check"
                    }
                }
                Write-Output "PASS WABI $writer $reader $writer encrypted=$encrypted $($point[0]) $action $($expected.Count) rows"
            }
        }
    }
}finally{
    $env:DBREEZE_REFERENCE_SHA256=$oldHash
    $env:DBREEZE_NET_CRASH_AT=$oldNet
    $env:DBREEZE_CRASH_AT=$oldRust
}
