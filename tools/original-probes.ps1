param([ValidateSet('nested-lifecycle','liana','disk','links')][string[]]$Modes=@('nested-lifecycle','liana','disk'),
      [ValidateSet('1.143','1.144','1.145','1.146','1.147','1.148','1.149')][string]$Reference='1.149')
$ErrorActionPreference='Stop'
if ($Reference -in '1.148','1.149' -and !$PSBoundParameters.ContainsKey('Modes')) {$Modes += 'links'}
if ($Modes -contains 'links' -and $Reference -notin '1.148','1.149'){throw 'Stored links require DBreeze 1.148 or 1.149'}
Set-Location "$PSScriptRoot/.."
& ./tools/build-probes.ps1 -Reference $Reference
$legacy=$Reference -eq '1.143'
if($legacy -and $Modes -contains 'disk'){& ./tools/build-probes.ps1 -Reference $Reference -AdjustDiskScope}
$run=".artifacts/original/$([guid]::NewGuid())"
New-Item -ItemType Directory $run | Out-Null
Write-Output $run
$original=if ($legacy) {'.artifacts/probes/bin/Probes/release/Probes.dll'} else {".artifacts/probes-$Reference/bin/Probes/release/Probes.dll"}
$actor="$run/rust-probe.exe"
$features = if ($Modes -contains 'disk') { '--features','crash-tests' } else { @() }
cargo build --offline --locked --lib @features
if($LASTEXITCODE){throw 'Library failed to build'}
rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/probe.rs -o $actor
if($LASTEXITCODE){throw 'Rust probe failed to build'}
if ($features) {
    cargo build --offline --locked --lib
    if($LASTEXITCODE){throw 'Default library build failed'}
}
function Invoke-OriginalActor([char]$RuntimeName,[string]$Mode,[string]$Action,[string]$Folder){
    if($RuntimeName -eq 'N'){
        $probe=if($legacy -and $Mode -eq 'disk' -and $Action -eq 'create'){
            '.artifacts/probes-scoped/bin/Probes/release/Probes.dll'
        }else{$original}
        dotnet $probe "--$Mode-compat" $Action --database "$Folder/db" --output "$Folder/$Action.json"
    }else{
        & $actor $Mode $Action "$Folder/db"
    }
    if($LASTEXITCODE){throw "Probe failed $RuntimeName $Mode $Action $Folder"}
    if($Mode -eq 'disk' -and $Action -in 'verify-base','verify-extended'){
        if($RuntimeName -ne 'N'){
            dotnet $original --disk-compat $Action --database "$Folder/db" --output "$Folder/$Action.json"
            if($LASTEXITCODE){throw "Reference verification failed $Action $Folder"}
        }
        $manifest=Get-Content -Raw "$Folder/$Action.json" | ConvertFrom-Json
        $expected=if($Action -eq 'verify-base'){'base/3480/6168923999988576225'}else{'extended/3562/5974521181687126634'}
        $actual="$($manifest.State)/$($manifest.RowCount)/$($manifest.Checksum)"
        if($actual -cne $expected){throw "Disk summary mismatch $actual vs $expected"}
        Write-Output "PASS $actual"
    }
}
foreach($mode in $Modes){
    $actions=switch($mode){
        'nested-lifecycle' {'write-early','write-safe','write-multi'}
        'disk' {'extend'}
        'links' {'commit','rollback','file-commit','file-rollback'}
        default {'extend','extend-mixed'}
    }
    foreach($action in $actions){
        $verify=switch($action -replace '^file-',''){
            'write-early' {'verify-early'}
            'write-safe' {'verify-safe'}
            'write-multi' {'verify-safe'}
            'commit' {'verify-commit'}
            'rollback' {'verify-rollback'}
            default {'verify-extended'}
        }
        foreach($scenario in 'NRN','RNR','RRN','NNR'){
            $case="$run/$mode-$action-$scenario"
            New-Item -ItemType Directory $case | Out-Null
            Invoke-OriginalActor $scenario[0] $mode create $case
            Invoke-OriginalActor $scenario[1] $mode verify-base $case
            if ($mode -eq 'links'){
                $number = Get-Content -LiteralPath "$case/db.donor" -Raw
                if ($number -cnotmatch '^[0-9]+$'){throw "Unexpected donor file name $number"}
                $donor = "$case/db/$number"
                $external = $action.StartsWith('file-')
                $hash = (Get-FileHash -LiteralPath $donor).Hash
                if ($external){Copy-Item -LiteralPath $donor -Destination "$case/db.source"}
            }
            Invoke-OriginalActor $scenario[1] $mode $action $case
            if ($mode -eq 'links'){
                if ((Test-Path -LiteralPath "$case/db.source") -or (Test-Path -LiteralPath $donor) -ne $external){
                    throw "Transfer consumed the wrong source $case"
                }
                if ($external -and (Get-FileHash -LiteralPath $donor).Hash -cne $hash){
                    throw "Transfer modified the original table $case"
                }
            }
            Invoke-OriginalActor $scenario[2] $mode $verify $case
            if ($mode -eq 'links'){
                $peer = if ($scenario[2] -eq 'N') {'R'} else {'N'}
                Invoke-OriginalActor $peer $mode $verify $case
            }
            Write-Output "PASS $scenario $mode $action"
        }
    }
}
if($Modes -notcontains 'disk'){return}

