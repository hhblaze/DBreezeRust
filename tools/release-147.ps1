param([switch]$UseExistingHooks,[ValidateRange(1,256)][int]$Repetitions=24)
# Share the two isolated test builds with the preceding regression suite.
& "$PSScriptRoot/release-146.ps1" -UseExistingHooks:$UseExistingHooks -OwnershipRepetitions $Repetitions
