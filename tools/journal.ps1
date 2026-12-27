param([string]$LinuxFolder,[string[]]$Loader,[switch]$CompactOnly,[switch]$RecoveryOnly,[switch]$ResetFailuresOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $journalCases="$folder/journal_cases"
}else{
    $folder=".artifacts/journal/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    cargo build --offline --locked --lib --features crash-tests
    if($LASTEXITCODE){throw 'Journal library build failed'}
    if(!$CompactOnly -and !$RecoveryOnly -and !$ResetFailuresOnly){
        rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/journal.rs -o "$folder/journal.exe"
        if($LASTEXITCODE){throw 'Journal test build failed'}
    }
    $prefix=@()
    $journalCases="$folder/journal_cases.exe"
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/journal_cases.rs -o $journalCases
    if($LASTEXITCODE){throw 'Standalone journal test build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
if($ResetFailuresOnly){
    python -B tools/journal_cases.py --reset-failures $oracle $journalCases @prefix
    if($LASTEXITCODE){throw "Remote journal reset failure comparison failed in $folder"}
    return
}
if($RecoveryOnly){
    python -B tools/journal_cases.py --recover $oracle $journalCases @prefix
    if($LASTEXITCODE){throw "Standalone journal recovery failed in $folder"}
    return
}
if($CompactOnly){
    python -B tools/journal_cases.py --compact $oracle $journalCases @prefix
    if($LASTEXITCODE){throw "Standalone journal compaction failed in $folder"}
    return
}
python -B tools/journal_cases.py --report "$folder/journal-cases.json" $oracle $journalCases @prefix
if($LASTEXITCODE){throw "Standalone journal observations failed in $folder"}
Write-Output "Journal report $folder/journal-cases.json"
if(!$LinuxFolder){
    $previous=$env:DBREEZE_OVERLAP_ORACLE
    try {
        $env:DBREEZE_OVERLAP_ORACLE=(Resolve-Path -LiteralPath $oracle).Path
        $output=cargo test --locked --offline --lib --features crash-tests engine::publication::tests::recover_overlapping_writers -- --exact --nocapture
        $output
        if($LASTEXITCODE -or @($output|Where-Object {$_ -like 'PASS overlap *'}).Count -ne 4 -or @($output|Where-Object {$_ -like 'verified overlap-*'}).Count -ne 4){
            throw 'Rust crash and .NET recovery of concurrent writers failed'
        }
    } finally {
        $env:DBREEZE_OVERLAP_ORACLE=$previous
    }
}
function Invoke-JournalProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle journal $Action $Path
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/journal" $Action $Path
    }else{
        & "$folder/journal.exe" $Action $Path
    }
    $expected=if($Action -match '^(redirect-)?(prepared|marked|partial)$'){86}else{0}
    if($LASTEXITCODE -ne $expected){throw "Journal failure $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Assert-JournalCount([string]$Path,[int]$Expected) {
    # The committed root stores an unsigned big-endian count at bytes 7..14.
    # Inspect the raw file before either runtime can trigger recovery.
    $name=Join-Path $Path '_DBreezeTranJrnl'
    $file=[IO.File]::OpenRead((Resolve-Path -LiteralPath $name).Path)
    try{
        $header=[byte[]]::new(64)
        $file.ReadExactly($header,0,64)
        if(@($header[7..13] -ne 0).Count -ne 0 -or $header[14] -ne $Expected){
            throw "Expected $Expected journal decisions in $name"
        }
    }finally{$file.Dispose()}
}
$net=Invoke-JournalProbe N events $folder
$rust=Invoke-JournalProbe R events $folder
if($net.Count -ne 6 -or ($net -join ',') -cne ($rust -join ',')){throw "Participant order differs"}
foreach($route in 'public','redirect'){
    foreach($mode in 'commit','prepared','marked','partial'){
        foreach($case in 'NRN','RNR'){
            $db="$folder/journal-$route-$mode-$case"
            Invoke-JournalProbe $case[0] create $db
            $rustWrite=if($route -eq 'redirect' -and $case[1] -eq 'R'){"redirect-$mode"}else{$mode}
            Invoke-JournalProbe $case[1] $rustWrite $db
            $markers=Get-ChildItem -LiteralPath $db -File -Filter '*.rhp' | Where-Object { $_.Name -match '^[0-9]+\.rhp$' }
            $pending=0
            foreach($file in $markers) {
                $bytes=[IO.File]::ReadAllBytes($file.FullName)
                if($bytes.Length -eq 8 -and $bytes[0] -eq 128 -and ($bytes[1..7] -ne 0)){$pending++}
            }
            $needed=switch($mode){'commit'{0} 'partial'{1} default{2}}
            if($pending -ne $needed){throw "Expected $needed prepared files in $db, got $pending"}
            $decisions=if($mode -in 'marked','partial'){1}else{0}
            Assert-JournalCount $db $decisions
            $state=if($mode -eq 'prepared'){'old'}else{'new'}
            foreach($reader in $case[2],$case[1]) {
                $read=if($route -eq 'redirect' -and $reader -eq 'R'){"redirect-$state"}else{$state}
                Invoke-JournalProbe $reader $read $db
                Assert-JournalCount $db 0
            }
            Write-Output "PASS $route journal $mode $case, $pending prepared"
        }
    }
}
if(!$LinuxFolder){
    # The writer exits with a durable decision and both participants prepared.
    # Preserve a second log at the recycling boundary before each interruption.
    $source="$folder/recovery-source"
    Invoke-JournalProbe N create $source
    Invoke-JournalProbe N marked $source
    Assert-JournalCount $source 1
    $log=[IO.File]::OpenWrite((Resolve-Path -LiteralPath "$source/10000002.rol").Path)
    try{$log.SetLength(131072);$log.Flush($true)}finally{$log.Dispose()}
    $savedPoint=$env:DBREEZE_CRASH_AT
    try {
        foreach($kind in 'local','remote'){
            $points=@('journal.recovery-participant-finalized@1','journal.recovery-participant-finalized@2','journal.removed')
            if($kind -eq 'local'){
                $points+=@('recovery.rollback.recycled','journal.empty-root.committed','journal.tail.trimmed','journal.rollback.trimmed','journal.helper.trimmed')
            }
            foreach($point in $points){
                $db="$folder/recovery-$kind-$point"
                Copy-Item -LiteralPath $source -Destination $db -Recurse
                $action=if($kind -eq 'local'){'new'}else{'redirect-new'}
                $env:DBREEZE_CRASH_AT=$point
                & "$folder/journal.exe" $action $db
                $env:DBREEZE_CRASH_AT=$null
                if($LASTEXITCODE -ne 86){throw "Recovery did not stop at $kind $point"}
                $decisions=if($point -like 'journal.recovery-participant-*' -or $point -eq 'recovery.rollback.recycled'){1}else{0}
                Assert-JournalCount $db $decisions
                Invoke-JournalProbe N new $db
                Assert-JournalCount $db 0
                Invoke-JournalProbe R new $db
                Write-Output "PASS second crash in $kind recovery at $point, .NET then Rust"
            }
        }
    } finally {
        $env:DBREEZE_CRASH_AT=$savedPoint
    }
}
foreach($encoding in 'legacy','xml'){
    foreach($case in 'NRN','RNR'){
        $db="$folder/journal-$encoding-$case"
        Invoke-JournalProbe $case[0] create $db
        Invoke-JournalProbe $case[1] prepared $db
        Invoke-JournalProbe N "seed-$encoding" $db
        Invoke-JournalProbe $case[2] $encoding $db
        Invoke-JournalProbe $case[1] $encoding $db
        Write-Output "PASS public journal $encoding $case, one selected participant"
    }
}