# Cross-read the original online .NET backup and an offline Rust export.
$scoped=if($legacy){'.artifacts/probes-scoped/bin/Probes/release/Probes.dll'}else{$original}
$case="$run/backup-nr"
New-Item -ItemType Directory $case | Out-Null
dotnet $scoped --disk-compat create-backup --database "$case/source" --backup "$case/ibp" --output "$case/created.json"
if($LASTEXITCODE){throw 'Reference backup creation failed'}
& $actor disk restore-backup "$case/db" "$case/ibp"
if($LASTEXITCODE){throw 'Rust restore failed'}
Invoke-OriginalActor R disk verify-base $case
Write-Output 'PASS .NET backup to Rust'
$case="$run/backup-rn"
New-Item -ItemType Directory $case | Out-Null
& $actor disk create "$case/source"
if($LASTEXITCODE){throw 'Rust base creation failed'}
& $actor disk create-backup "$case/source" "$case/ibp"
if($LASTEXITCODE){throw 'Rust base export failed'}
dotnet $original --disk-compat restore-backup --database "$case/db" --backup "$case/ibp" --output "$case/restored.json"
if($LASTEXITCODE){throw 'Reference restore failed'}
Invoke-OriginalActor R disk verify-base $case
Write-Output 'PASS Rust backup to .NET'

function Assert-JournalCount([string]$Database,[long]$Count){
    $header=Get-Content -LiteralPath "$Database/_DBreezeTranJrnl" -AsByteStream -TotalCount 64
    if($header.Count -ne 64){throw 'Unexpected journal header'}
    [byte[]]$bytes=$header[7..14]
    if([BitConverter]::IsLittleEndian){[Array]::Reverse($bytes)}
    if([BitConverter]::ToInt64($bytes,0) -ne $Count){throw "Expected $Count journal records"}
}
foreach($creator in 'N','R'){
    $case="$run/journal-$creator"
    New-Item -ItemType Directory $case | Out-Null
    if($creator -eq 'N' -and !$legacy){
        Invoke-OriginalActor N disk create-journal $case
    }elseif($creator -eq 'N'){
        # This pinned probe expects obsolete XML. Keep its failure visible and
        # verify the entire marker separately before allowing recovery.
        $creation=dotnet $original --disk-compat create-journal --database "$case/db" --output "$case/created.json" 2>&1
        $exitCode=$LASTEXITCODE
        $creation | Set-Content "$case/original-create-journal.log"
        if($exitCode -ne 2 -or "$creation" -notmatch 'InvalidDataException: Journal payload format changed\.'){
            throw "Unexpected original journal result $exitCode $creation"
        }
        Write-Output 'KNOWN FAILURE .NET create-journal expects unwrapped XML'
    }else{
        $previous=$env:DBREEZE_CRASH_AT
        try {
            $env:DBREEZE_CRASH_AT='journal'
            & $actor disk create-journal "$case/db"
            if($LASTEXITCODE -ne 86){throw 'Rust journal hook was not reached'}
        }finally{$env:DBREEZE_CRASH_AT=$previous}
    }
    Assert-JournalCount "$case/db" 1
    $check=if($creator -eq 'N'){'--check-journal'}else{'--check-routed-journal'}
    dotnet $original $check "$case/db"
    if($LASTEXITCODE){throw "Incorrect durable marker $creator"}
    $reader=if($creator -eq 'N'){'R'}else{'N'}
    if($creator -eq 'R'){
        # DiskCompatibilityProbe accepts only the synthetic unmarked fixture.
        # The real Rust commit has already passed the routed byte check above.
        dotnet $original --verify-recovered "$case/db"
        if($LASTEXITCODE){throw 'Routed commit failed .NET recovery'}
    }else{
        Invoke-OriginalActor $reader disk verify-journal $case
    }
    Assert-JournalCount "$case/db" 0
    if (!$legacy -and $creator -eq 'N') {
        # 1.144 requires an unconsumed decision. A separate reader checks
        # the values on the already recovered database.
        $again=dotnet $original --disk-compat verify-journal --database "$case/db" --output "$case/repeated.json" 2>&1
        if ($LASTEXITCODE -ne 2 -or "$again" -notmatch 'exactly one pending marker') {
            throw "Unexpected repeat verification: $again"
        }
        dotnet $original --verify-recovered "$case/db"
        if ($LASTEXITCODE) {throw 'Recovered database failed .NET readback'}
    }else{
        Invoke-OriginalActor $creator disk verify-journal $case
    }
    Write-Output "PASS journal $creator $reader $creator"
}
