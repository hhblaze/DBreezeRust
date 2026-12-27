# Table replacement is irreversible, even before a transaction rollback.
# Only create disposable databases below a new test directory.
[CmdletBinding(DefaultParameterSetName='Decisions')]
param(
    [Parameter(Mandatory, ParameterSetName='All')][switch]$All,
    [Parameter(Mandatory, ParameterSetName='Chain')][switch]$ChainOnly,
    [Parameter(Mandatory, ParameterSetName='Commit')][switch]$CommitOnly,
    [Parameter(Mandatory, ParameterSetName='Blocks')][switch]$BlocksOnly,
    [Parameter(Mandatory, ParameterSetName='Retry')][switch]$RetryOnly,
    [Parameter(Mandatory, ParameterSetName='Policy')][switch]$OverwriteOnly,
    [Parameter(ParameterSetName='Chain')]
    [Parameter(ParameterSetName='Retry')]
    [Parameter(ParameterSetName='Policy')][switch]$CleanWriter
)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
& ./tools/dotnet-env.ps1
$runRoot=".artifacts/restore-guard/$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $runRoot | Out-Null
Write-Output $runRoot
& ./tools/build-probes.ps1 -Reference 1.149
$probe='.artifacts/probes-1.149/bin/Probes/release/Probes.dll'
cargo build --locked --offline --lib
if($LASTEXITCODE){throw 'Rust build failed'}
$rust="$runRoot/restore_guard.exe"
rustc --edition 2024 -D warnings --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/restore_guard.rs -o $rust
if($LASTEXITCODE){throw 'Rust probe build failed'}

