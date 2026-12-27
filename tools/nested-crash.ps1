param([switch]$Prepared)
$ErrorActionPreference='Stop'
& "$PSScriptRoot/paired-crash.ps1" -Scenario nested -Prepared:$Prepared
