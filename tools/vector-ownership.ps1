# V2-003. Both writers must produce valid graphs with distinct node addresses.
param([ValidateRange(1,256)][int]$Repetitions=24)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
$folder=".artifacts/vector-ownership/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $folder | Out-Null
Write-Output $folder
& ./tools/build-probes.ps1 -Reference 1.149
$probe='.artifacts/probes-1.149/bin/Probes/release/Probes.dll'
cargo build --locked --offline --lib
if($LASTEXITCODE){throw 'Rust build failed'}
$rust="$folder/vector_ownership.exe"
rustc --edition 2024 -D warnings --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/vector_ownership.rs -o $rust
if($LASTEXITCODE){throw 'Rust probe build failed'}

function Invoke-OwnershipCheck([string]$Engine,[string]$Step,[string]$Path) {
    if($Engine -eq 'N'){dotnet $probe --vector-ownership $Step $Path $Repetitions}
    else{& $rust $Step $Path $Repetitions}
    if($LASTEXITCODE){throw "Writer or reader failed $Engine $Step $Path"}
}
foreach($writer in 'N','R'){
    $db="$folder/db-$writer"
    Invoke-OwnershipCheck $writer write $db
    $net=@(Invoke-OwnershipCheck N read $db)
    $net | Set-Content "$folder/$writer-N.txt"
    $rustRows=@(Invoke-OwnershipCheck R read $db)
    $rustRows | Set-Content "$folder/$writer-R.txt"
    if($net.Count -ne 8*$Repetitions -or ($net -join "`n") -cne ($rustRows -join "`n")){
        throw "Readers disagree for $writer in $folder"
    }
    foreach($precision in 'f32','f64'){
        foreach($mode in 'one','direct','split','same'){
            $rows=@($net | Where-Object { $_ -clike "$precision-$mode-*" })
            if($rows.Count -ne $Repetitions){throw 'Missing samples'}
            for($i=0; $i -lt $Repetitions; $i++){
                $name="$precision-$mode-$i"
                $parts=$rows[$i].Split(' ')
                if($parts.Count -ne 5 -or $parts[0] -cne $name -or $parts[1] -cne 'valid'){
                    throw "Invalid graph $writer $name in $folder"
                }
                $addresses=[Collections.Generic.HashSet[string]]::new()
                foreach($id in 1..3){
                    if($parts[$id+1] -cnotmatch "^04800000000000000$id=([0-9A-F]{16})$" -or
                       !$addresses.Add($Matches[1])){
                        throw "Wrong index or duplicate node address $writer $name ID $id in $folder"
                    }
                }
            }
            Write-Output "PASS V2-003 $writer $precision $mode $Repetitions graphs, three distinct owners per graph"
        }
    }
}