# Compile each writer once. Every mode still gets its own fresh databases.
function Test-RestoreGuardSet([string]$Mode, [bool]$CleanWriter) {
    $label=if($CleanWriter){"$Mode-clean"}else{$Mode}
    $folder=Join-Path $runRoot $label
    New-Item -ItemType Directory -Path $folder | Out-Null
    $ChainOnly=$Mode -eq 'Chain'
    $CommitOnly=$Mode -eq 'Commit'
    $BlocksOnly=$Mode -eq 'Blocks'
    $RetryOnly=$Mode -eq 'Retry'
    $OverwriteOnly=$Mode -eq 'Policy'
    $commitWidth=18
    function Invoke-RestoreGuard([string]$Engine,[string]$Phase,[string]$Database) {
        $data=if($Engine -eq 'N'){dotnet $probe --restore-guard $Phase $Database}
              else{& $rust $Phase $Database}
        $count=if($ChainOnly){if($CleanWriter){96}else{24}}
               elseif($Phase -in 'rejected-write','rejected-read'){48}
               elseif($CommitOnly){6 * $commitWidth}
               elseif($RetryOnly -or $BlocksOnly -or $CleanWriter){16}
               elseif($OverwriteOnly){48}
               else{160}
        if($LASTEXITCODE -or $data.Count -ne $count){throw "Missing $Engine $Phase results in $Database"}
        $data | Set-Content "$Database-$Engine-$Phase.txt" -Encoding utf8NoBOM
        $data
    }

    if($ChainOnly){
        $phase=if($CleanWriter){'chain-clean'}else{'chain-write'}
        $read=if($CleanWriter){'chain-clean-read'}else{'chain-read'}
        foreach($writer in 'N','R'){
            $db="$folder/$writer"
            $ops=@(Invoke-RestoreGuard $writer $phase $db)
            # Snapshot numeric tables before the first reader can create missing files.
            $files=@(Get-ChildItem -LiteralPath $db -File |
                Where-Object { $_.BaseName -match '^[0-9]+$' } | Sort-Object Name |
                ForEach-Object { "$($_.Name) $((Get-FileHash -LiteralPath $_.FullName).Hash)" })
            if($writer -eq 'N'){$referenceFiles=$files}
            $net=@(Invoke-RestoreGuard N $read $db)
            $native=@(Invoke-RestoreGuard R $read $db)
            $j=0
            for($i=0;$i -lt 96;$i++){
                if(!$CleanWriter -and ($i -band 6)){continue}
                $route=$i -shr 4
                $outcome=if($route -ge 4 -and ($i -band 4) -eq 0){'missing'}else{'ok'}
                $rows=if($outcome -ne 'ok'){'22 -1 33'}else{
                    @('33 -1 -1','22 33 -1','-1 -1 22','-1 22 33','22 -1 -1','-1 -1 33')[$route]
                }
                $expected="$i $rows"
                if($ops[$j] -cne "$i $outcome $rows $rows" -or $net[$j] -cne $expected -or $native[$j] -cne $expected){
                    throw "Unexpected chain $writer. Expected $i $outcome $rows before and after. Got $($ops[$j]), .NET $($net[$j]), Rust $($native[$j])"
                }
                $j++
            }
            Write-Output "PASS $writer $phase $j transfers, $($j * 2) reopened states, $($files.Count) numeric files"
        }
        if($files.Count -ne 5 * $ops.Count -or (Compare-Object -CaseSensitive $referenceFiles $files)){
            throw "Table files, rollback logs or markers differ in $folder"
        }
        Write-Output "PASS matching chain file names and SHA-256 before reopening"
        return
    }

    if($CommitOnly){
        foreach($writer in 'N','R'){
            $db="$folder/$writer"
            $ops=@(Invoke-RestoreGuard $writer commit-write $db)
            $net=@(Invoke-RestoreGuard N commit-read $db)
            $native=@(Invoke-RestoreGuard R commit-read $db)
            for($i=0;$i -lt $ops.Count;$i++){
                $group=[Math]::Floor($i / $commitWidth)
                $changes=if($group -eq 2){'WWT'}else{'---'}
                $value=if($group -eq 2){55}else{11}
                $other=if($group -in 1,2){72}else{33}
                $expected="$i $value $other"
                if($ops[$i] -cne "$i $changes" -or $net[$i] -cne $expected -or $native[$i] -cne $expected){
                    throw "Unexpected commit $writer. Expected $i $changes then $expected. Got $($ops[$i]), .NET $($net[$i]), Rust $($native[$i])"
                }
            }
            Write-Output "PASS $writer $($ops.Count) commit and rollback cases, $($ops.Count * 3) file checks, $($ops.Count * 2) reopenings"

            # Attempt the transfer immediately after each rejected call.
            # A real edit must survive refusal. A successful transfer is
            # independent of the following transaction commit or rollback.
            $db="$folder/$writer-rejected"
            $ops=@(Invoke-RestoreGuard $writer rejected-write $db)
            $net=@(Invoke-RestoreGuard N rejected-read $db)
            $native=@(Invoke-RestoreGuard R rejected-read $db)
            for($i=0;$i -lt $ops.Count;$i++){
                $modified=($i % 24) -ge 12
                $decision=if($modified){"$i busy"}else{"$i ok"}
                $expected=if(!$modified){"$i -1 33 -1"}
                          elseif($i -lt 24){"$i 55 -1 33"}
                          else{"$i 11 -1 33"}
                if($ops[$i] -cne $decision -or $net[$i] -cne $expected -or $native[$i] -cne $expected){
                    throw "After rejection $writer expected $decision then $expected, got $($ops[$i]), .NET $($net[$i]), Rust $($native[$i])"
                }
            }
            Write-Output "PASS $writer $($ops.Count) restore decisions after validation errors, $($ops.Count * 2) reopenings"
        }
        return
    }

    if($OverwriteOnly){
        $phase=if($CleanWriter){'policy-clean'}else{'policy-write'}
        $read=if($CleanWriter){'policy-clean-read'}else{'policy-read'}
        foreach($writer in 'N','R'){
            $db="$folder/$writer"
            $ops=@(Invoke-RestoreGuard $writer $phase $db)
            $net=@(Invoke-RestoreGuard N $read $db)
            $native=@(Invoke-RestoreGuard R $read $db)
            for($i=0;$i -lt $ops.Count;$i++){
                $edited=($i -band 8) -ne 0
                $append=($i -band 1) -ne 0
                $decision=if($edited){'busy'}else{'ok'}
                $before=if($edited){33}else{22}
                $original=if($append){$before}else{44}
                $op="$i $decision $before $([int](!$append)) $original"
                $target=if(($i -band 4) -eq 0){44}elseif($decision -eq 'busy'){11}else{22}
                $source=if($decision -eq 'busy' -or $i -ge 32){22}else{-1}
                $expected="$i $target $source"
                if($ops[$i] -cne $op -or $net[$i] -cne $expected -or $native[$i] -cne $expected){
                    throw "Unexpected policy $writer. Expected $op then $expected. Got $($ops[$i]), .NET $($net[$i]), Rust $($native[$i])"
                }
            }
            Write-Output "PASS $writer $phase $($ops.Count) direct reads, $($ops.Count * 2) reopened tables"
        }
        return
    }

    if($BlocksOnly){
        foreach($writer in 'N','R'){
            $db="$folder/$writer"
            $ops=@(Invoke-RestoreGuard $writer block-write $db)
            $net=@(Invoke-RestoreGuard N block-read $db)
            $native=@(Invoke-RestoreGuard R block-read $db)
            for($i=0;$i -lt 16;$i++){
                if($ops[$i] -cnotmatch "^$i busy ([0-9A-F]{32})$"){throw "Unexpected block result $writer $($ops[$i])"}
                $value=if(($i -band 12) -eq 0){'changed-payload'}else{'before'}
                $expected="$i 11 22 $($Matches[1]) $value"
                if($net[$i] -cne $expected -or $native[$i] -cne $expected){
                    throw "Unexpected block $writer $i, expected $expected, .NET $($net[$i]), Rust $($native[$i])"
                }
            }
            Write-Output "PASS $writer 16 protected block writes and 32 reopened values with original links"
        }
        return
    }

    if($RetryOnly){
        $phase=if($CleanWriter){'retry-clean'}else{'retry-write'}
        foreach($writer in 'N','R'){
            $db="$folder/$writer"
            $ops=@(Invoke-RestoreGuard $writer $phase $db)
            $net=@(Invoke-RestoreGuard N retry-read $db)
            $native=@(Invoke-RestoreGuard R retry-read $db)
            for($i=0;$i -lt 16;$i++){
                $external=($i -band 1) -ne 0
                $commit=($i -band 4) -eq 0
                $rewritten=$commit -and ($i -band 8) -ne 0
                $target=if($rewritten){43}else{42}
                $source=if($rewritten){77}elseif($external){42}else{-1}
                $other=if($commit){71}else{70}
                $expected="$i $target $source $other"
                if($ops[$i] -ne "$i ok" -or $net[$i] -ne $expected -or $native[$i] -ne $expected){
                    throw "Unexpected retry $writer $i, expected $expected, .NET $($net[$i]), Rust $($native[$i])"
                }
            }
            Write-Output "PASS $writer $phase 16 retries, 32 reads after Commit or Rollback"
        }
        return
    }

    foreach($writer in 'N','R'){
        $db="$folder/$writer"
        $ops=@(Invoke-RestoreGuard $writer write $db)
        $net=@(Invoke-RestoreGuard N read $db)
        $native=@(Invoke-RestoreGuard R read $db)
        for($i=0;$i -lt 160;$i++){
            $action=$i -shr 3
            $donor=($i -band 1) -ne 0
            $commit=($i -band 4) -eq 0
            $required=if($action -in 0,1,5,6,7,8,15){"$i ok"}else{"$i busy"}
            if($ops[$i] -cne $required){
                throw "Unexpected decision $writer $($ops[$i])"
            }
            # A registered name survives the transfer. Recreating the file
            # (case 19) is also immediate, even when the new row rolls back.
            $expected=if($ops[$i] -eq "$i ok"){"$i 42 -1 1"}
                      elseif($commit -and $action -in 2,11,12,16,18,19){
                          if($donor){"$i 8 55 1"}else{"$i 55 42 1"}
                      }elseif(!$commit -and $action -eq 19){
                          if($donor){"$i 8 -1 1"}else{"$i -1 42 1"}
                      }else{"$i 8 42 1"}
            if($net[$i] -ne $expected -or $native[$i] -ne $expected){
                throw "Unexpected files $writer $i, expected $expected, .NET $($net[$i]), Rust $($native[$i])"
            }
        }
        Write-Output "PASS $writer 160 outcomes, both readers after Commit or Rollback"
    }
}

if($All){
    foreach($mode in 'Decisions','Retry','Blocks','Policy','Commit','Chain'){
        Test-RestoreGuardSet $mode $false
        if($mode -in 'Retry','Policy','Chain'){
            Test-RestoreGuardSet $mode $true
        }
    }
}else{
    Test-RestoreGuardSet $PSCmdlet.ParameterSetName ([bool]$CleanWriter)
}
