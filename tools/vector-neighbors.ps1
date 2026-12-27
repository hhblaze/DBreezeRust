param([string]$Folder, [string]$Oracle)
$ErrorActionPreference='Stop'
if (!$Folder -and !$Oracle) {
    & "$PSScriptRoot/vector.ps1" -NeighborsOnly
    return
}
if (!$Folder -or !$Oracle) { throw 'Supply both Folder and Oracle, or use vector.ps1 -NeighborsOnly.' }
$probe="$Folder/vector_neighbors.exe"
. "$PSScriptRoot/rust-deps.ps1"
$deps = Get-DBreezeRustDependencies
rustc --edition 2024 -O --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib @deps tools/vector_neighbors.rs -o $probe
if($LASTEXITCODE){throw 'Vector neighbor probe build failed'}
dotnet $Oracle vector-neighbor-contract "$Folder/reference"
if($LASTEXITCODE){throw 'NeighborTests failed'}

function Invoke-NeighborProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $Oracle vector-neighbors $Action $Path
    }else{
        & $probe $Action $Path
    }
    if($LASTEXITCODE){throw "Vector neighbor failure $Engine $Action $Path"}
}
$actions='seed','append','read'
$counts=5020,5224,5224
$expected=@{}
foreach($action in $actions){
    $expected[$action]=Invoke-NeighborProbe N $action "$Folder/original"
}
foreach($case in 'NRN','RNR','RRN','NNR'){
    for($i=0;$i -lt $actions.Count;$i++){
        $action=$actions[$i]
        $actual=Invoke-NeighborProbe $case[$i] $action "$Folder/db-$case"
        if($actual.Count -ne $counts[$i] -or ($expected[$action] -join "`n") -cne ($actual -join "`n")){
            $actual | Set-Content "$Folder/$case-$action-actual.txt"
            $expected[$action] | Set-Content "$Folder/$case-$action-net.txt"
            throw "HNSW neighbors differ $case $action in $Folder"
        }
    }
    Write-Output "PASS $case 16 HNSW tables, 5020 initial, 5224 appended and 5224 reopened rows and searches"
}
