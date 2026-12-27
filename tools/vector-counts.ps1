param([string]$Folder, [string]$Oracle, [switch]$DraftsOnly, [switch]$DraftClearOnly, [switch]$TransferOnly)
$ErrorActionPreference='Stop'
$probe="$Folder/vector_members.exe"
function Invoke-VectorCounts([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        if($TransferOnly){dotnet $Oracle --vector-transfer $Action $Path}
        else{dotnet $Oracle vector-counts $Action $Path}
    }else{
        & $probe "counts-$Action" $Path
    }
    if($LASTEXITCODE){throw "Vector counts failed $Engine $Action $Path"}
}
if($DraftClearOnly -or $TransferOnly){
    $prefix=if($TransferOnly){'transfer'}else{'draft-clear'}
    $label=if($TransferOnly){'HNSW transfers'}else{'V2-001 clears'}
    $expected=if($TransferOnly){48}else{28}
    $reference=$null
    Write-Output $Folder
    $routes=if($TransferOnly){'N','R','NR','RN'}else{'N','R'}
    foreach($route in $routes){
        $writer=$route[-1]
        $db=if($TransferOnly){"$Folder/transfer-$route"}else{"$Folder/clear-$route"}
        if($route.Length -gt 1){
            $names=@(Invoke-VectorCounts $route[0] transfer-init $db)
            if($names.Count -ne $expected -or ($names -join "`n") -cne (($reference | ForEach-Object {$_.Split(' ')[0]}) -join "`n")){
                throw "Unexpected initial graph names $route $Folder"
            }
            $live=@(Invoke-VectorCounts $writer transfer-change $db)
        }else{
            $live=@(Invoke-VectorCounts $writer "$prefix-write" $db)
        }
        $net=@(Invoke-VectorCounts N "$prefix-read" $db)
        $rust=@(Invoke-VectorCounts R "$prefix-read" $db)
        $live | Set-Content "$db-live.txt"
        $net | Set-Content "$db-net.txt"
        $rust | Set-Content "$db-rust.txt"
        if ($route -eq 'N') {$reference=$live}
        if($live.Count -ne $expected -or $net.Count -ne $expected -or $rust.Count -ne $expected){
            throw "Incomplete $label $route $Folder"
        }
        for($i=0;$i -lt $expected;$i++){
            if($live[$i] -cne $reference[$i] -or $net[$i] -cne $reference[$i] -or $rust[$i] -cne $reference[$i]){
                throw "$label differ at $i ($($reference[$i].Split(' ')[0])), route $route $Folder"
            }
        }
        if($TransferOnly){Write-Output "PASS $label $route $expected, live and reopened by both readers"}
        else{Write-Output "PASS V2-001 $writer 28 clears, live and reopened by both readers"}
    }
    return
}
foreach($mode in 'memory','disk','remote'){
    $prefix = if($mode -eq 'remote'){'remote='}else{''}
    $net=Invoke-VectorCounts N drafts $(if($mode -eq 'memory'){'memory'}else{"$prefix$Folder/drafts-$mode-n"})
    $rust=Invoke-VectorCounts R drafts $(if($mode -eq 'memory'){'memory'}else{"$prefix$Folder/drafts-$mode-r"})
    if($net.Count -ne 152 -or ($net -join "`n") -cne ($rust -join "`n")){
        $net | Set-Content "$Folder/drafts-$mode-net.txt"
        $rust | Set-Content "$Folder/drafts-$mode-rust.txt"
        throw "Vector drafts differ $mode $Folder"
    }
    Write-Output "PASS $mode 152 graph draft states in both precisions"
}
if($DraftsOnly){return}
dotnet $Oracle vector-count-contract "$Folder/reference"
if($LASTEXITCODE){throw 'Vector count or removal contract failed'}
foreach($mode in 'memory','disk','remote'){
    $prefix = if($mode -eq 'remote'){'remote='}else{''}
    $net=Invoke-VectorCounts N life $(if($mode -eq 'memory'){'memory'}else{"$prefix$Folder/life-$mode-n"})
    $rust=Invoke-VectorCounts R life $(if($mode -eq 'memory'){'memory'}else{"$prefix$Folder/life-$mode-r"})
    if($net.Count -ne 384 -or ($net -join "`n") -cne ($rust -join "`n")){throw "Vector counts differ $mode $Folder"}
    Write-Output "PASS $mode 384 graph lifetime states in both precisions"
}
$net=Invoke-VectorCounts N settings memory
$rust=Invoke-VectorCounts R settings memory
if($net.Count -ne 180 -or ($net -join "`n") -cne ($rust -join "`n")){
    $net | Set-Content "$Folder/settings-net.txt"
    $rust | Set-Content "$Folder/settings-rust.txt"
    throw "Vector settings differ in $Folder"
}
Write-Output 'PASS 180 size, mode, bit width and binding combinations'
$actions='seed','invalid','edit','read','source-seed','source-edit','source-read','input-seed','input-edit','input-read'
$counts=6,60,60,6,1,30,6,16,88,24
$expected=@{}
foreach($action in $actions) {
    $expected[$action]=Invoke-VectorCounts N $action "$Folder/original"
}
foreach($case in 'NRRN','RNNR','RRRN','NNNR'){
    # Each three-operation exchange uses the original creator, writer and reader.
    $engines=$case + ($case.Substring(0,1) + $case.Substring(2)) * 2
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $actual=@(Invoke-VectorCounts $engines[$i] $action "$Folder/db-$case")
        if($actual.Count -ne $counts[$i] -or ($expected[$action] -join "`n") -cne ($actual -join "`n")){
            $actual | Set-Content "$Folder/$case-$action-actual.txt"
            $expected[$action] | Set-Content "$Folder/$case-$action-net.txt"
            throw "Vector counts differ $case $action in $Folder"
        }
    }
    # For the same database even the parallel graphs must match byte for byte.
    $net=Invoke-VectorCounts N input-physical "$Folder/db-$case"
    $rust=Invoke-VectorCounts R input-physical "$Folder/db-$case"
    if($net.Count -ne 8 -or ($net -join "`n") -cne ($rust -join "`n")){throw "Physical graph rows differ $case $Folder"}
    Write-Output "PASS $case $(($counts | Measure-Object -Sum).Sum) states and 8 physical graphs"
}
