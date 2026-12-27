# The SDK's first-run setup must never add a temporary tools directory
# to the Windows user PATH. Set this before choosing a temporary home.
$env:DOTNET_ADD_GLOBAL_TOOLS_TO_PATH='0'
$env:DOTNET_CLI_HOME=[IO.Path]::GetFullPath("$PSScriptRoot/../.artifacts/dotnet-home")
$env:DOTNET_CLI_TELEMETRY_OPTOUT='1'
$env:DOTNET_GENERATE_ASPNET_CERTIFICATE='false'
