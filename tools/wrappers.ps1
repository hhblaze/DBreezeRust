param([string]$LinuxFolder,[string[]]$Loader,[string]$WindowsLibrary,[switch]$RawOnly)
$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/.."
if($LinuxFolder){
    $folder=$LinuxFolder
}else{
    $folder=".artifacts/wrappers/$([guid]::NewGuid())"
    New-Item -ItemType Directory $folder | Out-Null
    if($WindowsLibrary){
        rustc --edition 2024 -O --extern "dbreeze=$WindowsLibrary/libdbreeze.rlib" -L "dependency=$WindowsLibrary/deps" tools/wrappers.rs -o "$folder/wrappers.exe"
    }else{
        & ./tools/build-oracle.ps1
        cargo build --offline --locked --lib
        if($LASTEXITCODE){throw 'Wrapper library build failed'}
        rustc --edition 2024 --extern dbreeze=.artifacts/target/debug/libdbreeze.rlib -L dependency=.artifacts/target/debug/deps tools/wrappers.rs -o "$folder/wrappers.exe"
    }
    if($LASTEXITCODE){throw 'Wrapper test build failed'}
}
$oracle='.artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll'
function Invoke-WrapperProbe([char]$Engine,[string]$Action,[string]$Path) {
    if($Engine -eq 'N'){
        dotnet $oracle wrappers $Action $Path
    }elseif($LinuxFolder){
        wsl.exe -d Ubuntu-24.04 --exec @Loader "$folder/wrappers" $Action $Path
    }else{
        & "$folder/wrappers.exe" $Action $Path
    }
    $expected=0
    if($LASTEXITCODE -ne $expected){throw "Wrapper test failed $Engine $Action $Path (exit $LASTEXITCODE)"}
}
function Compare-WrapperResult([string]$TestName,[string[]]$Expected,[string[]]$Actual){
    if(!$Expected.Count -or ($Expected -join "`n") -cne ($Actual -join "`n")){
        $Expected | Set-Content "$folder/$TestName-reference.txt"
        $Actual | Set-Content "$folder/$TestName-result.txt"
        for($n=0;$n -lt [Math]::Min($Expected.Count,$Actual.Count);$n++){if($Expected[$n] -cne $Actual[$n]){throw "Wrapper mismatch $TestName in $folder at $n expected $($Expected[$n]) actual $($Actual[$n])"}}
        throw "Wrapper row count mismatch $TestName in $folder"
    }
}

foreach($route in 'NNN','NNR','NRN','RNR','RRN'){
    $db="$folder/clr-$route"
    $created=Invoke-WrapperProbe $route[0] 'clr-create' $db
    $loaded=Invoke-WrapperProbe $route[1] 'clr-read' $db
    $changed=Invoke-WrapperProbe $route[1] 'clr-edit' $db
    $checked=Invoke-WrapperProbe $route[2] 'clr-read' $db
    if($route -eq 'NNN'){
        if($created.Count -ne 112 -or $changed.Count -ne 112 -or
            $created -cnotcontains 'record 0 null null' -or
            $created -cnotcontains 'record 10  []' -or
            $created -cnotcontains 'key string [FFFD] 6' -or
            $changed -cnotcontains 'key string [FFFD] 7'){
            throw 'Unexpected CLR text records'
        }
        $original=$created
        $expected=$changed
    }
    Compare-WrapperResult "$route-clr-create" $original $created
    Compare-WrapperResult "$route-clr-load" $original $loaded
    Compare-WrapperResult "$route-clr-edit" $expected $changed
    Compare-WrapperResult "$route-clr-check" $expected $checked
}
Write-Output 'PASS CLR strings and char, null and empty values, key collisions, 72 records and 40 ordered keys A-D'
if($RawOnly){return}
if(!$LinuxFolder){
    dotnet $oracle xml-contract $folder
    if($LASTEXITCODE){throw 'DBreeze.Net8 DbXML contract failed'}
}
$net=@(Invoke-WrapperProbe N calendar-inputs "$folder/calendar-inputs-N")
$rust=@(Invoke-WrapperProbe R calendar-inputs "$folder/calendar-inputs-R")
if($net.Count -ne 24){throw 'Missing calendar input cases'}
Compare-WrapperResult 'calendar-inputs' $net $rust
foreach($route in 'NNN','NNR','NRN','RNR','RRN'){
    $db="$folder/calendar-$route"
    $seed=@(Invoke-WrapperProbe $route[0] calendar-seed $db)
    $edit=@(Invoke-WrapperProbe $route[1] calendar-edit $db)
    $read=@(Invoke-WrapperProbe $route[2] calendar-check $db)
    if($seed.Count -ne 5 -or $edit.Count -ne 5 -or $read.Count -ne 5){throw 'Missing calendar rows'}
    if($route -eq 'NNN'){$original=$seed;$expected=$edit}
    Compare-WrapperResult "$route-calendar-seed" $original $seed
    Compare-WrapperResult "$route-calendar-edit" $expected $edit
    Compare-WrapperResult "$route-calendar-check" $expected $read
}
Write-Output 'PASS XmlAppointment, missing and legacy empty fields, nullable DateOnly and TimeOnly lists A-D'
if($LinuxFolder){
    python tools/serialized_cases.py $oracle "$folder/serialized_cases" wsl.exe -d Ubuntu-24.04 --exec @Loader
}else{
    $library=if($WindowsLibrary){$WindowsLibrary}else{'.artifacts/target/debug'}
    rustc --edition 2024 -O --extern "dbreeze=$library/libdbreeze.rlib" -L "dependency=$library/deps" tools/serialized_cases.rs -o "$folder/serialized_cases.exe"
    if($LASTEXITCODE){throw 'Serialized wrapper cases build failed'}
    python tools/serialized_cases.py $oracle "$folder/serialized_cases.exe"
}
if($LASTEXITCODE){throw 'Serialized wrapper cases differ'}

foreach($case in 'NNR','NRN','RNR','RRN'){
    $db="$folder/wrappers-$case"
    $base=Invoke-WrapperProbe $case[0] create $db
    $edits=Invoke-WrapperProbe $case[1] extend $db
    $final=Invoke-WrapperProbe $case[2] verify $db
    if($base.Count -ne 136 -or $final.Count -ne 136 -or $edits.Count -ne 136){throw 'Missing wrapper rows'}
    if($case -eq 'NNR'){$before=$base; $after=$edits}
    Compare-WrapperResult "$case-create" $before $base
    Compare-WrapperResult "$case-extend" $after $edits
    Compare-WrapperResult "$case-verify" $after $final
}
Write-Output 'PASS DBreeze text, MJSON, XML and custom serializers, 118 records and 17 direct checks per exchange A-D'
Write-Output 'PASS DBreeze.Net8 1.149 XML DateOnly, TimeOnly and whitespace-only strings in all four exchanges'
