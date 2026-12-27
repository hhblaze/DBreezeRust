param([string]$LinuxFolder,[string[]]$Loader,[switch]$RepeatedOnly,[switch]$ParallelRepeatsOnly,[switch]$CyclesOnly,[switch]$ScheduleOnly,[switch]$BoundsOnly,[switch]$GraphsOnly,[switch]$WidthsOnly,[switch]$BatchesOnly,[switch]$RetriesOnly,[switch]$RemovalsOnly,[switch]$CountsOnly,[switch]$NeighborsOnly,[switch]$DraftsOnly,[switch]$DraftClearOnly,[switch]$TransferOnly)
if($TransferOnly -and $PSBoundParameters.Count -ne 1){throw 'Use -TransferOnly separately on Windows.'}
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& "$PSScriptRoot/dotnet-env.ps1"
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Build-VectorMembers([string]$Executable) {
    rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/vector_members.rs -o $Executable
    if($LASTEXITCODE){throw 'Vector member build failed'}
}
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/vector/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    if($TransferOnly){
        & ./tools/build-probes.ps1 -Reference 1.149
        $oracle='.artifacts/probes-1.149/bin/Probes/release/Probes.dll'
    }else{
        & ./tools/build-oracle.ps1
    }
    . ./tools/rust-deps.ps1
    $deps = Get-DBreezeRustDependencies
    if($DraftsOnly -or $DraftClearOnly -or $TransferOnly){
        Build-VectorMembers "$folder/vector_members.exe"
        & ./tools/vector-counts.ps1 $folder $oracle -DraftsOnly:$DraftsOnly -DraftClearOnly:$DraftClearOnly -TransferOnly:$TransferOnly
        return
    }
    if($NeighborsOnly){
        & ./tools/vector-neighbors.ps1 $folder $oracle
        return
    }
    if($CountsOnly){
        Build-VectorMembers "$folder/vector_members.exe"
        & ./tools/vector-counts.ps1 $folder $oracle
        return
    }
    if($BoundsOnly){
        Build-VectorMembers "$folder/vector_members.exe"
        python -B tools/vector_members.py --bounds $oracle "$folder/vector_members.exe"
        if($LASTEXITCODE){throw "Vector settings differ in $folder"}
        return
    }
    if($ScheduleOnly){
        Build-VectorMembers "$folder/vector_members.exe"
        python -B tools/vector_members.py --schedule $oracle "$folder/vector_members.exe"
        if($LASTEXITCODE){throw "Vector worker visibility differs in $folder"}
        return
    }
    if($BatchesOnly -or $RetriesOnly -or $RemovalsOnly){
        Build-VectorMembers "$folder/vector_members.exe"
    }elseif($WidthsOnly){
        Build-VectorMembers "$folder/vector_members.exe"
        python -B tools/vector_members.py --widths $oracle "$folder/vector_members.exe"
        if($LASTEXITCODE){throw "Vector widths differ in $folder"}
        return
    }else{
        rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/vector.rs -o "$folder/vector.exe"
        if($LASTEXITCODE){throw 'Vector test build failed'}
    }
}
if($BatchesOnly -or $RetriesOnly -or $RemovalsOnly){
    $runner = @("$folder/vector_members.exe")
    if($LinuxFolder){
        $runner = @("$folder/vector_members","wsl.exe","-d","Ubuntu-24.04","--exec") + $Loader
    }
    $parts = @()
    if($RemovalsOnly){$parts += 'marks'}
    if($RetriesOnly){$parts += 'retries'}
    if($BatchesOnly){$parts += 'batches'}
    foreach($part in $parts){
        python -B tools/vector_members.py "--$part" "$folder/vector-$part.json" $oracle @runner
        if($LASTEXITCODE){throw "Vector $part differ in $folder"}
        Write-Output "Vector report $folder/vector-$part.json"
    }
    return
}
if($WidthsOnly){
    python -B tools/vector_members.py --widths $oracle "$folder/vector_members" wsl.exe -d Ubuntu-24.04 --exec @Loader
    if($LASTEXITCODE){throw "Vector widths differ in $folder"}
    return
}
if($CyclesOnly -or !($LinuxFolder -or $GraphsOnly -or $RepeatedOnly -or $ParallelRepeatsOnly)){
    if($LinuxFolder){throw 'Vector cycles currently require a Windows executable'}
    python -B tools/vector_cycles.py $folder $oracle
    if($LASTEXITCODE){throw 'Vector rollback comparison failed'}
    if($CyclesOnly){return}
}
function Invoke-VectorProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle vector $Action $Path $heuristic
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/vector" $Action $Path $heuristic
    }else{
        & "$folder/vector.exe" $Action $Path $heuristic
    }
    if($LASTEXITCODE){throw "Vector test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-VectorResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        for($n=0;$n -lt [Math]::Min($Expected.Count,$Actual.Count);$n++){
            if($Expected[$n] -cne $Actual[$n]){
                throw "Vector mismatch $TestName in $folder at $n expected $($Expected[$n]) actual $($Actual[$n])"
            }
        }
        throw "Vector row count mismatch $TestName in $folder"
    }
}
$heuristic='false'
if(!$GraphsOnly){
$parallelReference=@{}
foreach($route in 'NNN','RRR','NRN','RNR','RRN','NNR'){
    $i=0
    foreach($operation in 'create','edit','read'){
        $lines=@(Invoke-VectorProbe $route[$i] "parallel-$operation" "$folder/parallel-$route")
        if($route -eq 'NNN'){
            if($lines.Count -ne 6){throw 'Missing HNSW worker cases'}
            $j=0
            foreach($workers in 2,3,4){
                foreach($replace in 0,1){
                    $deleted=[int]($operation -ne 'create')
                    $present=1-$deleted*(1-$replace)
                    $rows=@(7 | Where-Object {$present})
                    $hits=@()
                    for($k=0;$k -lt $workers*4;$k++){
                        if(($k % 4) -ne 0){
                            $rows+=100+$k
                            $hits+="$($k+100)/3F800000"
                        }
                    }
                    $distance=if($deleted -and $replace){'40000000'}else{'00000000'}
                    if($present){$hits+="7/$distance"}
                    $expected="w$workers$replace $($workers*3+$present) $deleted $($rows -join ',') $($hits -join ',')"
                    if($lines[$j++] -cne $expected){throw "Unexpected repeated ID $operation $expected"}
                }
            }
            $parallelReference[$operation]=$lines
        }else{
            Compare-VectorResult "parallel-$route-$operation" $parallelReference[$operation] $lines
        }
        Write-Output "PASS parallel IDs $route $operation $($lines.Count)"
        $i++
    }
}
# The last occurrence of ID 7 wins before distribution to workers.
$axes='0000803F00000000','000000000000803F','000080BF00000000','00000000000080BF'
$distanceBits='00000000','3F800000','40000000','3F800000'
foreach($route in 'NR','RN','NN','RR'){
    $path="$folder/distinct-$route"
    $initial=@{}
    $i=0
    foreach($operation in 'create','edit'){
        $writer=@(Invoke-VectorProbe $route[$i] "parallel-distinct-$operation" $path)
        if($writer.Count -ne 12){throw "Missing distinct coordinates $route $operation"}
        foreach($reader in 'N','R'){
            $actual=@(Invoke-VectorProbe $reader 'parallel-distinct-read' $path)
            Compare-VectorResult "distinct-$route-$operation-$reader" $writer $actual
        }
        $j=0
        foreach($workers in 2,3,4){
            foreach($replace in 0,1){
                $name="w$workers$replace"
                $coords=$writer[$j++] -split ' '
                $fields=$writer[$j++] -split ' '
                $lane=[array]::IndexOf($axes,$coords[2])
                if($coords[0] -cne $name -or $coords[1] -cne 'coords' -or $fields[0] -cne $name){
                    throw "Missing table $name"
                }
                if(!$i){
                    if($lane -ne ($workers-1)){throw "Expected coordinates of the last occurrence in $name"}
                    $initial[$name]=$lane
                }elseif($lane -ne $(if($replace){2}else{$initial[$name]})){
                    throw "Unexpected coordinate after edit $name"
                }
                $bits=$distanceBits[$lane]
                $expected=$parallelReference[$operation][$j/2-1] -replace '(?<![0-9])7/[0-9A-F]{8}(?=,|$)',"7/$bits"
                if($writer[$j-1] -cne $expected){throw "Unexpected hits $route $operation $name $expected"}
            }
        }
        Write-Output "PASS distinct IDs $route $operation $($initial.Values -join ',')"
        $i++
    }
}
if($ParallelRepeatsOnly){return}
$limits=@(dotnet $oracle vector-repeated)
if($LASTEXITCODE -or $limits.Count -ne 8){throw 'Repeated ID batch limits failed'}
Write-Output 'PASS last ID wins in both precisions for 2, 3, 1000 and 1001 inputs'
$reference=@{}
foreach($route in 'NNN','NRN','RNR','RRN','NNR'){
    $i=0
    foreach($operation in 'create','edit','read'){
        $lines=@(Invoke-VectorProbe $route[$i] "repeat-$operation" "$folder/repeated-$route")
        if($route -eq 'NNN'){
            $size=switch($operation){'create'{357};'edit'{527};'read'{476}}
            if($lines.Count -ne $size){throw "Missing HNSW $operation observations"}
            $reference[$operation]=$lines
        }else{
            Compare-VectorResult "repeated-$route-$operation" $reference[$operation] $lines
        }
        Write-Output "PASS repeated IDs $route $operation $($lines.Count)"
        $i++
    }
}
if($RepeatedOnly){return}
}
foreach($heuristic in 'false','true'){
    if($heuristic -eq 'true'){
        $initial=Invoke-VectorProbe N initial "$folder/vector-first-N"
        if($initial.Count -ne 1674){throw 'Missing first bucket records'}
        Compare-VectorResult 'first-heuristic' $initial (Invoke-VectorProbe R initial "$folder/vector-first-R")
        Write-Output 'PASS heuristic neighbor selection in the first HNSW bucket'
    }else{
        $wide=Invoke-VectorProbe N wide "$folder/vector-wide-N"
        $actualWide=Invoke-VectorProbe R wide "$folder/vector-wide-R"
        if($wide.Count -ne 1674){throw 'Missing wide vector rows'}
        Compare-VectorResult wide $wide $actualWide
        Write-Output 'PASS 16-component f32 and 8-component f64 records and distances'
    }
    foreach($case in 'NNR','NRN','RNR','RRN'){
        $db="$folder/vector-$heuristic-$case"
        $base=Invoke-VectorProbe $case[0] create $db
        $undo=Invoke-VectorProbe $case[1] rollback $db
        $edits=Invoke-VectorProbe $case[1] extend $db
        $final=Invoke-VectorProbe $case[2] verify $db
        $created=if($heuristic -eq 'true'){1682}else{1674}
        $extended=if($heuristic -eq 'true'){1918}else{1908}
        if($base.Count -ne $created -or $final.Count -ne $extended -or $edits.Count -ne $extended){throw "Missing vector rows $($base.Count) $($edits.Count) $($final.Count)"}
        if($case -eq 'NNR'){$before=$base; $after=$edits}
        Compare-VectorResult "$case-$heuristic-create" $before $base
        Compare-VectorResult "$case-$heuristic-rollback" $before $undo
        Compare-VectorResult "$case-$heuristic-extend" $after $edits
        Compare-VectorResult "$case-$heuristic-verify" $after $final
    }
    Write-Output "PASS HNSW f32 and f64 heuristic=$heuristic, four exchanges, records and 128 queries before and after updates"
}

