param([switch]$Prepared, $Interop)
$ErrorActionPreference='Stop'
& "$PSScriptRoot/paired-crash.ps1" -Scenario nested -Prepared:$Prepared -Interop $Interop
