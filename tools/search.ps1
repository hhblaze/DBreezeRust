param([string]$LinuxFolder,[string[]]$Loader,[switch]$UseExistingHooks,[switch]$SuffixOnly,[switch]$WritersOnly,[switch]$CulturesOnly,[switch]$HandoffOnly,[switch]$Utf8Only,[switch]$CyclesOnly,[switch]$WithHistory,[switch]$DraftClearOnly)
if ($DraftClearOnly -and ($PSBoundParameters.Count -ne 1)) {
    throw 'Use -DraftClearOnly separately on Windows with the current reference.'
}
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/search/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    & ./tools/build-oracle.ps1 -Reference 1.149
    if ($WithHistory) { & ./tools/build-oracle.ps1 -Reference 1.143 }
    . ./tools/rust-deps.ps1
    $buildOptions = @()
    if (!$CyclesOnly -and !$DraftClearOnly) { $buildOptions = @('--features','crash-tests') }
    $deps = Get-DBreezeRustDependencies -BuildOptions $buildOptions
    $probe=if($CyclesOnly -or $DraftClearOnly){'text_writes'}else{'search'}
    rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps "tools/$probe.rs" -o "$folder/$probe.exe"
    if($LASTEXITCODE){throw 'Search test build failed'}
}
$queryOracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
$oracle=if ($WithHistory) {'.artifacts/oracle/bin/Oracle/release/Oracle.dll'} else {$queryOracle}
if($DraftClearOnly){
    python -B -u tools/text_draft_clear.py $queryOracle "$folder/text_writes.exe" $folder
    if($LASTEXITCODE){throw "WABI clear diagnostic changed in $folder"}
    return
}
if($CyclesOnly){
    if($LinuxFolder){
        $textPrefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
        $textTool="$folder/text_writes"
    }else{
        $textPrefix=@()
        $textTool="$folder/text_writes.exe"
    }
    $historyArgs=@()
    if($WithHistory){$historyArgs=@('--history')}
    python -B -u tools/text_cycles.py @historyArgs $oracle $textTool @textPrefix
    if($LASTEXITCODE){throw "WABI cycles differ in $folder"}
    return
}
function Invoke-SearchProbe([char]$Engine,[string]$Action,[string]$Path,[switch]$Clr,[switch]$Historical) {
    $expected=if($Action.StartsWith("queue-") -or $Action -in "writers-queue","writers-interrupt"){86}else{0}
    if($Clr -and $Engine -eq 'R'){$Action="clr-$Action"}
    if($Engine -eq 'N'){
        $current=$Action -match '^(writers-|units-|suffix-|queue-overlap-|overlap-read|utf8-)' -or
            $Action -in 'create','extend','verify','drain-final','edit-migrated','check-migrated'
        $reference=if($current -and !$Historical){$queryOracle}else{$oracle}
        dotnet $reference search $Action $Path $encrypted
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/search" $Action $Path $encrypted
    }else{
        & "$folder/search.exe" $Action $Path $encrypted
    }
    if($LASTEXITCODE -ne $expected){throw "Search test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-SearchResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        throw "Search mismatch for $TestName in $folder"
    }
}
function Test-SearchUtf8 {
    $utf8=dotnet $oracle text-utf8
    if($LASTEXITCODE -or ($utf8 -join "`n") -cne ((Get-Content tests/text-utf8.txt) -join "`n")){throw 'WABI UTF-8 fixtures differ'}
    $encrypted='false'
    $damaged="a$([char]0xfffd)b"
    $before=@("1 $damaged,red","2 $damaged,red","3 $damaged,red","$damaged 1,2,3","red 1,2,3","blue","green")
    $after=@("1 $damaged,blue,red","2 red","3 green","$damaged 1","red 1,2","blue 1","green 3")
    foreach($route in 'NNN','NRN','RNR','RRN','NNR','RRR'){
        $path="$folder/utf8-$route"
        foreach($i in 0..2){
            if($i -eq 1){
                $reopened=@(Invoke-SearchProbe $route[1] 'utf8-read' $path | ForEach-Object {$_.TrimEnd()})
                Compare-SearchResult "utf8-before-$route" $before $reopened
                Write-Output "PASS utf8-before $route 7"
            }
            $action=@('utf8-create','utf8-edit','utf8-read')[$i]
            $actual=@(Invoke-SearchProbe $route[$i] $action $path | ForEach-Object {$_.TrimEnd()})
            $expected=if($i -eq 0){$before}else{$after}
            Compare-SearchResult "$action-$route" $expected $actual
            Write-Output "PASS $action $route 7"
        }
        foreach($key in 0,1){
            $path="$folder/utf8-migration-$key-$route"
            $seed=@(Invoke-SearchProbe $route[0] 'utf8-create' $path | ForEach-Object {$_.TrimEnd()})
            Compare-SearchResult "utf8-seed-$key-$route" $before $seed
            if($key){Invoke-SearchProbe $route[0] 'utf8-key' $path}
            foreach($phase in 'migrate','read','edit','reopen','source'){
                $engine=if($phase -in 'migrate','reopen'){$route[1]}else{$route[2]}
                $action=switch($phase){
                    'source' {'utf8-read'}
                    'reopen' {'utf8-read-encrypted'}
                    default {"utf8-$phase-encrypted"}
                }
                $expected=if($phase -in 'edit','reopen'){$after}else{$before}
                if($key -and $phase -eq 'source'){
                    $expected=$before.Clone()
                    $expected[3]=$damaged
                }
                $actual=@(Invoke-SearchProbe $engine $action $path | ForEach-Object {$_.TrimEnd()})
                Compare-SearchResult "utf8-$phase-$key-$route" $expected $actual
                Write-Output "PASS utf8-$phase $route key=$key 7"
            }
        }
    }
}
if($Utf8Only -or !($WritersOnly -or $CulturesOnly -or $HandoffOnly -or $SuffixOnly)){Test-SearchUtf8}
if($Utf8Only){return}
function Test-TextWriters {
    $encrypted='true'
    $ids='10,9,8,7,6,5,4,3,2,1'
    $base=@(1..10|ForEach-Object {"base $_ keep,old"})
    $base+=@("base fresh ","base keep $ids","base old $ids","base rollback ")
    $pending=@(
        'pending 1 keep,old','pending 2 keep,old','pending 3 fresh,keep','pending 4 fresh,keep',
        'pending 5 fresh,keep,old','pending 6 keep','pending 7 fresh,keep','pending 8 fresh,keep',
        'pending 9 keep,old','pending 10 keep,old','pending fresh 8,7,5,4,3',"pending keep $ids",
        'pending old 10,9,5,2,1','pending rollback '
    )
    $done=@(
        'done 1 fresh,keep','done 2 fresh,keep','done 3 fresh,keep','done 4 fresh,keep',
        'done 5 fresh,keep','done 6 fresh,keep','done 7 fresh,keep','done 8 fresh,keep',
        'done 9 fresh,keep,old','done 10 keep','done fresh 9,8,7,6,5,4,3,2,1',"done keep $ids",
        'done old 9','done rollback '
    )
    foreach($route in 'NNN','NNR','NRN','RNR','RRN'){
        $db="$folder/writers-$route"
        $created=Invoke-SearchProbe $route[0] 'writers-create' $db
        $loaded=Invoke-SearchProbe $route[1] 'writers-base' $db
        Compare-SearchResult "writers-$route-create" $base $created
        Compare-SearchResult "writers-$route-load" $base $loaded
        $edited=Invoke-SearchProbe $route[1] 'writers-edit' $db
        $read=Invoke-SearchProbe $route[2] 'writers-read' $db
        Compare-SearchResult "writers-$route-edit" ($pending+$done) $edited
        Compare-SearchResult "writers-$route-check" $done $read
    }
    foreach($route in 'NR','RN','NN','RR'){
        foreach($interrupted in $false,$true){
            $db="$folder/handoff-$route-$interrupted"
            $created=Invoke-SearchProbe $route[0] 'writers-create' $db
            Compare-SearchResult "handoff-$route-$interrupted-create" $base $created
            Invoke-SearchProbe $route[0] 'writers-queue' $db
            $action=if($interrupted){'writers-interrupt'}else{'writers-resume'}
            $edited=Invoke-SearchProbe $route[1] $action $db
            $reader=if($interrupted){$route[0]}else{$route[1]}
            $expected=if($interrupted){$pending}else{$pending+$done}
            Compare-SearchResult "handoff-$route-$interrupted-edit" $expected $edited
            if($interrupted){
                $drained=Invoke-SearchProbe $reader 'writers-read' $db
                Compare-SearchResult "handoff-$route-drain" $done $drained
            }
            $other=if($reader -eq 'R'){'N'}else{'R'}
            $read=Invoke-SearchProbe $other 'writers-read' $db
            Compare-SearchResult "handoff-$route-$interrupted-check" $done $read
        }
    }
    Write-Output 'PASS DBreeze 1.149 WABI updates across 8 handoffs with one or two process exits'
    Write-Output 'PASS WABI two writers, deferred and immediate append/remove, rollback and reopen A-D'
    if (!$WithHistory) { return }
    # Keep the original 1.143 worker regression isolated from ordinary routes.
    $oldPending=@(
        'pending 1 keep,old','pending 2 keep,old','pending 3 keep','pending 4 fresh,keep,old',
        'pending 5 fresh,keep,old','pending 6 keep','pending 7 fresh,keep','pending 8 fresh,keep',
        'pending 9 keep,old','pending 10 keep,old','pending fresh 8,7,5,4',"pending keep $ids",
        'pending old 10,9,5,4,2,1','pending rollback '
    )
    $net=@(
        'done 1 keep','done 2 fresh,keep,old','done 3 ','done 4 ',
        'done 5 fresh,keep','done 6 fresh,keep','done 7 fresh,keep','done 8 fresh,keep',
        'done 9 fresh,keep,old','done 10 keep','done fresh 9,8,7,6,5,2','done keep 10,9,8,7,6,5,2,1',
        'done old 9,2','done rollback '
    )
    # The second producer removes markers 1 for two pending IDs. Reopen
    # with replay enabled before the worker reads the persisted batch.
    foreach($producer in 'N','R'){
        $db="$folder/handoff-replay-$producer"
        $created=Invoke-SearchProbe $producer 'writers-create' $db
        Compare-SearchResult "replay-$producer-create" $base $created
        Invoke-SearchProbe $producer 'writers-queue' $db
        $edited=Invoke-SearchProbe 'N' 'writers-interrupt' $db -Historical
        Compare-SearchResult "replay-$producer-edit" $oldPending $edited
        $drained=Invoke-SearchProbe 'R' 'writers-replay' $db
        Compare-SearchResult "replay-$producer-drain" $net $drained
        $read=Invoke-SearchProbe 'N' 'writers-read' $db
        Compare-SearchResult "replay-$producer-check" $net $read
    }
    Write-Output 'PASS 2 additional historical WABI replay handoffs'
    Write-Output 'KNOWN FAILURE .NET 1.143 worker removes all terms for IDs 3 and 4 after a deferred then synchronous write'
}
function Test-CultureNames {
    $encrypted='false'
    $net=Invoke-SearchProbe N 'cultures' $folder
    $net | Set-Content -Encoding ascii "$folder/cultures.txt"
    $rust=Invoke-SearchProbe R 'cultures' $folder
    Compare-SearchResult "culture-names" $net $rust
    if($net.Count -ne 890){throw "Culture set changed in .NET ($($net.Count)). Review mappings."}
    Write-Output "PASS $($net.Count) .NET culture names and full scalar mapping by profile"
    foreach($writer in 'N','R'){
        $db="$folder/turkish-$writer"
        $expected=if($WithHistory -and $writer -eq "N"){"stored=istanbul old=1 new=0"}else{"stored=istanbul old=0 new=1"}
        $actual=Invoke-SearchProbe $writer case-rename-tr-TR $db
        if($actual -cne $expected){throw "Unexpected Turkish rename $writer $actual"}
        foreach($reader in 'N','R'){
            $checked=Invoke-SearchProbe $reader case-check-tr-TR $db
            if($checked -cne $expected){throw "Turkish rename on reopen $reader $checked"}
        }
    }
    Write-Output 'PASS DataAsTree Turkish rename and both readers after reopen'
}
if($HandoffOnly){
    if(!$WithHistory){
        dotnet $oracle writer-handoff $folder
        if($LASTEXITCODE){throw 'WriterHandoffTests failed'}
        Write-Output 'PASS DBreeze 1.149 WriterHandoffTests in MEMORY and DISK'
    }
    $result=@(dotnet $oracle write-handoff-disk)
    if($LASTEXITCODE -or $result.Count -ne 15 -or $result[-1] -cnotmatch '^directory=([0-9a-f]{32})$'){
        throw 'Missing .NET writer handoff observations'
    }
    $id=$Matches[1]
    foreach($mode in 'main','nested','remove'){
        foreach($overlap in $false,$true){
            $lost=$WithHistory -and $overlap
            $first=$lost -or $mode -ne 'remove'
            $expected="mode=$mode overlap=$overlap reserved=$lost first=$first second=$(!$lost)"
            if($result -cnotcontains "mode=$mode overlap=$overlap commit=ok" -or $result -cnotcontains $expected){
                throw "Review .NET cleanup order, expected $expected"
            }
        }
    }
    $result
    $action=if($WithHistory){'disk-handoff-history'}else{'disk-handoff'}
    Invoke-SearchProbe R $action $id
    dotnet $oracle read-handoff-disk $id
    if($LASTEXITCODE){throw 'Failed to read committed Rust data in .NET'}
    if($WithHistory){Write-Output 'KNOWN FAILURE .NET 1.143 overlapping cleanup discards a confirmed write on disk'}
    Write-Output 'PASS both readers checked six .NET and six Rust writer handoffs after reopen'
    return
}
if($CulturesOnly){Test-CultureNames;return}
function Test-TextRollback {
    $encrypted='false'
    foreach($mode in "notify-rollback","notify-sync-rollback"){
        foreach($runtime in "R","N"){
            $db="$folder/$mode-$runtime"
            $data=@(Invoke-SearchProbe $runtime $mode $db)
            $expected=if($WithHistory -and $runtime -eq "N"){"indexed="}else{"indexed=02"}
            if($data[-1] -cne $expected){throw "First insert and rollback changed in $mode $runtime"}
            foreach($reader in "R","N"){
                $checked=Invoke-SearchProbe $reader read-notify $db
                if($checked -cne $expected){throw "Wrong result after reopen in $mode $runtime $reader"}
            }
        }
        if($WithHistory){Write-Output "KNOWN FAILURE .NET 1.143 $mode loses the hit on a fresh table"}
        else{Write-Output "PASS $mode keeps ID 2 only, both writers and readers"}
    }
}
function Test-QueueReplay {
    $encrypted='false'
    $db="$folder/replay-seed"
    $consumed="$folder/replay-consumed"
    $stale="$folder/replay-stale"
    Invoke-SearchProbe N queue-create $db
    New-Item -ItemType Directory $consumed,$stale | Out-Null
    Get-ChildItem -LiteralPath $db -File | Copy-Item -Destination $consumed
    $first=Invoke-SearchProbe N drain-base $consumed
    Get-ChildItem -LiteralPath $consumed -File | Where-Object Name -NotLike '_DBreezeTextIndexer*' | Copy-Item -Destination $stale
    Get-ChildItem -LiteralPath $db -File -Filter '_DBreezeTextIndexer*' | Copy-Item -Destination $stale
    $second=Invoke-SearchProbe N drain-base $stale
    if($first[0] -cne 'base all 5A,32,28,1E,14,0A 0'){throw 'Missing initial WABI hits'}
    if($WithHistory){
        if($second[0] -cne 'base all  0'){throw 'Pinned historical replay observation changed'}
        Write-Output 'KNOWN FAILURE .NET 1.143 replaying an already applied queue removes six hits'
    }else{
        Compare-SearchResult 'stale-replay' $first $second
        $after=Invoke-SearchProbe R drain-base $stale
        Compare-SearchResult 'stale-replay-rust' $first $after
        Write-Output 'PASS DBreeze 1.149 queue replay keeps six hits, checked by both engines'
    }
    $old=$env:DBREEZE_CRASH_AT
    try {
        $env:DBREEZE_CRASH_AT='index.committed'
        & "$folder/search.exe" drain-base $db $encrypted
        if($LASTEXITCODE -ne 86){throw "Missing index commit crash $LASTEXITCODE"}
    } finally {$env:DBREEZE_CRASH_AT=$old}
    $replayed=Invoke-SearchProbe R drain-base $db
    Compare-SearchResult 'replay-after-crash' $first $replayed
    $checked=Invoke-SearchProbe N drain-base $db
    Compare-SearchResult 'replay-checked-net' $first $checked
    Write-Output 'PASS deferred replay after Rust commit before queue acknowledgement'
}
if($WritersOnly){
    Test-TextWriters
    Test-TextRollback
    if(!$LinuxFolder){Test-QueueReplay}
    return
}
foreach($encrypted in 'false','true'){
    $sync=$null
    foreach($suffix in '','-later'){
        $reference=$null
        foreach($route in 'NNN','NNR','NRN','RNR','RRN'){
            $db="$folder/suffix-$encrypted$suffix-$route"
            $created=Invoke-SearchProbe $route[0] "suffix-create$suffix" $db
            $base=Invoke-SearchProbe $route[1] "suffix-read" $db
            $edited=Invoke-SearchProbe $route[1] "suffix-edit$suffix" $db
            $check=Invoke-SearchProbe $route[2] "suffix-read" $db
            if($created.Count -ne 36 -or $edited.Count -ne 36){throw "Missing suffix observations $route"}
            foreach($exact in 0,1){
                if($check -cnotcontains "hits 6D61726B6572 $exact 12,8,6,4,2"){
                    throw "Unexpected marker results $route encrypted=$encrypted mode=sync$suffix exact=$exact"
                }
            }
            Compare-SearchResult "suffix-create-$route" $created $base
            Compare-SearchResult "suffix-edit-$route" $edited $check
            $all=$base+$check
            if($reference){
                Compare-SearchResult "suffix-$encrypted$suffix-$route" $reference $all
            }else{
                $reference=$all
            }
        }
        if($sync){
            Compare-SearchResult "suffix-sync-$encrypted" $sync $reference
        }else{
            $sync=$reference
        }
        Write-Output "PASS WABI surrogate suffixes encrypted=$encrypted mode=sync$suffix 12 documents, 24 queries before and after updates A-D"
    }
}
foreach($encrypted in 'false','true'){
    $baseline=$null
    foreach($suffix in '','-later'){
        foreach($route in 'NNN','NNR','NRN','RNR','RRN'){
            $db="$folder/units-$encrypted$suffix-$route"
            $created=Invoke-SearchProbe $route[0] "units-create$suffix" $db
            $base=Invoke-SearchProbe $route[1] "units-read" $db
            $edited=Invoke-SearchProbe $route[1] "units-edit$suffix" $db
            $check=Invoke-SearchProbe $route[2] "units-read" $db
            if($created.Count -ne 148 -or $edited.Count -ne 148){throw "Missing UTF-16 observations $route"}
            $case="units-$encrypted$suffix-$route"
            Compare-SearchResult "$case-create" $created $base
            Compare-SearchResult "$case-edit" $edited $check
            if($check -cnotcontains 'units 1 ' -or
                $check -cnotcontains 'units 2 ' -or $check -cnotcontains 'units 3 ' -or
                $check -cnotcontains 'match 60 22,28,24,20,18,16,12,10,9,8,6,4' -or
                $check -cnotcontains 'match 80 32,31,27,20,8,7,6' -or
                $check -cnotcontains 'match 84 27,20,8,7,6' -or
                $check -cnotcontains 'match 0 27,20,8,7,6'){
                throw "Unexpected UTF-16 removal or marker result $case"
            }
            $all=$base+$check
            if($baseline){
                Compare-SearchResult $case $baseline $all
            }else{
                $baseline=$all
            }
        }
        Write-Output "PASS WABI raw UTF-16 encrypted=$encrypted mode=sync$suffix 32 documents, 116 queries before and after updates A-D"
    }
}
if($SuffixOnly){return}
Test-TextWriters
Test-CultureNames
$encrypted='false'
foreach($culture in 'inv','en-US','ru-RU','de-DE','lt-LT','el-GR','tr-TR','az-Latn-AZ'){
    $net=Invoke-SearchProbe N "case-map-$culture" $folder
    $rust=Invoke-SearchProbe R "case-map-$culture" $folder
    Compare-SearchResult "case-map-$culture" $net $rust
    $changed=if($culture -eq 'inv'){1432}else{1433}
    if($net.Count -ne $changed){throw "Unexpected casing table size $culture"}
}
Write-Output 'PASS all 1112064 Unicode scalars in eight cultures'
foreach($culture in 'inv','en-US','tr-TR'){
    $reference=$null
    foreach($case in 'NNN','NNR','NRN','RNR','RRN'){
        $db="$folder/casing-$culture-$case"
        $data=@(Invoke-SearchProbe $case[0] "case-create-$culture" $db
            Invoke-SearchProbe $case[1] "case-read-$culture" $db
            Invoke-SearchProbe $case[1] "case-extend-$culture" $db
            Invoke-SearchProbe $case[2] "case-read-$culture" $db)
        if($data.Count -ne 224){throw "Incomplete culture observations $culture $($data.Count)"}
        if(!$reference){
            Compare-SearchResult "culture-base-$culture" $data[0..55] $data[56..111]
            Compare-SearchResult "culture-extended-$culture" $data[112..167] $data[168..223]
            $reference=$data
        }else{
            Compare-SearchResult "culture-$culture-$case" $reference $data
        }
    }
    Write-Output "PASS WABI and DataAsTree A-D culture=$culture"
}
$net=Invoke-SearchProbe N crypto $folder
$rust=Invoke-SearchProbe R crypto $folder
Compare-SearchResult 'wabi-crypto' $net $rust
if($net.Count -ne 18){throw 'Incomplete WABI crypto observations'}
foreach($name in 'wabi_cases','query_blocks','text_writes'){
    if($LinuxFolder){
        $textPrefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
        $textTool="$folder/$name"
    }else{
        $textPrefix=@()
        $textTool="$folder/$name.exe"
        rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps "tools/$name.rs" -o $textTool
        if($LASTEXITCODE){throw "$name test build failed"}
    }
    $probeReference=if($name -eq 'query_blocks'){$queryOracle}else{$oracle}
    $historyArgs=@()
    if($WithHistory -and $name -eq 'text_writes'){$historyArgs=@('--history')}
    python -B "tools/$name.py" @historyArgs $probeReference $textTool @textPrefix
    if($LASTEXITCODE){throw "$name results differ in $folder"}
}
Write-Output 'PASS WABI bytes and hex for 18 cases'
Test-TextRollback
# Verify overlapping jobs and ranges with out-of-order document IDs on 1.149.
$queries=113
$beforeCount=$queries+12
$afterCount=$queries+13
$afterStart=2*$beforeCount
$lastStart=$afterStart+$afterCount
$expectedCount=$lastStart+$afterCount
foreach($encrypted in 'false','true'){
    $reference=Invoke-SearchProbe N notify "$folder/notify-$encrypted-net"
    $observed=Invoke-SearchProbe R notify "$folder/notify-$encrypted-rust"
    Compare-SearchResult "notifications-$encrypted" $reference $observed
    if($observed.Count -ne 3 -or $observed[2] -cne "indexed=02"){throw 'Unexpected deferred notifications'}
    Write-Output "PASS WABI notifications and rollback encrypted=$encrypted"
    foreach($kind in 'later','sync'){
        foreach($writer in 'N','R'){
            foreach($worker in 'N','R'){
                $db="$folder/overlap-$kind-$encrypted-$writer-$worker"
                Invoke-SearchProbe $writer "queue-overlap-$kind" $db
                $hits=Invoke-SearchProbe $worker overlap-read $db
                $expected=@("older=0","latest=1","other=9")
                Compare-SearchResult "overlap-$kind-$encrypted-$writer-$worker" $expected $hits
                $reader=if($worker -eq 'N'){'R'}else{'N'}
                $again=Invoke-SearchProbe $reader overlap-read $db
                Compare-SearchResult "overlap-reopen-$kind-$encrypted-$writer-$worker" $expected $again
            }
        }
        Write-Output "PASS WABI overlap $kind encrypted=$encrypted, all 1.149 and Rust routes preserve the last update"
    }
    $summary=@{}
    foreach($case in 'NNR','NRN','RNR','RRN'){
        $db="$folder/search-$encrypted-$case"
        $data=@(Invoke-SearchProbe $case[0] create $db
            Invoke-SearchProbe $case[1] extend $db
            Invoke-SearchProbe $case[2] verify $db)
        if($data.Count -ne $expectedCount){throw "Unexpected number of search observations $($data.Count)"}
        $summary[$case]=$data
    }
    foreach($case in 'NRN','RNR','RRN'){
        Compare-SearchResult "search-$encrypted-$case" $summary['NNR'] $summary[$case]
    }
    Compare-SearchResult "search-$encrypted-base" $summary['NNR'][0..($beforeCount-1)] $summary['NNR'][$beforeCount..($afterStart-1)]
    Compare-SearchResult "search-$encrypted-after" $summary['NNR'][$afterStart..($lastStart-1)] $summary['NNR'][$lastStart..($expectedCount-1)]
    Write-Output "PASS WABI encrypted=$encrypted, four exchanges, $queries queries before and after updates"
    foreach($case in 'NRN','RNR','RRN'){
        $db="$folder/clr-$encrypted-$case"
        $data=@(Invoke-SearchProbe $case[0] create $db -Clr
            Invoke-SearchProbe $case[1] extend $db -Clr
            Invoke-SearchProbe $case[2] verify $db)
        Compare-SearchResult "clr-$encrypted-$case" $summary['NNR'] $data
    }
    Write-Output "PASS WABI CLR writes encrypted=$encrypted, .NET control and three cross-engine routes"
    foreach($variant in 'regular','clr'){
        foreach($case in 'NNR','NRN','RNR','RRN') {
            if($variant -eq 'clr' -and $case -eq 'NNR'){continue}
            $db="$folder/deferred-$variant-$encrypted-$case"
            Invoke-SearchProbe $case[0] queue-create $db -Clr:($variant -eq 'clr')
            $first=Invoke-SearchProbe $case[1] drain-base $db
            Compare-SearchResult "deferred-base-$encrypted-$case" $summary['NNR'][0..($beforeCount-1)] $first
            Invoke-SearchProbe $case[1] queue-extend $db -Clr:($variant -eq 'clr')
            $second=Invoke-SearchProbe $case[2] drain-final $db
            Compare-SearchResult "deferred-final-$encrypted-$case" $summary['NNR'][$afterStart..($lastStart-1)] $second
            $last=Invoke-SearchProbe $case[0] verify $db
            Compare-SearchResult "deferred-reopen-$encrypted-$case" $second $last
        }
    }
    Write-Output "PASS deferred WABI encrypted=$encrypted, fourteen queued process exits and seven reopen checks"
    # Use one reader for all paths. The NNR files were created and
    # modified by the reference engine. Timestamps and node addresses
    # are deliberately outside the comparison.
    $layout=@(Invoke-SearchProbe R layout "$folder/search-$encrypted-NNR")
    if($layout.Count -ne 47){throw "Unexpected WABI layout row count $($layout.Count)"}
    foreach($kind in 'search','clr','deferred-regular','deferred-clr'){
        foreach($case in 'NNR','NRN','RNR','RRN'){
            if($case -eq 'NNR' -and $kind -ne 'deferred-regular'){continue}
            $db="$folder/$kind-$encrypted-$case"
            $rows=@(Invoke-SearchProbe R layout $db)
            Compare-SearchResult "layout-$kind-$encrypted-$case" $layout $rows
        }
    }
    Write-Output "PASS WABI raw layout encrypted=$encrypted, 47 rows on 14 reopened databases"
    # Recreate the files found after a document commit without the
    # corresponding queue entry. Actual process interruption runs on Windows.
    $source="$folder/pending-source-$encrypted"
    $copy="$folder/pending-copy-$encrypted"
    Invoke-SearchProbe N queue-create $source
    New-Item -ItemType Directory -Path $copy|Out-Null
    Get-ChildItem -LiteralPath $source -File | Where-Object Name -NotLike '_DBreezeTextIndexer*' | Copy-Item -Destination $copy
    $pending=Invoke-SearchProbe R recover-pending $copy
    if($pending -cne "recovered 6"){throw "Wrong pending count $pending"}
    foreach($reader in 'R','N'){
        $checked=Invoke-SearchProbe $reader drain-base $copy
        Compare-SearchResult "detached-$reader-$encrypted" $summary['NNR'][0..($beforeCount-1)] $checked
    }
    Write-Output "PASS WABI detached queue copy encrypted=$encrypted checked by both engines"
}
$encrypted='false'
$empty=Invoke-SearchProbe N migrate-empty "$folder/empty-net"
$emptyRust=Invoke-SearchProbe R migrate-empty "$folder/empty-rust"
Compare-SearchResult 'empty-migration' $empty $emptyRust
foreach($mode in 'migrate','migrate-pending'){
    $expected=@()
    foreach($case in 'NNN','NNR','NRN','RNR','RRN'){
        $db="$folder/$mode-$case"
        $original=Invoke-SearchProbe $case[0] create $db
        Invoke-SearchProbe $case[1] $mode $db
        $result=Invoke-SearchProbe $case[2] edit-migrated $db
        if($original.Count -ne $beforeCount -or $result.Count -ne (3*$beforeCount)){throw 'Wrong migration observation count'}
        if($mode -eq 'migrate'){
            # A limit on matched words truncates a different sort order
            # after encryption. Compare every result with the encrypted
            # .NET control below. Require all untruncated queries and
            # source rows to remain equal to the plaintext baseline.
            $changed=for($i=0;$i -lt $beforeCount;$i++){
                if($original[$i] -cne $result[$i]){$i}
            }
            if(($changed -join ',') -cne '21,22,23'){throw "Unexpected changes after migration $case"}
            foreach($i in $changed){
                if($original[$i] -cnotmatch '^base limit[123] .* 1$' -or
                    $result[$i] -cnotmatch '^base limit[123] .* 1$'){throw "Unexpected noisy flag $case"}
            }
            $source=$result[$afterStart..($result.Count-1)] | ForEach-Object {$_ -creplace '^original ','base '}
            Compare-SearchResult "$case-source" $original $source
        }elseif($result[3] -ceq $original[3]){
            throw 'Pending searchable text did not affect the encrypted index'
        }
        if($case -eq 'NNN'){$expected=$result}
        else{Compare-SearchResult "$case-$mode" $expected $result}
        $check=Invoke-SearchProbe $case[1] check-migrated $db
        Compare-SearchResult "$case-$mode-reopen" $result[$beforeCount..($result.Count-1)] $check
    }
    Write-Output "PASS WABI $mode, four exchanges, source and destination queries, update and reopen"
    foreach($action in 'layout','layout-migrated'){
        $layout=@(Invoke-SearchProbe R $action "$folder/$mode-NNN")
        $count=if($mode -eq 'migrate'){51}elseif($action -eq 'layout'){52}else{45}
        if($layout.Count -ne $count){throw "Unexpected $mode $action rows $($layout.Count)"}
        foreach($case in 'NNR','NRN','RNR','RRN'){
            $rows=@(Invoke-SearchProbe R $action "$folder/$mode-$case")
            Compare-SearchResult "$mode-$action-$case" $layout $rows
        }
        Write-Output "PASS WABI $mode $action, $count rows on five reopened databases"
    }
}
if(!$LinuxFolder){
    $encrypted='false'
    & ./tools/wabi-recovery.ps1 -UseExistingHooks:$UseExistingHooks
    $oldCrash=$env:DBREEZE_CRASH_AT
    try {
        foreach($encrypted in 'false','true'){
            foreach($action in 'create','extend'){
                $control="$folder/pending-control-$action-$encrypted"
                $base=Invoke-SearchProbe N create $control
                $expected=$base
                if($action -eq 'extend'){
                    $null=Invoke-SearchProbe N extend $control
                    $expected=Invoke-SearchProbe N verify $control
                }
                foreach($writer in 'N','R'){
                    $db="$folder/pending-$action-$encrypted-$writer"
                    # The former two-commit gap is no longer reachable in 1.144.
                    # Reconstruct the legacy state on a new copy, retaining
                    # the original queue so it cannot be consumed by mistake.
                    $source="$db-source"
                    if($action -eq 'extend'){$null=Invoke-SearchProbe N create $source}
                    Invoke-SearchProbe $writer "queue-$action" $source
                    New-Item -ItemType Directory -Path $db | Out-Null
                    Get-ChildItem -LiteralPath $source -File | Where-Object Name -NotLike '_DBreezeTextIndexer*' | Copy-Item -Destination $db
                    $mode=if($action -eq 'create'){'drain-base'}else{'drain-final'}
                    $net=Invoke-SearchProbe N $mode $db
                    $rust=Invoke-SearchProbe R $mode $db
                    Compare-SearchResult "pending-before-$writer-$action-$encrypted" $net $rust
                    if(($net -join "`n") -ceq ($expected -join "`n")){throw 'Missing unindexed changes'}
                    # Interrupt recovery itself after syncing the table, before
                    # clearing its undo marker. Alternate the first opener.
                    $env:DBREEZE_CRASH_AT='data'
                    & "$folder/search.exe" recover-pending $db $encrypted
                    $exit=$LASTEXITCODE
                    $env:DBREEZE_CRASH_AT=$oldCrash
                    if($exit -ne 86){throw "Missing recovery crash $action $writer"}
                    $first=if($writer -eq 'N'){'R'}else{'N'}
                    $rollback=Invoke-SearchProbe $first $mode $db
                    Compare-SearchResult "pending-rollback-$writer-$action-$encrypted" $net $rollback
                    $n=if($action -eq 'create'){6}else{5}
                    $count=Invoke-SearchProbe R recover-pending $db
                    if($count -cne "recovered $n"){throw "Wrong pending count $count"}
                    foreach($reader in 'N','R'){
                        $actual=Invoke-SearchProbe $reader $mode $db
                        Compare-SearchResult "pending-$writer-$reader-$action-$encrypted" $expected $actual
                    }
                    Write-Output "PASS WABI legacy missing queue $writer $action encrypted=$encrypted recovery interrupted, recovered $n documents"
                }
            }
        }
    } finally {
        $env:DBREEZE_CRASH_AT=$oldCrash
    }
    Test-QueueReplay
}