# New graph numbers are allocated by worker arrival. Use the complete
# first serialized node as a stable group key in this fixed fixture.
function Get-CanonicalNodes([string[]]$Records,[int]$Graphs) {
    $labels=@{}
    foreach($line in $Records){
        if($line -cmatch '^e([fd]) 02([0-9A-F]{8})80000000 ([0-9A-F]+)$'){
            $labels[$Matches[1]+$Matches[2]]=$Matches[3]
        }
    }
    foreach($kind in 'f','d'){
        $group=@($labels.Keys|Where-Object {$_.StartsWith($kind)})
        if($group.Count -ne $Graphs -or @($group|ForEach-Object {$labels[$_]}|Sort-Object -Unique).Count -ne $Graphs){throw 'Ambiguous graph IDs'}
        $id=0
        foreach($key in ($group|Sort-Object {$labels[$_]})){
            $labels[$key]=$id++
        }
    }
    $result=foreach($line in $Records){
        if($line -cnotmatch '^e([fd]) (02|03|04)([0-9A-F]+) ([0-9A-F]+)$'){throw "Unexpected external graph record $line"}
        $kind,$prefix,$k,$v=$Matches[1],$Matches[2],$Matches[3],$Matches[4]
        $address=if($prefix -eq '04'){$v}else{$k}
        $bucket=$address.Substring(0,8)
        $index=$labels[$kind+$bucket]
        $number=[Convert]::ToUInt32($bucket,16)-2147483648
        if($null -eq $index -or $number -lt 0 -or $number -ge $Graphs){throw "Wrong bucket $bucket"}
        switch($prefix){
            '02' {"$kind 02 $index $($k.Substring(8)) $v"}
            '03' {
                if($k.Length -ne 8 -or [Convert]::ToByte($v.Substring(0,2),16) -ne 2*$number){throw "Wrong metadata $line"}
                "$kind 03 $index $($v.Substring(2))"
            }
            '04' {"$kind 04 $k $index $($v.Substring(8))"}
        }
    }
    $result|Sort-Object
}
function Test-ExternalGraphs {
    $heuristic='false'
    $edge=Invoke-VectorProbe N ext-edge "$folder/ext-edge-net"
    if($edge.Count -ne 28 -or $edge[0] -cne 'unavailable 1 1' -or $edge[1] -cne 'separate 2 2'){throw 'Incomplete loader cases'}
    Compare-VectorResult 'ext-edge' $edge (Invoke-VectorProbe R ext-edge "$folder/ext-edge-rust")
    Write-Output 'PASS changes to external coordinates, missing payload, duplicate IDs and loader reset'
    foreach($writer in 'N','R'){
        $db="$folder/ext-bounds-$writer"
        Invoke-VectorProbe $writer ext-bounds-write $db
        foreach($reader in 'N','R'){
            $expected=foreach($id in [long]::MinValue,-1,0,4294967294,4294967295,4294967296,[long]::MaxValue){
                foreach($kind in 'f','d'){
                    foreach($position in 0,1){
                        $name="x$kind${id}p$position"
                        "$name 2 ok"
                    }
                }
            }
            Compare-VectorResult "ext-bounds-$writer$reader" $expected (Invoke-VectorProbe $reader ext-bounds-read $db)
        }
    }
    Write-Output 'PASS external IDs including 4294967295, both readers inspect 28 tables per writer'
    foreach($heuristic in 'false','true'){
        $multi=$heuristic -eq 'true'
        if($multi -and [Environment]::ProcessorCount -lt 3){
            Write-Output 'SKIP multi-worker fixture requires at least three CPUs'
            continue
        }
        $workers=if($multi){3}else{1}
        $buckets=if($multi){6}else{1}
        foreach($case in 'NNR','NRN','RNR','RRN'){
            $db="$folder/ext-graph-$workers-$case"
            Invoke-VectorProbe $case[0] ext-seed $db
            $base=Invoke-VectorProbe $case[2] ext-before $db
            $nodes=Invoke-VectorProbe $case[0] ext-raw $db
            if($base.Count -ne 58 -or $nodes.Count -ne (264+2*$workers)){throw 'Missing external vectors'}
            $initial=Get-CanonicalNodes $nodes $workers
            if($case -eq 'NNR'){$before=$base;$start=$initial}
            Compare-VectorResult "$workers-$case-start" $start $initial
            Compare-VectorResult "$workers-$case-before" $before $base
            Invoke-VectorProbe $case[1] ext-undo $db
            Compare-VectorResult "$workers-$case-rollback" $nodes (Invoke-VectorProbe $case[2] ext-raw $db)
            Invoke-VectorProbe $case[1] ext-edit $db
            $observed=Invoke-VectorProbe $case[2] ext-after $db
            $graph=Invoke-VectorProbe $case[1] ext-raw $db
            if($observed.Count -ne 58 -or $graph.Count -ne (332+2*$buckets)){throw 'Missing external updates'}
            $edited=Get-CanonicalNodes $graph $buckets
            if($case -eq 'NNR'){$after=$observed;$end=$edited}
            Compare-VectorResult "$workers-$case-after" $after $observed
            Compare-VectorResult "$workers-$case-nodes" $end $edited
        }
        foreach($writer in 'N','R'){
            $db="$folder/ext-alternate-$workers-$writer"
            Invoke-VectorProbe $writer ext-alternate $db
            $different=Invoke-VectorProbe $writer ext-raw $db
            Compare-VectorResult "$workers-$writer-alternate" $start (Get-CanonicalNodes $different $workers)
        }
        Write-Output "PASS external f32 and f64, workers=$workers, $buckets final graphs per table, four exchanges, rollback, rebinding, deletion and callback precedence"
    }
}
function Test-WorkerChanges {
    if([Environment]::ProcessorCount -lt 3){
        Write-Output 'SKIP worker change fixture requires three logical CPUs'
        return
    }
    foreach($heuristic in 'false','true'){
        $initial=if($heuristic -eq 'true'){3}else{1}
        $next=4-$initial
        foreach($case in 'NNR','NRN','RNR','RRN'){
            $name="workers-$initial-$case"
            $db="$folder/$name"
            Invoke-VectorProbe $case[0] ext-switch-seed $db
            $base=Invoke-VectorProbe $case[2] ext-switch-before $db
            $nodes=Invoke-VectorProbe $case[0] ext-raw $db
            if($base.Count -ne 58 -or $nodes.Count -ne (264+2*$initial)){throw 'Missing switch seed'}
            $start=Get-CanonicalNodes $nodes $initial
            Invoke-VectorProbe $case[1] ext-switch-undo $db
            Compare-VectorResult "$name-rollback" $nodes (Invoke-VectorProbe $case[2] ext-raw $db)
            Invoke-VectorProbe $case[1] ext-switch-edit $db
            $after=Invoke-VectorProbe $case[2] ext-switch-after $db
            $rows=Invoke-VectorProbe $case[1] ext-raw $db
            if($after.Count -ne 58 -or $rows.Count -ne 340){throw "Missing switch update $($rows.Count)"}
            $end=Get-CanonicalNodes $rows 4
            if($case -eq 'NNR'){
                $expectedBase=$base
                $expectedAfter=$after
                $expectedStart=$start
                $expectedEnd=$end
            }
            Compare-VectorResult "$name-before" $expectedBase $base
            Compare-VectorResult "$name-after" $expectedAfter $after
            Compare-VectorResult "$name-seed" $expectedStart $start
            Compare-VectorResult "$name-update" $expectedEnd $end
        }
        Write-Output "PASS external f32 and f64, workers $initial to $next and back to $initial, rollback and four exchanges"
    }
}
Test-ExternalGraphs
Test-WorkerChanges
function Test-QuantizationChanges {
    $heuristic='false'
    $expected=@{}
    foreach($case in 'NNR','NRN','RNR','RRN'){
        $db="$folder/modes-$case"
        foreach($stage in 'seed','edit','undo','reset'){
            $writer=if($stage -eq 'seed'){$case[0]}else{$case[1]}
            Invoke-VectorProbe $writer "modes-$stage" $db
            $reader=if($stage -eq 'seed'){$case[1]}else{$case[2]}
            $observed=Invoke-VectorProbe $reader modes-read $db
            $count=switch($stage){'seed'{138};'reset'{168};default{167}}
            if($observed.Count -ne $count){throw "Missing mixed mode records $stage"}
            $payload=@($observed | Where-Object {$_ -cmatch '^history 0[567]8000000000000007 '})
            $prefix=if($stage -in 'edit','undo'){'07'}else{'05'}
            if($payload.Count -ne 1 -or !$payload[0].StartsWith("history $prefix")){
                throw "Unexpected active coordinate format after $stage in $case"
            }
            $reference=if($stage -eq 'undo'){'edit'}else{$stage}
            if($case -eq 'NNR' -and $stage -ne 'undo'){
                $expected[$reference]=Invoke-VectorProbe N modes-read $db
            }
            Compare-VectorResult "$case-$stage-modes" $expected[$reference] $observed
        }
    }
    Write-Output 'PASS TurboQuant width changes 1 through 8 plus InnerProduct 9, fallback, seed and mode changes in four exchanges'
}
Test-QuantizationChanges
if($LinuxFolder){
    $prefix=@('wsl.exe','-d','Ubuntu-24.04','--exec')+$Loader
    $members="$folder/vector_members"
}else{
    $prefix=@()
    $members="$folder/vector_members.exe"
    Build-VectorMembers $members
}
if(!$GraphsOnly){
    python -B tools/vector_members.py --report "$folder/vector-members.json" $oracle $members @prefix
    if($LASTEXITCODE){throw "Vector member observations differ in $folder"}
}
function Invoke-VectorReopen([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle vector-persist $Action $Path
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader $members $Action $Path
    }else{
        & $members $Action $Path
    }
    if($LASTEXITCODE){throw "Vector reopen failed $Engine $Action $Path"}
}
$expected='0 1/0 [1] [1]','1 2/1 [1,2] [2,1]','2 2/0 [1,2] [1,2]','3 2/0 [1,2] [1,2]',
    '4 1/1 [1] [1]','5 2/0 [1,2] [1,2]','6 3/0 [1,2,3] [1,2,3]','7 2/0 [1,2] [1,2]','8 2/1 [1,2] [1,2]'
$expectedPayload=@()
foreach($route in 'NNN','NRN','RNR','RRN','NNR'){
    $db="$folder/payload-$route"
    $payload=@(foreach($step in 0..2){
        Invoke-VectorReopen $route[$step] "payload-$step" $db
    })
    if($payload.Count -ne 108){throw "Missing coordinate rows for $route"}
    if($route -eq 'NNN'){$expectedPayload=$payload;continue}
    Compare-VectorResult "payload-$route" $expectedPayload $payload
    Write-Output "PASS $route HNSW coordinate keys, GZip bytes and active vector lengths after reopening"
}
foreach($writer in 'N','R'){
    $db="$folder/reuse-$writer"
    Invoke-VectorReopen $writer write $db
    Compare-VectorResult "reuse-$writer-rust" $expected (Invoke-VectorReopen R read $db)
    Compare-VectorResult "reuse-$writer-clr" $expected (Invoke-VectorReopen N read $db)
}
Write-Output 'PASS duplicate IDs and Commit after Rollback, nine graphs per writer, verified by both readers'
