# Build separate optimized executables so allocation counting does not affect timing.
function Initialize-MeasuredProbe([string]$Source,[string]$ReportDirectory,[string]$Oracle,[string[]]$RuntimeOrder,[string]$Parameters){
    cargo build --offline --locked --release --lib
    if($LASTEXITCODE){throw 'Rust build failed'}
    cargo build --manifest-path tools/bench-alloc/Cargo.toml --target-dir .artifacts/bench-alloc --locked --offline --release
    if($LASTEXITCODE){throw 'Allocation counter build failed'}
    $lib="$PWD/.artifacts/target/release"
    $counter="$PWD/.artifacts/bench-alloc/release"
    $common=@('--edition','2024','-O','--extern',"dbreeze=$lib/libdbreeze.rlib",'-L',"dependency=$lib/deps",$Source)
    rustc @common -o "$ReportDirectory/rust.exe"
    if($LASTEXITCODE){throw 'Probe build failed'}
    rustc @common --cfg measure_alloc --extern "bench_alloc=$counter/libbench_alloc.rlib" -L "dependency=$counter/deps" -o "$ReportDirectory/alloc.exe"
    if($LASTEXITCODE){throw 'Allocation probe build failed'}
    $identity=dotnet $Oracle reference
    if($LASTEXITCODE -or $identity -notlike '1.149.2026.1227 * release'){throw 'Unexpected baseline'}
    @($identity,"order $RuntimeOrder",$Parameters, $env:PROCESSOR_IDENTIFIER,[Environment]::ProcessorCount,[Environment]::OSVersion.VersionString,(rustc -Vv),(dotnet --list-runtimes),(Get-FileHash "$lib/libdbreeze.rlib").Hash) | Set-Content "$ReportDirectory/environment.txt"
    'engine,rows,peak,samples' | Set-Content "$ReportDirectory/memory.csv"
}

function Invoke-MeasuredWorkload([string]$RuntimeName,[int]$Size,[string]$Program,[string[]]$Arguments,[string]$ReportDirectory){
    $start=[Diagnostics.ProcessStartInfo]::new($Program)
    $start.WorkingDirectory=$PWD.Path
    $start.UseShellExecute=$false
    $start.CreateNoWindow=$true
    $start.RedirectStandardOutput=$true
    foreach($argument in $Arguments){$start.ArgumentList.Add($argument)}
    $child=[Diagnostics.Process]::Start($start)
    try {
        $stdout=$child.StandardOutput.ReadToEndAsync()
        $peak=0L
        $samples=0
        do {
            $child.Refresh()
            try{
                $peak=[Math]::Max($peak,$child.PeakWorkingSet64)
                $samples++
            }catch{
                if(!$child.HasExited){throw}
            }
        }while(!$child.WaitForExit(20))
        if($child.ExitCode -ne 0 -or $peak -le 0){throw "Workload monitoring failed for $RuntimeName $Size"}
        "$RuntimeName,$Size,$peak,$samples" | Add-Content "$ReportDirectory/memory.csv"
        $stdout.GetAwaiter().GetResult().TrimEnd() -split '\r?\n'
    } finally {
        $child.Dispose()
    }
}
